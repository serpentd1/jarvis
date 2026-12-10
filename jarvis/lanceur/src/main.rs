#![windows_subsystem = "windows"]
//! Jarvis.exe — lance le moteur de Jarvis (Python, dans .venv) sans aucune fenêtre.
//! - une seule instance à la fois ;
//! - relance le moteur s'il plante (mais abandonne s'il plante en boucle) ;
//! - « Redémarrer Jarvis » (code 3) le relance tout de suite, « Quitter » (code 0) arrête tout ;
//! - « Couper l'IA » (code 4) : le moteur s'arrête, la barre reste, et Jarvis.exe se termine aussi ;
//!   « Allumer l'IA » : la barre relance Jarvis.exe. Fichier %APPDATA%\Jarvis\ia-coupee = IA coupée,
//!   pas de moteur (au démarrage de Windows : seulement la barre) ;
//! - « Allumer la voix au démarrage du PC » décoché (fichier %APPDATA%\Jarvis\sans-voix-au-demarrage) :
//!   au démarrage de Windows, seulement la barre ;
//! - le moteur est JarvisVoix.exe (voix, API 127.0.0.1:47801, registre d'outils Rust). Il lance lui-meme, a la
//!   demande, le Python de secours (`main.py --modules`) dans son propre job : tuer Jarvis.exe (job) emporte
//!   JarvisVoix, dont le job emporte Python. JarvisVoix sort avec les memes codes que l'ancien moteur (0, 3, 4) ;
//!   il est relance s'il plante. Cherche a cote de Jarvis.exe, puis dans voix\target\release\.
//!   Secours : l'argument `--voix-python` (ou le fichier %APPDATA%\Jarvis\voix-python, ou JarvisVoix.exe absent)
//!   lance l'ancien moteur vocal tout en Python ;
//! - si on tue Jarvis.exe, le moteur s'arrête aussi (objet « job » de Windows),
//!   sans emporter les programmes que Jarvis a lancés (Givre, Discord…).

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, OpenMutexW, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};

const SANS_FENETRE: u32 = 0x0800_0000;
const CODE_REDEMARRER: i32 = 3;
const CODE_SANS_VOIX: i32 = 4;
/// Droit d'attendre un objet (pour savoir si la barre tourne encore).
const SYNCHRONIZE: u32 = 0x0010_0000;

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn alerte(texte: &str) {
    unsafe {
        MessageBoxW(std::ptr::null_mut(), large(texte).as_ptr(), large("Jarvis").as_ptr(), MB_OK | MB_ICONWARNING);
    }
}

/// Demande à la barre de Jarvis (127.0.0.1:47802) d'ouvrir la grande île. Sans réponse : rien.
fn ouvrir_grande_ile() {
    use std::io::Write;
    let corps = r#"{"quoi":"grande","section":"accueil"}"#;
    // jeton des API locales (fichier cree par la barre : %APPDATA%\Jarvis\jeton-api) ; sa valeur n'est jamais journalisee
    let jeton = std::env::var_os("APPDATA")
        .and_then(|a| std::fs::read_to_string(std::path::Path::new(&a).join("Jarvis").join("jeton-api")).ok())
        .map(|j| format!("X-Jarvis-Jeton: {}\r\n", j.trim()))
        .unwrap_or_default();
    let adresse = std::net::SocketAddr::from(([127, 0, 0, 1], 47802));
    if let Ok(mut flux) = std::net::TcpStream::connect_timeout(&adresse, Duration::from_secs(2)) {
        let _ = flux.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = write!(
            flux,
            "POST /ouvrir HTTP/1.1\r\nHost: 127.0.0.1\r\n{jeton}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corps}",
            corps.len()
        );
        let _ = std::io::Read::read(&mut flux, &mut [0u8; 256]);
    }
}

