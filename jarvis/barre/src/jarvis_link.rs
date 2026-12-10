//! Lien avec Jarvis (assistant vocal, API sur 127.0.0.1:47801) : on vérifie qu'il est là toutes les 5 s,
//! on lui envoie les questions du chat de l'île, et on le lance au démarrage si besoin.
//! Aucun en-tête Origin n'est envoyé (Jarvis refuse les requêtes venant d'une page web).

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::data::{Msg, Out};

pub const BASE: &str = "http://127.0.0.1:47801";

/// Ajoute le jeton des API locales (fichier jeton-api du dossier Jarvis) à une requête vers Jarvis ; sa valeur n'est jamais journalisée.
pub fn avec_jeton(req: ureq::Request) -> ureq::Request {
    match crate::jeton::lire() {
        Some(j) => req.set(crate::jeton::ENTETE, &j),
        None => req,
    }
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(2)).timeout(Duration::from_secs(secs)).build()
}

/// GET /etat de Jarvis : (état, micro) s'il répond.
pub fn status() -> Option<(String, bool)> {
    if crate::ia::coupee() {
        return None;
    }
    let v: Value = avec_jeton(agent(3).get(&format!("{BASE}/etat"))).call().ok()?.into_json().ok()?;
    if v["ok"].as_bool() == Some(false) {
        return None;
    }
    Some((v["etat"].as_str().unwrap_or("repos").to_string(), v["micro"].as_bool().unwrap_or(true)))
}

/// GET d'une API de Jarvis (réglages…), avec le jeton. Rien si l'IA est coupée.
pub fn get(path: &str, secs: u64) -> Result<Value, String> {
    if crate::ia::coupee() {
        return Err("L'IA est coupée (bouton IA de l'île).".to_string());
    }
    avec_jeton(agent(secs).get(&format!("{BASE}{path}")))
        .call()
        .map_err(|e| match e {
            ureq::Error::Transport(_) => "Jarvis ne répond pas.".to_string(),
            e => crate::accounts::http_err(e),
        })?
        .into_json::<Value>()
        .map_err(|e| e.to_string())
}

pub fn post(path: &str, body: Value, secs: u64) -> Result<Value, String> {
    // IA coupée : aucune requête vers Jarvis (sauf pour l'éteindre)
    if crate::ia::coupee() && path != "/quitter" {
        return Err("L'IA est coupée (bouton IA de l'île).".to_string());
    }
    post_brut(path, body, secs)
}

fn post_brut(path: &str, body: Value, secs: u64) -> Result<Value, String> {
    avec_jeton(agent(secs).post(&format!("{BASE}{path}")))
        .send_json(body)
        .map_err(|e| match e {
            ureq::Error::Transport(_) => "Jarvis ne répond pas.".to_string(),
            e => crate::accounts::http_err(e),
        })?
        .into_json::<Value>()
        .map_err(|e| e.to_string())
}

/// Envoie sans attendre la réponse (écouter, micro, oublier, quitter).
pub fn fire(path: &'static str, body: Value) {
    std::thread::spawn(move || {
        if let Err(e) = post(path, body, 5) {
            crate::sys::log(&format!("Jarvis {path} : {e}"));
        }
    });
}

/// Question du chat de l'île posée à Jarvis ; la réponse revient comme une réponse d'IA.
pub fn ask(out: Out, id: u64, texte: String) {
    std::thread::spawn(move || {
        let r = post("/demander", json!({"texte": texte, "source": "ile"}), 90).and_then(|v| {
            v["reponse"].as_str().map(|s| s.to_string()).ok_or_else(|| v["erreur"].as_str().unwrap_or("réponse vide de Jarvis").to_string())
        });
        out.send(Msg::Answer(id, r));
    });
}

