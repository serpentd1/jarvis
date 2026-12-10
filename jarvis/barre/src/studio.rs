//! Bouton « Studio » : ouvre (ou ramène au premier plan) l'appli Jarvis Studio.

use std::path::{Path, PathBuf};
use std::ptr::null;

use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR, MB_OK, SW_RESTORE};

const TITRE: &str = "Jarvis Studio";
const EXE: &str = "JarvisStudio.exe";

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Remonte depuis l'exe de la barre jusqu'au dossier `jarvis\`, puis `studio\target\release\JarvisStudio.exe`.
/// Secours : variable JARVIS_STUDIO (chemin enregistré), puis le PATH.
fn trouver_exe() -> Option<PathBuf> {
    // installation : JarvisStudio.exe à côté de JarvisBarre.exe
    if let Some(p) = std::env::current_exe().ok().and_then(|me| me.parent().map(|d| d.join(EXE))).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Ok(me) = std::env::current_exe() {
        for d in me.ancestors().skip(1) {
            let est_jarvis = d.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("jarvis")).unwrap_or(false);
            if est_jarvis {
                let p = d.join("studio").join("target").join("release").join(EXE);
                if p.is_file() {
                    return Some(p);
                }
                break;
            }
        }
    }
    if let Some(p) = std::env::var_os("JARVIS_STUDIO").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    std::env::var_os("PATH").and_then(|v| std::env::split_paths(&v).map(|d| d.join(EXE)).find(|p| p.is_file()))
}

fn erreur(msg: &str) {
    let msg = msg.to_string();
    // dans un fil à part : la boîte de dialogue bloque, et la barre ne doit pas se figer
    std::thread::spawn(move || unsafe {
        MessageBoxW(std::ptr::null_mut(), large(&msg).as_ptr(), large("Jarvis").as_ptr(), MB_OK | MB_ICONERROR);
    });
}

/// Sans texte : ramène Jarvis Studio au premier plan s'il est déjà ouvert, sinon le lance.
/// Avec texte : lance Studio avec `--envoyer "<texte>"` (nouvelle conversation, message envoyé).
pub fn ouvrir_studio(envoyer: Option<&str>) {
    let envoyer = envoyer.map(str::trim).filter(|t| !t.is_empty());
    if envoyer.is_none() {
        unsafe {
            let h = FindWindowW(null(), large(TITRE).as_ptr());
            if !h.is_null() {
                if IsIconic(h) != 0 {
                    ShowWindow(h, SW_RESTORE);
                }
                SetForegroundWindow(h);
                return;
            }
        }
    }
    let Some(exe) = trouver_exe() else {
        erreur("Jarvis Studio est introuvable. Compile-le d'abord (dossier jarvis\\studio, cargo build --release).");
        return;
    };
    let dossier = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut cmd = std::process::Command::new(&exe);
    cmd.current_dir(&dossier);
    if let Some(t) = envoyer {
        cmd.arg("--envoyer").arg(t);
    }
    if let Err(e) = cmd.spawn() {
        erreur(&format!("Impossible de lancer Jarvis Studio : {e}"));
    }
}

/// Lance Studio réduit (`--reduit`, sans fenêtre au premier plan) pour l'agent de l'île.
/// Si la fenêtre de Studio existe déjà, on ne relance rien (une seule instance) : l'appelant attend simplement api.json.
pub fn ouvrir_studio_reduit() -> Result<(), String> {
    unsafe {
        if !FindWindowW(null(), large(TITRE).as_ptr()).is_null() {
            return Ok(());
        }
    }
    let exe = trouver_exe().ok_or_else(|| "Jarvis Studio est introuvable (compile-le dans jarvis\\studio).".to_string())?;
    let dossier = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    std::process::Command::new(&exe).current_dir(&dossier).arg("--reduit").spawn().map(|_| ()).map_err(|e| format!("Impossible de lancer Jarvis Studio : {e}"))
}
