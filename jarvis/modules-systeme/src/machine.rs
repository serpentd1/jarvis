//! Ce que `psutil` donnait a Jarvis : processeur, memoire, disque, processus, carte graphique (nvidia-smi).
//! Le trait [`Machine`] permet aux tests de simuler le PC ; [`MachineReelle`] lit Windows.

use serde_json::{Value, json};
use std::process::Command;
use std::sync::Mutex;

pub const SANS_FENETRE: u32 = 0x0800_0000;

/// Un processus : numero et nom (« chrome.exe »).
#[derive(Debug, Clone, PartialEq)]
pub struct Processus {
    pub pid: u32,
    pub nom: String,
}

pub trait Machine: Send + Sync {
    /// Utilisation du processeur depuis le dernier appel (`psutil.cpu_percent(None)`).
    fn cpu_percent(&self) -> f64;
    /// Nombre de coeurs logiques.
    fn coeurs(&self) -> usize;
    /// (utilisee, totale, pourcentage) de la memoire.
    fn memoire(&self) -> (u64, u64, f64);
    /// (utilise, total) du disque C:.
    fn disque(&self) -> (u64, u64);
    /// Secondes depuis le demarrage de Windows.
    fn allume_depuis(&self) -> f64;
    /// (memoire du processus, nom) de chaque processus lisible.
    fn processus_memoire(&self) -> Vec<(u64, String)>;
    /// La carte graphique NVIDIA, si `nvidia-smi` repond.
    fn gpu(&self) -> Option<Value>;
}

/// Analyse la sortie de `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu`.
pub fn lire_gpu(sortie: &str) -> Option<Value> {
    let ligne = sortie.trim().lines().next()?;
    let mut morceaux = ligne.split(',').map(str::trim);
    let nom = morceaux.next()?.to_string();
    let v: Vec<i64> = morceaux.map(|x| x.parse::<f64>().map(crate::util::arrondi)).collect::<Result<_, _>>().ok()?;
    let [util, util_mem, total, temp] = v[..] else { return None };
    Some(json!({"nom": nom, "utilisation": util, "memoire_mo": util_mem, "memoire_totale_mo": total, "temperature": temp}))
}

pub struct MachineReelle {
    precedent: Mutex<Option<(u64, u64)>>, // (total, inactif) du dernier appel
}

impl MachineReelle {
    pub fn new() -> MachineReelle {
        let m = MachineReelle { precedent: Mutex::new(None) };
        m.cpu_percent(); // amorce : le premier chiffre utile est celui du suivant (comme `psutil.cpu_percent(None)`)
        m
    }
}

impl Default for MachineReelle {
    fn default() -> Self {
        MachineReelle::new()
    }
}

