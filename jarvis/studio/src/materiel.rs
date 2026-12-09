//! Vérification du PC : processeur, RAM, cartes graphiques (DXGI + nvidia-smi), disque, Ollama et LM Studio, niveau calculé
//! (Modeste / Correct / Puissant / Ultra) et test de vitesse réel d'un modèle local.
//! Seuils en constantes ci-dessous : faciles à modifier.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::stockage;

// ---------------------------------------------------------------- seuils (à modifier ici)

/// VRAM minimale (en Go, arrondie au Go le plus proche : une carte « 12 Go » annonce 11,9 Gio) de chaque niveau.
pub const SEUIL_CORRECT_GO: u64 = 6;
pub const SEUIL_PUISSANT_GO: u64 = 12;
/// Ultra : une carte de 24 Go ET 32 Go de RAM, ou 48 Go de VRAM au total (plusieurs cartes).
pub const SEUIL_ULTRA_VRAM_GO: u64 = 24;
pub const SEUIL_ULTRA_RAM_GO: u64 = 32;
pub const SEUIL_ULTRA_VRAM_TOTALE_GO: u64 = 48;
/// Vitesse minimale (tokens par seconde, en constante) pour qu'un modèle serve l'agent et débloque le mode Local complet.
pub const SEUIL_VITESSE_TOKS: f32 = 15.0;
/// Vitesse mémoire supposée (Go/s) pour estimer les tokens/s : GPU par niveau, et RAM système.
pub const BANDE_PASSANTE_GPU_GO_S: [f32; 4] = [100.0, 250.0, 450.0, 800.0];
pub const BANDE_PASSANTE_RAM_GO_S: f32 = 45.0;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Niveau {
    Modeste,
    Correct,
    Puissant,
    Ultra,
}

impl Niveau {
    pub fn libelle(self) -> &'static str {
        match self {
            Niveau::Modeste => "Modeste",
            Niveau::Correct => "Correct",
            Niveau::Puissant => "Puissant",
            Niveau::Ultra => "Ultra",
        }
    }
    pub fn rang(self) -> usize {
        self as usize
    }
    pub fn depuis(s: &str) -> Niveau {
        match s {
            "Correct" => Niveau::Correct,
            "Puissant" => Niveau::Puissant,
            "Ultra" => Niveau::Ultra,
            _ => Niveau::Modeste,
        }
    }
}

fn en_go(mo: u64) -> u64 {
    (mo + 512) / 1024
}

/// Le niveau d'après la plus grosse VRAM, la VRAM totale et la RAM (tout en Mo).
pub fn calculer_niveau(vram_max_mo: u64, vram_totale_mo: u64, ram_mo: u64) -> Niveau {
    let (v, vt, r) = (en_go(vram_max_mo), en_go(vram_totale_mo), en_go(ram_mo));
    if (v >= SEUIL_ULTRA_VRAM_GO && r >= SEUIL_ULTRA_RAM_GO) || vt >= SEUIL_ULTRA_VRAM_TOTALE_GO {
        Niveau::Ultra
    } else if v >= SEUIL_PUISSANT_GO {
        Niveau::Puissant
    } else if v >= SEUIL_CORRECT_GO {
        Niveau::Correct
    } else {
        Niveau::Modeste
    }
}