/// Fil de surveillance : état de Jarvis toutes les 5 s. Lance Jarvis au démarrage s'il ne répond pas.
pub fn spawn(out: Out, autostart: bool, manual: String) {
    let _ = std::thread::Builder::new().name("jarvis".into()).spawn(move || {
        let mut first = true;
        loop {
            let st = status();
            if first && st.is_none() && autostart && !crate::ia::coupee() {
                launch(&manual);
            }
            first = false;
            out.send(Msg::JarvisLink(st));
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// Cherche Jarvis.exe : chemin donné, dossier de givre.exe, puis jarvis\Jarvis.exe en remontant jusqu'à 4 dossiers.
pub fn find_exe(manual: &str) -> Option<PathBuf> {
    let m = manual.trim().trim_matches('"');
    if !m.is_empty() {
        let p = PathBuf::from(m);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?.to_path_buf();
    let direct = dir.join("Jarvis.exe");
    if direct.is_file() {
        return Some(direct);
    }
    for _ in 0..=4 {
        let p = dir.join("jarvis").join("Jarvis.exe");
        if p.is_file() {
            return Some(p);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

/// Lance Jarvis sans fenêtre. Introuvable : on ne fait rien.
/// Jarvis.exe tourne avec la voix coupée : il attend l'événement « Local\Jarvis-voix ».
/// `allumer` = le déclencher (la voix redémarre). false = Jarvis.exe ne tourne pas.
fn evenement_voix(allumer: bool) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent};
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    let nom: Vec<u16> = "Local\\Jarvis-voix".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, nom.as_ptr());
        if h.is_null() {
            return false;
        }
        if allumer {
            SetEvent(h);
        }
        CloseHandle(h);
    }
    true
}

/// « Allumer la voix » : Jarvis.exe la relance s'il attend, sinon on lance Jarvis.exe.
pub fn allumer_voix(manual: &str) {
    if crate::ia::coupee() {
        return;
    }
    if !evenement_voix(true) {
        launch(manual);
    }
}

pub fn launch(manual: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if crate::ia::coupee() {
        crate::sys::log("IA coupée : je ne lance pas Jarvis.exe");
        return;
    }
    // Jarvis.exe est déjà là (voix coupée ou en train de démarrer) : c'est lui qui s'en occupe
    if evenement_voix(false) {
        crate::sys::log("Jarvis.exe tourne déjà : je ne le relance pas");
        return;
    }
    let Some(p) = find_exe(manual) else {
        crate::sys::log("Jarvis.exe introuvable : pas de lancement");
        return;
    };
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    match std::process::Command::new(&p).current_dir(dir).creation_flags(CREATE_NO_WINDOW).spawn() {
        Ok(_) => crate::sys::log(&format!("Jarvis lancé : {}", p.display())),
        Err(e) => crate::sys::log(&format!("Jarvis : lancement impossible ({e})")),
    }
}

/// Redémarre Jarvis (la voix) sans fermer l'appli : POST /redemarrer (Jarvis.exe relance le moteur).
/// S'il ne revient pas (ou ne répondait pas), on le relance nous-mêmes.
pub fn restart(manual: String) {
    std::thread::spawn(move || {
        if post("/redemarrer", json!({}), 5).is_ok() {
            std::thread::sleep(Duration::from_secs(3));
            for _ in 0..20 {
                if status().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        // voix coupée : Jarvis.exe attend, on la rallume
        allumer_voix(&manual);
    });
}

// ───────────────────────── « Couper l'IA » / « Allumer l'IA » ─────────────────────────

/// Fichier %APPDATA%\Jarvis\ia-coupee : lu par Jarvis.exe (il ne lance pas le moteur quand l'IA est coupée).
fn marqueur() -> Option<PathBuf> {
    crate::config::dir().parent().map(|d| d.join("ia-coupee"))
}

pub fn ecrire_marqueur(coupee: bool) {
    let Some(f) = marqueur() else { return };
    if coupee {
        let _ = std::fs::write(f, "IA coupée depuis l'île de Jarvis : seul JarvisBarre.exe tourne.");
    } else {
        let _ = std::fs::remove_file(f);
    }
}

struct Proc {
    pid: u32,
    parent: u32,
    nom: String,
}

fn processus() -> Vec<Proc> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let mut v = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return v;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            v.push(Proc { pid: e.th32ProcessID, parent: e.th32ParentProcessID, nom: String::from_utf16_lossy(&e.szExeFile[..n]) });
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    v
}

fn tuer(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

fn chemin_exe(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n as usize])))
    }
}

/// Jarvis.exe (celui de ce dossier) et son moteur Python (fils de Jarvis.exe) : leurs PID, le moteur d'abord.
fn processus_jarvis(manual: &str) -> Vec<u32> {
    let dossier = find_exe(manual).and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let tous = processus();
    let lanceurs: Vec<u32> = tous
        .iter()
        .filter(|p| p.nom.eq_ignore_ascii_case("Jarvis.exe"))
        .filter(|p| match (&dossier, chemin_exe(p.pid)) {
            (Some(d), Some(c)) => c.parent().is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case(&d.to_string_lossy())),
            _ => true,
        })
        .map(|p| p.pid)
        .collect();
    let mut v: Vec<u32> = tous
        .iter()
        .filter(|p| lanceurs.contains(&p.parent) && (p.nom.eq_ignore_ascii_case("python.exe") || p.nom.eq_ignore_ascii_case("pythonw.exe")))
        .map(|p| p.pid)
        .collect();
    v.extend(lanceurs);
    v
}