/// La barre de Jarvis (l'île) : à côté de Jarvis.exe une fois installé, sinon la version compilée.
fn barre_exe(dossier: &std::path::Path) -> Option<PathBuf> {
    [dossier.join("JarvisBarre.exe"), dossier.join("barre").join("target").join("release").join("JarvisBarre.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

/// Jarvis Studio (JarvisStudio.exe) : a cote de Jarvis.exe, sinon la version compilee (studio\target\release\).
fn studio_exe(dossier: &std::path::Path) -> Option<PathBuf> {
    [dossier.join("JarvisStudio.exe"), dossier.join("studio").join("target").join("release").join("JarvisStudio.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

fn fenetre_studio() -> windows_sys::Win32::Foundation::HWND {
    let titre = large("Jarvis Studio");
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(std::ptr::null(), titre.as_ptr()) }
}

/// Valeur de `[studio] demarrage` : config.defaut.toml puis config.toml (le dernier gagne). Defaut : "reduit".
fn studio_demarrage(dossier: &std::path::Path) -> String {
    let mut mode = String::from("reduit");
    for nom in ["config.defaut.toml", "config.toml"] {
        let Ok(texte) = std::fs::read_to_string(dossier.join(nom)) else { continue };
        let mut dans_studio = false;
        for ligne in texte.lines() {
            let l = ligne.trim();
            if l.starts_with('[') {
                dans_studio = l.split('#').next().unwrap_or("").trim() == "[studio]";
            } else if dans_studio {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim() == "demarrage" {
                        let v = v.split('#').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
                        mode = v.trim().to_lowercase();
                    }
                }
            }
        }
    }
    mode
}

/// Meme regle que JarvisVoix : `[studio] demarrage` = reduit (defaut, argument --reduit) / ouvert / non ;
/// un seul exemplaire (rien si la fenetre « Jarvis Studio » existe deja).
fn lancer_studio(dossier: &std::path::Path) {
    let mode = studio_demarrage(dossier);
    if mode == "non" || !fenetre_studio().is_null() {
        return;
    }
    let Some(exe) = studio_exe(dossier) else { return };
    let mut c = Command::new(&exe);
    if mode != "ouvert" {
        c.arg("--reduit");
    }
    let _ = c
        .current_dir(exe.parent().unwrap_or(dossier))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0000_0008 | 0x0000_0200) // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        .spawn();
}

/// La barre tourne-t-elle ? (elle garde le verrou « JarvisBarre-instance-unique »)
fn barre_vivante() -> bool {
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, large("JarvisBarre-instance-unique").as_ptr());
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

/// Voix coupée : on attend que la barre la redemande. false = la barre s'est fermée (tout s'arrête).
fn attendre_voix(evenement: HANDLE) -> bool {
    let mut absente = 0;
    loop {
        if unsafe { WaitForSingleObject(evenement, 2000) } == WAIT_OBJECT_0 {
            return true;
        }
        // la barre peut se relancer (mise à jour…) : on lui laisse 10 s avant de tout arrêter
        absente = if barre_vivante() { 0 } else { absente + 1 };
        if absente >= 5 {
            return false;
        }
    }
}

/// JarvisVoix.exe (la voix en Rust) : à côté de Jarvis.exe, sinon dans voix\target\release\.
fn voix_exe(dossier: &std::path::Path) -> Option<PathBuf> {
    [dossier.join("JarvisVoix.exe"), dossier.join("voix").join("target").join("release").join("JarvisVoix.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

/// Ancien moteur vocal tout en Python : argument `--voix-python` ou fichier %APPDATA%\Jarvis\voix-python.
fn voix_python_demandee() -> bool {
    std::env::args().any(|a| a == "--voix-python")
        || std::env::var("APPDATA").is_ok_and(|a| PathBuf::from(a).join("Jarvis").join("voix-python").is_file())
}

fn lancer_voix(exe: &std::path::Path, dossier: &std::path::Path, job: Option<HANDLE>) -> Option<std::process::Child> {
    let enfant = Command::new(exe)
        .arg("--dossier")
        .arg(dossier)
        .arg("--lanceur")
        .arg(std::process::id().to_string())
        .current_dir(dossier)
        .creation_flags(SANS_FENETRE)
        .spawn()
        .ok()?;
    if let Some(job) = job {
        unsafe {
            AssignProcessToJobObject(job, enfant.as_raw_handle() as HANDLE);
        }
    }
    Some(enfant)
}

/// Démarrage de Windows sans la voix : demandé par la barre (réglage « Allumer la voix au démarrage du PC »).
fn demarrer_sans_voix() -> bool {
    let depuis_windows = std::env::args().any(|a| a == "--demarrage") || unsafe { GetTickCount64() } < 4 * 60 * 1000;
    let fichier = std::env::var("APPDATA").map(|a| PathBuf::from(a).join("Jarvis").join("sans-voix-au-demarrage"));
    depuis_windows && fichier.is_ok_and(|f| f.is_file())
}

/// L'IA est coupée : fichier %APPDATA%\Jarvis\ia-coupee, écrit par la barre.
fn ia_coupee() -> bool {
    std::env::var("APPDATA").is_ok_and(|a| PathBuf::from(a).join("Jarvis").join("ia-coupee").is_file())
}

fn creer_job() -> Option<HANDLE> {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        Some(job)
    }
}

fn main() {
    unsafe {
        CreateMutexW(std::ptr::null(), 0, large("Local\\Jarvis-lanceur").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Jarvis tourne déjà : un double-clic sur le raccourci ouvre la grande île au lieu de ne rien faire
            ouvrir_grande_ile();
            return;
        }
    }
    let dossier = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    // IA coupée (fichier écrit par la barre) : pas de moteur ; au démarrage de Windows seulement la barre
    if ia_coupee() {
        if barre_vivante() {
            ouvrir_grande_ile();
        } else if let Some(b) = barre_exe(&dossier) {
            let _ = Command::new(&b).current_dir(b.parent().unwrap_or(&dossier)).creation_flags(SANS_FENETRE).spawn();
            lancer_studio(&dossier);
        }
        return;
    }
    // On lance directement le vrai python.exe (celui indiqué par .venv\pyvenv.cfg), sans fenêtre, en lui
    // désignant l'environnement de Jarvis (__PYVENV_LAUNCHER__). Pas de pythonw.exe ni de « trampoline » :
    // certains antivirus (F-Secure DeepGuard…) les suppriment ou les bloquent.
    let venv = dossier.join(".venv");
    let scripts = venv.join("Scripts");
    let base = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok().and_then(|cfg| {
        cfg.lines()
            .find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "home").map(|(_, v)| PathBuf::from(v.trim())))
    });
    let interpretes = [
        base.as_ref().map(|b| (b.join("python.exe"), true)),
        Some((scripts.join("python.exe"), false)),
        Some((scripts.join("pythonw.exe"), false)),
    ];
    let choix = interpretes.into_iter().flatten().find(|(p, _)| p.is_file());
    let script = dossier.join("main.py");
    // JarvisVoix.exe est le moteur : sans Python, il tourne quand même (seul le secours Python manquera)
    let voix_rust = if voix_python_demandee() { None } else { voix_exe(&dossier) };
    let (python, direct) = match choix.filter(|_| script.is_file()) {
        Some(x) => x,
        None if voix_rust.is_some() => (PathBuf::new(), false),
        None => {
        alerte(
            "Jarvis ne trouve pas Python à côté de Jarvis.exe.\n\n\
             - Si Jarvis n'est pas encore installé : lance « Installer-Jarvis ».\n\
             - Sinon, ton antivirus a peut-être mis un fichier en quarantaine : restaure-le, \
             ajoute une exception pour le dossier de Jarvis, puis relance l'installeur.",
        );
        return;
        }
    };
    let job = creer_job();
    // la barre fait « SetEvent » sur cet événement pour rallumer la voix
    let evenement = unsafe { CreateEventW(std::ptr::null(), 0, 0, large("Local\\Jarvis-voix").as_ptr()) };
    if demarrer_sans_voix() {
        if !barre_vivante() {
            if let Some(b) = barre_exe(&dossier) {
                let _ = Command::new(&b).current_dir(b.parent().unwrap_or(&dossier)).creation_flags(SANS_FENETRE).spawn();
                lancer_studio(&dossier);
            }
        }
        std::thread::sleep(Duration::from_secs(3));
        if evenement.is_null() || !attendre_voix(evenement) {
            return;
        }
    }
    let mut plantages: Vec<Instant> = Vec::new();
    loop {
        // Le moteur : JarvisVoix.exe (toute l'API 47801, la voix, le registre Rust ; il lance lui-meme le Python de
        // secours a la demande, dans son propre job). Secours : l'ancien moteur tout en Python (--voix-python).
        let mut moteur = if let Some(exe) = &voix_rust {
            match lancer_voix(exe, &dossier, job) {
                Some(m) => m,
                None => {
                    alerte("Impossible de démarrer JarvisVoix.exe.");
                    return;
                }
            }
        } else {
            let mut commande = Command::new(&python);
            commande
                .arg(&script)
                .arg("--service")
                .arg("--lanceur")
                .arg(std::process::id().to_string())
                .current_dir(&dossier)
                .creation_flags(SANS_FENETRE);
            if direct {
                commande.env("__PYVENV_LAUNCHER__", scripts.join("python.exe"));
            }
            let m = match commande.spawn() {
                Ok(m) => m,
                Err(e) => {
                    alerte(&format!("Impossible de démarrer Jarvis : {e}"));
                    return;
                }
            };
            if let Some(job) = job {
                unsafe {
                    AssignProcessToJobObject(job, m.as_raw_handle() as HANDLE);
                }
            }
            m
        };
        let code = loop {
            match moteur.try_wait() {
                Ok(Some(statut)) => break statut.code(),
                Ok(None) => {}
                Err(_) => break None,
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        match code {
            Some(0) => return,
            Some(CODE_REDEMARRER) => continue,
            // IA coupée depuis l'île : on s'en va aussi, la barre relancera Jarvis.exe pour « Allumer l'IA »
            Some(CODE_SANS_VOIX) => return,
            _ => {}
        }
        plantages.retain(|t| t.elapsed() < Duration::from_secs(120));
        plantages.push(Instant::now());
        if plantages.len() >= 4 {
            alerte("Jarvis s'est arrêté plusieurs fois de suite.\n\nRegarde le journal : %APPDATA%\\Jarvis\\jarvis-voix.log");
            return;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