// ---------------------------------------------------------------- les mesures

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub nom: String,
    pub vram_mo: u64,
    pub libre_mo: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct ServeurLocal {
    pub installe: bool,
    pub lance: bool,
    pub modeles: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Materiel {
    pub cpu: String,
    pub coeurs: usize,
    pub threads: usize,
    pub ram_totale_mo: u64,
    pub ram_libre_mo: u64,
    pub gpus: Vec<Gpu>,
    pub disque_libre_mo: u64,
    pub disque_nom: String,
    pub ollama: ServeurLocal,
    pub lmstudio: ServeurLocal,
}

impl Materiel {
    pub fn vram_max_mo(&self) -> u64 {
        self.gpus.iter().map(|g| g.vram_mo).max().unwrap_or(0)
    }
    pub fn vram_totale_mo(&self) -> u64 {
        self.gpus.iter().map(|g| g.vram_mo).sum()
    }
    pub fn niveau(&self) -> Niveau {
        calculer_niveau(self.vram_max_mo(), self.vram_totale_mo(), self.ram_totale_mo)
    }
    pub fn vram_go(&self) -> u64 {
        en_go(self.vram_totale_mo())
    }
    pub fn ram_go(&self) -> u64 {
        en_go(self.ram_totale_mo)
    }
    /// Tous les modèles installés dans Ollama et LM Studio.
    pub fn installes(&self) -> Vec<String> {
        self.ollama.modeles.iter().chain(self.lmstudio.modeles.iter()).cloned().collect()
    }
}

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn nom_cpu() -> String {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let sous = large("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
    let val = large("ProcessorNameString");
    let mut tampon = [0u16; 256];
    let mut taille = (tampon.len() * 2) as u32;
    // SAFETY: les pointeurs restent valides pendant l'appel ; `taille` est en octets.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, sous.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), tampon.as_mut_ptr() as *mut _, &mut taille) };
    if r != 0 {
        return "Processeur inconnu".into();
    }
    let n = tampon.iter().position(|c| *c == 0).unwrap_or(tampon.len());
    String::from_utf16_lossy(&tampon[..n]).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn coeurs_physiques() -> Option<usize> {
    use windows_sys::Win32::System::SystemInformation::{GetLogicalProcessorInformation, SYSTEM_LOGICAL_PROCESSOR_INFORMATION};
    let mut octets = 0u32;
    // SAFETY: premier appel pour connaître la taille, second pour remplir un tampon de la bonne taille.
    unsafe {
        GetLogicalProcessorInformation(std::ptr::null_mut(), &mut octets);
        if octets == 0 {
            return None;
        }
        let n = octets as usize / std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
        let mut v: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> = vec![std::mem::zeroed(); n];
        if GetLogicalProcessorInformation(v.as_mut_ptr(), &mut octets) == 0 {
            return None;
        }
        let c = v.iter().filter(|i| i.Relationship == 0).count();
        if c == 0 { None } else { Some(c) }
    }
}

fn ram() -> (u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: structure initialisée avec sa taille, comme l'exige l'API.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 {
            return (0, 0);
        }
        (m.ullTotalPhys / 1_048_576, m.ullAvailPhys / 1_048_576)
    }
}

/// Les cartes graphiques vues par DXGI (l'adaptateur logiciel « Microsoft Basic Render Driver » est ignoré).
fn gpus_dxgi() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let mut out = Vec::new();
    // SAFETY: appels COM synchrones sur des objets créés ici.
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || d.VendorId == 0x1414 {
                continue;
            }
            let n = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
            out.push(Gpu { nom: String::from_utf16_lossy(&d.Description[..n]).trim().to_string(), vram_mo: d.DedicatedVideoMemory as u64 / 1_048_576, libre_mo: None });
        }
    }
    out
}

/// `nvidia-smi --query-gpu=name,memory.total,memory.free --format=csv,noheader` (s'il existe) : lignes « nom, 12227 MiB, 10373 MiB ».
pub fn analyser_nvidia_smi(sortie: &str) -> Vec<Gpu> {
    sortie
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split(',').map(str::trim).collect();
            if p.len() < 3 {
                return None;
            }
            let mo = |s: &str| s.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
            Some(Gpu { nom: p[0].to_string(), vram_mo: mo(p[1])?, libre_mo: mo(p[2]) })
        })
        .collect()
}