/// L'Ollama lancé par Jarvis (core/ollama.py note son PID) : on le tue, avec ses fils, si le PID est bien un Ollama.
fn arreter_ollama_de_jarvis() {
    let Some(f) = crate::config::dir().parent().map(|d| d.join("ollama-lance-par-jarvis.json")) else { return };
    let Some(pid) = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["pid"].as_u64()) else { return };
    let tous = processus();
    if tous.iter().any(|p| p.pid == pid as u32 && p.nom.to_lowercase().starts_with("ollama")) {
        let mut a_tuer = vec![pid as u32];
        let mut i = 0;
        while i < a_tuer.len() {
            let pere = a_tuer[i];
            let fils: Vec<u32> = tous.iter().filter(|p| p.parent == pere && !a_tuer.contains(&p.pid)).map(|p| p.pid).collect();
            a_tuer.extend(fils);
            i += 1;
        }
        crate::sys::log(&format!("IA coupée : j'arrête Ollama (lancé par Jarvis, PID {pid})"));
        for p in a_tuer {
            tuer(p);
        }
    }
    let _ = std::fs::remove_file(f);
}

/// Une coupure est en cours (on attend qu'elle finisse avant de rallumer).
static COUPURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// « Couper l'IA » (dans un fil) : le moteur Python et Jarvis.exe s'arrêtent, puis LM Studio et Ollama sont déchargés.
/// `ia::regler_coupee(true)` doit déjà être fait.
pub fn couper_ia(manual: String, stop_lmstudio: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    ecrire_marqueur(true);
    COUPURE.store(true, SeqCst);
    let _ = std::thread::Builder::new().name("couper-ia".into()).spawn(move || {
        let _ = post_brut("/couper-voix", json!({}), 3);
        // le moteur sort avec le code 4 et Jarvis.exe le suit ; filet de sécurité après ~3 s
        for _ in 0..12 {
            if processus_jarvis(&manual).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if crate::ia::coupee() {
            for pid in processus_jarvis(&manual) {
                crate::sys::log(&format!("IA coupée : je termine le processus {pid} de Jarvis"));
                tuer(pid);
            }
            crate::ia::arreter_lmstudio_ex(stop_lmstudio);
            crate::ia::decharger_ollama();
            arreter_ollama_de_jarvis();
        }
        COUPURE.store(false, SeqCst);
    });
}

/// « Allumer l'IA » (dans un fil) : après la fin d'une coupure éventuelle, on relance Jarvis.exe.
/// `ia::regler_coupee(false)` doit déjà être fait.
pub fn rallumer_ia(manual: String) {
    ecrire_marqueur(false);
    let _ = std::thread::Builder::new().name("allumer-ia".into()).spawn(move || {
        for _ in 0..100 {
            if !COUPURE.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        allumer_voix(&manual);
    });
}

/// Retire les balises <think>…</think> qu'ajoutent certains modèles.
pub fn strip_think(s: &str) -> String {
    let mut out = s.to_string();
    while let (Some(a), Some(b)) = (out.find("<think>"), out.find("</think>")) {
        if b < a {
            break;
        }
        out.replace_range(a..b + "</think>".len(), "");
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn balises_think() {
        assert_eq!(super::strip_think("<think>hmm\nbon</think>\nBonjour !"), "Bonjour !");
        assert_eq!(super::strip_think("Salut"), "Salut");
    }
}

/// Fait dire `texte` par la voix de Jarvis (POST /dire), dans un fil à part. Sans effet si l'IA est coupée ou si
/// JarvisVoix ne tourne pas : la réponse reste alors affichée seulement.
pub fn dire(texte: String) {
    if texte.trim().is_empty() || crate::ia::coupee() {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = post("/dire", json!({"texte": texte}), 5) {
            crate::sys::log(&format!("Agent : voix indisponible ({e})"));
        }
    });
}