fn ft(f: &windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

impl Machine for MachineReelle {
    fn cpu_percent(&self) -> f64 {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let (mut i, mut k, mut u) = (FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
        if unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } == 0 {
            return 0.0;
        }
        let (inactif, total) = (ft(&i), ft(&k) + ft(&u)); // le temps « noyau » comprend le temps inactif
        let mut p = self.precedent.lock().unwrap();
        let pct = match *p {
            Some((pt, pi)) if total > pt => {
                let (dt, di) = ((total - pt) as f64, inactif.saturating_sub(pi) as f64);
                (((dt - di) / dt * 100.0).clamp(0.0, 100.0) * 10.0).round() / 10.0
            }
            _ => 0.0,
        };
        *p = Some((total, inactif));
        pct
    }

    fn coeurs(&self) -> usize {
        let mut si: windows_sys::Win32::System::SystemInformation::SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemInfo(&mut si) };
        si.dwNumberOfProcessors as usize
    }

    fn memoire(&self) -> (u64, u64, f64) {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 || m.ullTotalPhys == 0 {
            return (0, 0, 0.0);
        }
        let utilisee = m.ullTotalPhys - m.ullAvailPhys;
        (utilisee, m.ullTotalPhys, (utilisee as f64 / m.ullTotalPhys as f64 * 1000.0).round() / 10.0)
    }

    fn disque(&self) -> (u64, u64) {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let chemin: Vec<u16> = "C:\\".encode_utf16().chain(Some(0)).collect();
        let (mut _dispo, mut total, mut libre) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(chemin.as_ptr(), &mut _dispo, &mut total, &mut libre) } == 0 {
            return (0, 0);
        }
        (total.saturating_sub(libre), total)
    }

    fn allume_depuis(&self) -> f64 {
        unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() as f64 / 1000.0 }
    }

    fn processus_memoire(&self) -> Vec<(u64, String)> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        let mut v = Vec::new();
        for p in liste_processus() {
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p.pid);
                if h.is_null() {
                    continue; // acces refuse : psutil l'ignore aussi
                }
                let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                if K32GetProcessMemoryInfo(h, &mut c, c.cb) != 0 {
                    v.push((c.WorkingSetSize as u64, p.nom));
                }
                CloseHandle(h);
            }
        }
        v
    }

    fn gpu(&self) -> Option<Value> {
        use std::os::windows::process::CommandExt;
        let sortie = Command::new("nvidia-smi")
            .args(["--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu", "--format=csv,noheader,nounits"])
            .creation_flags(SANS_FENETRE)
            .output()
            .ok()?;
        lire_gpu(&String::from_utf8_lossy(&sortie.stdout))
    }
}

/// Les processus en cours (`CreateToolhelp32Snapshot`).
pub fn liste_processus() -> Vec<Processus> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut v = Vec::new();
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(s, &mut e);
        while ok != 0 {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            v.push(Processus { pid: e.th32ProcessID, nom: String::from_utf16_lossy(&e.szExeFile[..n]) });
            ok = Process32NextW(s, &mut e);
        }
        CloseHandle(s);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_smi() {
        let g = lire_gpu("NVIDIA GeForce RTX 3060, 37.00, 2048.00, 12288.00, 54.00\n").unwrap();
        assert_eq!(g, json!({"nom": "NVIDIA GeForce RTX 3060", "utilisation": 37, "memoire_mo": 2048, "memoire_totale_mo": 12288, "temperature": 54}));
        assert!(lire_gpu("").is_none());
        assert!(lire_gpu("nom, pas, un, nombre, x").is_none());
    }

    #[test]
    fn lecture_du_pc_reel_sans_toucher_a_rien() {
        let m = MachineReelle::new();
        let (u, t, p) = m.memoire();
        assert!(t > 0 && u <= t && (0.0..=100.0).contains(&p));
        assert!(m.coeurs() >= 1);
        assert!(m.allume_depuis() > 0.0);
        assert!(liste_processus().iter().any(|p| p.pid > 0));
    }
}

/// Nom du programme d'un processus, en minuscules, avec « .exe » (`psutil.Process(pid).name().lower()`).
pub fn nom_processus(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut tampon = [0u16; 520];
        let mut n = tampon.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, tampon.as_mut_ptr(), &mut n);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let chemin = String::from_utf16_lossy(&tampon[..n as usize]);
        chemin.rsplit(['\\', '/']).next().map(|s| s.to_lowercase())
    }
}

/// Lance une commande sans fenetre et rend sa sortie standard ; None si elle echoue ou depasse `delai`.
pub fn sortie_commande(mut cmd: Command, delai: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    let mut enfant = cmd.creation_flags(SANS_FENETRE).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut sortie = enfant.stdout.take()?;
    let lecteur = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = sortie.read_to_end(&mut v);
        v
    });
    let fin = std::time::Instant::now() + delai;
    loop {
        match enfant.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < fin => std::thread::sleep(std::time::Duration::from_millis(50)),
            _ => {
                let _ = enfant.kill();
                let _ = enfant.wait();
                return None;
            }
        }
    }
    String::from_utf8(lecteur.join().ok()?).ok().or_else(|| None)
}