fn gpus_nvidia_smi() -> Vec<Gpu> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("nvidia-smi");
    cmd.args(["--query-gpu=name,memory.total,memory.free", "--format=csv,noheader"]).creation_flags(0x0800_0000).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.output().ok().filter(|o| o.status.success()).map(|o| analyser_nvidia_smi(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// DXGI d'abord, complété (VRAM exacte, VRAM libre) par nvidia-smi.
fn gpus() -> Vec<Gpu> {
    let mut g = gpus_dxgi();
    for s in gpus_nvidia_smi() {
        if let Some(x) = g.iter_mut().find(|x| x.nom.eq_ignore_ascii_case(&s.nom)) {
            x.vram_mo = x.vram_mo.max(s.vram_mo);
            x.libre_mo = s.libre_mo;
        } else {
            g.push(s);
        }
    }
    g
}

fn disque_libre(dossier: &std::path::Path) -> (u64, String) {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut chemin = dossier.to_path_buf();
    while !chemin.exists() && chemin.pop() {}
    let w: Vec<u16> = chemin.to_string_lossy().encode_utf16().chain([0]).collect();
    let mut libre = 0u64;
    // SAFETY: pointeurs valides pendant l'appel.
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut libre, std::ptr::null_mut(), std::ptr::null_mut()) };
    let nom = chemin.to_string_lossy().chars().take(2).collect::<String>();
    (if ok == 0 { 0 } else { libre / 1_048_576 }, nom)
}

fn dossier_modeles_ollama() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("OLLAMA_MODELS") {
        return d.into();
    }
    std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())).join(".ollama").join("models")
}

fn ollama_installe() -> bool {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    std::path::Path::new(&local).join("Programs").join("Ollama").join("ollama.exe").exists()
        || std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("ollama.exe").exists()))
        || dossier_modeles_ollama().exists()
}

pub fn chemin_lmstudio() -> Option<std::path::PathBuf> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let p = std::path::Path::new(&local).join("Programs").join("LM Studio").join("LM Studio.exe");
    p.exists().then_some(p)
}

fn lmstudio_installe() -> bool {
    chemin_lmstudio().is_some() || std::path::Path::new(&std::env::var("USERPROFILE").unwrap_or_default()).join(".lmstudio").exists()
}

fn lire_json_local(url: &str) -> Option<Value> {
    ureq::AgentBuilder::new().timeout(Duration::from_millis(1500)).build().get(url).call().ok()?.into_json().ok()
}

/// Les noms de modèles d'une réponse `/api/tags` (Ollama) ou `/v1/models` (LM Studio).
pub fn noms_installes(v: &Value) -> Vec<String> {
    v.get("models").or_else(|| v.get("data")).and_then(|d| d.as_array()).map(|a| a.iter().filter_map(|m| m.get("name").or_else(|| m.get("id")).and_then(|x| x.as_str()).map(String::from)).collect()).unwrap_or_default()
}

/// Lit tout le matériel (peut prendre 1 à 3 secondes : à lancer hors de l'interface).
pub fn detecter() -> Materiel {
    let (total, libre) = ram();
    let (disque_libre_mo, disque_nom) = disque_libre(&dossier_modeles_ollama());
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let oll = lire_json_local("http://127.0.0.1:11434/api/tags");
    let lms = lire_json_local("http://127.0.0.1:1234/v1/models");
    Materiel {
        cpu: nom_cpu(),
        coeurs: coeurs_physiques().unwrap_or(threads),
        threads,
        ram_totale_mo: total,
        ram_libre_mo: libre,
        gpus: gpus(),
        disque_libre_mo,
        disque_nom,
        ollama: ServeurLocal { installe: oll.is_some() || ollama_installe(), lance: oll.is_some(), modeles: oll.as_ref().map(noms_installes).unwrap_or_default() },
        lmstudio: ServeurLocal { installe: lms.is_some() || lmstudio_installe(), lance: lms.is_some(), modeles: lms.as_ref().map(noms_installes).unwrap_or_default() },
    }
}

// ---------------------------------------------------------------- état partagé avec l'interface

#[derive(Default)]
pub struct EtatScan {
    pub materiel: Option<Materiel>,
    pub en_cours: bool,
    pub debut: Option<Instant>,
}

pub type Scan = Arc<Mutex<EtatScan>>;

