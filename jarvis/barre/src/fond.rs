//! Fond d'écran animé : la barre pilote JarvisFond.exe (processus séparé, voir jarvis\fond).
//! Lancé quand le fond est activé, arrêté (`--stop`) quand il est coupé ou quand on quitte Jarvis :
//! rien ne reste en mémoire. Indépendant de « Couper l'IA ».

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::OpenProcess;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};

use crate::config::FondCfg;
use crate::sys::wide;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
/// Consommation typique (mesurée sur une vidéo 640x360), montrée quand on ne peut pas la lire.
pub const RAM_APPROX: &str = "≈ 95 Mo";
const URL_YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";

#[derive(Clone, PartialEq)]
pub enum Statut {
    Arrete,
    Demarrage,
    Telechargement,
    EnCours,
    /// JarvisFond a quitté avec le code 3 : yt-dlp.exe est introuvable.
    YtdlpAbsent,
    InstallYtdlp,
    Echec(String),
}

struct Etat {
    statut: Statut,
    nom: String,
    pid: u32,
}

static ETAT: Mutex<Etat> = Mutex::new(Etat { statut: Statut::Arrete, nom: String::new(), pid: 0 });
/// Change à chaque lancement / arrêt : une surveillance d'un ancien lancement ne doit plus rien modifier.
static GEN: AtomicU32 = AtomicU32::new(0);

fn etat_mut() -> std::sync::MutexGuard<'static, Etat> {
    ETAT.lock().unwrap_or_else(|e| e.into_inner())
}

/// JarvisFond.exe : à côté de JarvisBarre.exe, puis dans ..\fond\target\release\ (développement).
pub fn exe() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [
        dir.join("JarvisFond.exe"),
        dir.join(r"..\fond\target\release\JarvisFond.exe"),
        dir.join(r"..\..\..\fond\target\release\JarvisFond.exe"),
        dir.join(r"..\..\..\JarvisFond.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn nom_court(c: &FondCfg) -> String {
    if c.source == 1 {
        c.lien.trim().to_string()
    } else {
        std::path::Path::new(&c.fichier).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }
}

/// Lance (ou relance, en remplaçant l'ancienne instance) le fond d'écran animé de la configuration.
pub fn demarrer(c: &FondCfg) {
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let youtube = c.source == 1;
    let cible = if youtube { c.lien.trim().to_string() } else { c.fichier.trim().to_string() };
    if cible.is_empty() {
        *etat_mut() = Etat { statut: Statut::Echec(if youtube { "Colle d'abord un lien YouTube.".into() } else { "Choisis d'abord un fichier vidéo.".into() }), nom: String::new(), pid: 0 };
        return;
    }
    let Some(exe) = exe() else {
        *etat_mut() = Etat { statut: Statut::Echec("JarvisFond.exe est introuvable (à côté de JarvisBarre.exe).".into()), nom: nom_court(c), pid: 0 };
        return;
    };
    *etat_mut() = Etat { statut: if youtube { Statut::Telechargement } else { Statut::Demarrage }, nom: nom_court(c), pid: 0 };
    std::thread::spawn(move || {
        let child = Command::new(&exe)
            .arg(if youtube { "--youtube" } else { "--video" })
            .arg(&cible)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                if GEN.load(Ordering::SeqCst) == g {
                    etat_mut().statut = Statut::Echec(format!("JarvisFond ne démarre pas : {e}"));
                }
                return;
            }
        };
        if GEN.load(Ordering::SeqCst) == g {
            etat_mut().pid = child.id();
        }
        let code = child.wait().ok().and_then(|s| s.code());
        if GEN.load(Ordering::SeqCst) != g {
            return; // remplacé ou arrêté exprès
        }
        let mut e = etat_mut();
        e.pid = 0;
        e.statut = match code {
            Some(0) => Statut::Arrete,
            Some(3) => Statut::YtdlpAbsent,
            Some(4) => Statut::Echec("Le téléchargement de la vidéo a échoué (lien privé, sans Internet ?). Détails : %LOCALAPPDATA%\\Jarvis\\fond.log".into()),
            Some(2) => Statut::Echec("Fichier vidéo introuvable.".into()),
            Some(c) => Statut::Echec(format!("Le fond animé s'est arrêté (code {c}). Détails : %LOCALAPPDATA%\\Jarvis\\fond.log")),
            None => Statut::Echec("Le fond animé s'est arrêté.".into()),
        };
    });
}

/// Arrête le fond animé (`JarvisFond.exe --stop`). `attendre` : ne rend la main qu'une fois fini (fermeture de la barre).
pub fn arreter(attendre: bool) {
    GEN.fetch_add(1, Ordering::SeqCst);
    *etat_mut() = Etat { statut: Statut::Arrete, nom: String::new(), pid: 0 };
    let Some(exe) = exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.arg("--stop").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    if attendre {
        let _ = cmd.status();
    } else {
        std::thread::spawn(move || {
            let _ = cmd.status();
        });
    }
}