pub fn lancer_scan(scan: &Scan, ctx: &eframe::egui::Context) {
    {
        let Ok(mut s) = scan.lock() else { return };
        if s.en_cours {
            return;
        }
        s.en_cours = true;
        s.debut = Some(Instant::now());
    }
    let (scan, ctx) = (scan.clone(), ctx.clone());
    std::thread::spawn(move || {
        let m = detecter();
        // petite pause : l'animation de scan reste visible au moins un instant
        std::thread::sleep(Duration::from_millis(900));
        if let Ok(mut s) = scan.lock() {
            s.materiel = Some(m);
            s.en_cours = false;
        }
        ctx.request_repaint();
    });
}

// ---------------------------------------------------------------- test de vitesse réel

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Vitesse {
    pub toks: f32,
    /// Le tiers le plus lent de la réponse.
    pub toks_min: f32,
    pub tokens: u32,
    pub date_ms: u64,
}

impl Vitesse {
    /// Au moins 15 tokens/s, EN CONSTANTE : même le tiers le plus lent atteint le seuil.
    pub fn suffisante(&self) -> bool {
        self.toks >= SEUIL_VITESSE_TOKS && self.toks_min >= SEUIL_VITESSE_TOKS
    }
}

pub type Vitesses = HashMap<String, Vitesse>;

const FICHIER_VITESSES: &str = "vitesses.json";

pub fn charger_vitesses() -> Vitesses {
    stockage::charger_json(FICHIER_VITESSES).unwrap_or_default()
}

pub fn enregistrer_vitesses(v: &Vitesses) {
    stockage::enregistrer_json(FICHIER_VITESSES, v);
}

/// Vitesse globale et vitesse du tiers le plus lent, d'après les instants (en secondes) de réception de chaque token.
pub fn vitesses_depuis_instants(t: &[f64]) -> Option<(f32, f32)> {
    let n = t.len();
    if n < 12 {
        return None;
    }
    let duree = t[n - 1] - t[0];
    if duree <= 0.0 {
        return None;
    }
    let global = (n - 1) as f64 / duree;
    let bornes = [0, (n - 1) / 3, 2 * (n - 1) / 3, n - 1];
    let mut min = f64::MAX;
    for k in 0..3 {
        let (a, b) = (bornes[k], bornes[k + 1]);
        let d = t[b] - t[a];
        if b > a && d > 0.0 {
            min = min.min((b - a) as f64 / d);
        }
    }
    Some((global as f32, if min == f64::MAX { global as f32 } else { min as f32 }))
}

/// Streaming sur l'API compatible OpenAI du serveur local (`base` : « http://127.0.0.1:11434/v1 »). Le temps de chargement du
/// modèle n'est pas compté : on chronomètre à partir du premier token.
pub fn tester_vitesse(base: &str, modele: &str, debut_rapport: &dyn Fn(&str)) -> Result<Vitesse, String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(3)).timeout_read(Duration::from_secs(180)).build();
    debut_rapport("Chargement du modèle…");
    let corps = json!({
        "model": modele, "stream": true, "max_tokens": 200, "temperature": 0.3,
        "messages": [{"role": "user", "content": "Explique en une centaine de mots comment fonctionne un moteur à explosion."}],
    });
    let r = agent.post(&format!("{}/chat/completions", base.trim_end_matches('/'))).send_json(corps).map_err(|e| match e {
        ureq::Error::Status(c, _) => format!("le serveur a répondu HTTP {c}"),
        ureq::Error::Transport(t) => format!("connexion impossible : {t}"),
    })?;
    let mut instants: Vec<f64> = Vec::new();
    let mut zero: Option<Instant> = None;
    for ligne in BufReader::new(r.into_reader()).lines() {
        let Ok(l) = ligne else { break };
        let Some(d) = l.strip_prefix("data:").map(str::trim) else { continue };
        if d == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(d) else { continue };
        let delta = v.pointer("/choices/0/delta");
        let a_du_texte = delta.is_some_and(|x| ["content", "reasoning_content", "reasoning"].iter().any(|k| x.get(*k).and_then(|c| c.as_str()).is_some_and(|s| !s.is_empty())));
        if a_du_texte {
            let z = *zero.get_or_insert_with(Instant::now);
            instants.push(z.elapsed().as_secs_f64());
            if instants.len() % 20 == 0 {
                debut_rapport(&format!("{} tokens reçus…", instants.len()));
            }
        }
    }
    let (toks, toks_min) = vitesses_depuis_instants(&instants).ok_or_else(|| "réponse trop courte pour mesurer la vitesse".to_string())?;
    Ok(Vitesse { toks, toks_min, tokens: instants.len() as u32, date_ms: stockage::maintenant_ms() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GO: u64 = 1024;

    #[test]
    fn niveau_selon_les_seuils() {
        assert_eq!(calculer_niveau(0, 0, 16 * GO), Niveau::Modeste);
        assert_eq!(calculer_niveau(4 * GO, 4 * GO, 64 * GO), Niveau::Modeste);
        assert_eq!(calculer_niveau(6 * GO, 6 * GO, 16 * GO), Niveau::Correct);
        assert_eq!(calculer_niveau(11 * GO, 11 * GO, 64 * GO), Niveau::Correct);
        assert_eq!(calculer_niveau(12 * GO, 12 * GO, 16 * GO), Niveau::Puissant);
        assert_eq!(calculer_niveau(23 * GO, 23 * GO, 64 * GO), Niveau::Puissant);
        // une carte « 12 Go » annonce 12 227 Mo : c'est bien du Puissant
        assert_eq!(calculer_niveau(12227, 12227, 32 * GO), Niveau::Puissant);
        // Ultra : 24 Go ET 32 Go de RAM
        assert_eq!(calculer_niveau(24 * GO, 24 * GO, 32 * GO), Niveau::Ultra);
        assert_eq!(calculer_niveau(24 * GO, 24 * GO, 16 * GO), Niveau::Puissant);
        // ou 48 Go de VRAM au total
        assert_eq!(calculer_niveau(24 * GO, 48 * GO, 16 * GO), Niveau::Ultra);
    }

    #[test]
    fn lecture_de_nvidia_smi() {
        let g = analyser_nvidia_smi("NVIDIA GeForce RTX 5070, 12227 MiB, 10373 MiB\n");
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].vram_mo, g[0].libre_mo), (12227, Some(10373)));
        assert!(analyser_nvidia_smi("erreur").is_empty());
    }

    #[test]
    fn vitesse_constante_ou_pas() {
        // 20 tokens/s régulier
        let t: Vec<f64> = (0..100).map(|i| i as f64 * 0.05).collect();
        let (g, m) = vitesses_depuis_instants(&t).unwrap();
        assert!((g - 20.0).abs() < 0.5 && (m - 20.0).abs() < 0.5);
        assert!(Vitesse { toks: g, toks_min: m, ..Default::default() }.suffisante());
        // rapide au début, puis ça ralentit : la moyenne passe, pas la constance
        let mut t2: Vec<f64> = (0..80).map(|i| i as f64 * 0.01).collect();
        let fin = *t2.last().unwrap();
        t2.extend((1..=20).map(|i| fin + i as f64 * 0.2));
        let (g2, m2) = vitesses_depuis_instants(&t2).unwrap();
        assert!(g2 >= SEUIL_VITESSE_TOKS && m2 < SEUIL_VITESSE_TOKS);
        assert!(!Vitesse { toks: g2, toks_min: m2, ..Default::default() }.suffisante());
        assert!(vitesses_depuis_instants(&[0.0, 0.1]).is_none());
    }

    #[test]
    fn noms_des_modeles_installes() {
        let v = json!({"models": [{"name": "qwen3.5:9b"}, {"name": "gpt-oss:20b"}]});
        assert_eq!(noms_installes(&v), vec!["qwen3.5:9b", "gpt-oss:20b"]);
        assert_eq!(noms_installes(&json!({"data": [{"id": "x/y"}]})), vec!["x/y"]);
    }
}