/// Au démarrage de la barre : relance le fond s'il est activé.
pub fn demarrer_si_actif(c: &FondCfg) {
    if c.actif {
        demarrer(c);
    }
}

/// Fenêtre du fond (enfant de Progman sur Windows 11 récent) : elle existe quand la vidéo est prête.
fn fenetre_prete() -> bool {
    unsafe {
        let progman = FindWindowW(wide("Progman").as_ptr(), std::ptr::null());
        if progman.is_null() {
            return false;
        }
        let classe = wide("JarvisFondClasse");
        !FindWindowExW(progman, std::ptr::null_mut(), classe.as_ptr(), std::ptr::null()).is_null()
            || !FindWindowW(classe.as_ptr(), std::ptr::null()).is_null()
    }
}

/// Mémoire du processus (Mo, mémoire de travail), si on peut la lire.
fn memoire_mo(pid: u32) -> Option<u32> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb);
        CloseHandle(h);
        (ok != 0).then(|| (pmc.WorkingSetSize / (1024 * 1024)) as u32)
    }
}

/// Ce que montre la page Paramètres : (statut, nom de la vidéo, mémoire en texte).
pub fn infos() -> (Statut, String, String) {
    let (mut statut, nom, pid) = {
        let e = etat_mut();
        (e.statut.clone(), e.nom.clone(), e.pid)
    };
    if matches!(statut, Statut::Demarrage | Statut::Telechargement) && fenetre_prete() {
        statut = Statut::EnCours;
        etat_mut().statut = Statut::EnCours;
    }
    let ram = match (&statut, memoire_mo(pid)) {
        (Statut::EnCours, Some(m)) => format!("{m} Mo"),
        (Statut::EnCours | Statut::Demarrage | Statut::Telechargement, _) => RAM_APPROX.to_string(),
        _ => "0 Mo (éteint)".to_string(),
    };
    (statut, nom, ram)
}

/// Fenêtre Windows « Ouvrir » : choisit un fichier vidéo (.mp4, .mkv, .webm, .mov, .wmv).
pub fn choisir_fichier() -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    unsafe {
        let mut filtre: Vec<u16> = "Vidéos\0*.mp4;*.mkv;*.webm;*.mov;*.wmv\0Tous les fichiers\0*.*\0".encode_utf16().collect();
        filtre.push(0);
        let titre = wide("Choisis la vidéo du fond d'écran animé");
        let mut tampon = [0u16; 1024];
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = filtre.as_ptr();
        o.nFilterIndex = 1;
        o.lpstrFile = tampon.as_mut_ptr();
        o.nMaxFile = tampon.len() as u32;
        o.lpstrTitle = titre.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut o) == 0 {
            return None;
        }
        let n = tampon.iter().position(|&c| c == 0).unwrap_or(tampon.len());
        Some(String::from_utf16_lossy(&tampon[..n]))
    }
}

/// « Installer yt-dlp » : à appeler SEULEMENT après un clic de l'utilisateur. Télécharge yt-dlp.exe (GitHub officiel)
/// dans %LOCALAPPDATA%\Jarvis\outils\, puis relance le fond.
pub fn installer_ytdlp(c: FondCfg) {
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut e = etat_mut();
        e.statut = Statut::InstallYtdlp;
        e.pid = 0;
    }
    std::thread::spawn(move || {
        let r = telecharger_ytdlp();
        if GEN.load(Ordering::SeqCst) != g {
            return;
        }
        match r {
            Ok(()) => demarrer(&c),
            Err(m) => etat_mut().statut = Statut::Echec(format!("Installation de yt-dlp impossible : {m}")),
        }
    });
}

fn telecharger_ytdlp() -> Result<(), String> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("dossier LOCALAPPDATA introuvable")?;
    let dir = base.join("Jarvis").join("outils");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(180))
        .build();
    let rep = agent.get(URL_YTDLP).call().map_err(|e| e.to_string())?;
    let mut octets = Vec::with_capacity(20 << 20);
    rep.into_reader().take(100 << 20).read_to_end(&mut octets).map_err(|e| e.to_string())?;
    if octets.len() < (1 << 20) || &octets[..2] != b"MZ" {
        return Err("le fichier reçu n'est pas un programme Windows valide".into());
    }
    let part = dir.join("yt-dlp.exe.part");
    std::fs::write(&part, &octets).map_err(|e| e.to_string())?;
    std::fs::rename(&part, dir.join("yt-dlp.exe")).map_err(|e| e.to_string())
}
