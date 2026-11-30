//! Journal : %APPDATA%\Jarvis\jarvis-voix.log (ou JARVIS_VOIX_LOG), une ligne par evenement, remis a zero a 1 Mo.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static FICHIER: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

pub fn chemin() -> PathBuf {
    if let Ok(p) = std::env::var("JARVIS_VOIX_LOG") {
        return PathBuf::from(p);
    }
    let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    base.join("Jarvis").join("jarvis-voix.log")
}

pub fn ouvrir() {
    let p = chemin();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::rename(&p, p.with_extension("log.1"));
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = FICHIER.set(Mutex::new(f));
    }
}

pub fn ecrire(niveau: &str, message: &str) {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (h, m, s) = ((t / 3600) % 24, (t / 60) % 60, t % 60);
    if let Some(f) = FICHIER.get() {
        if let Ok(mut f) = f.lock() {
            let _ = writeln!(f, "{h:02}:{m:02}:{s:02} {niveau:<5} voix: {message}");
        }
    }
}

#[macro_export]
macro_rules! info { ($($a:tt)*) => { $crate::journal::ecrire("INFO", &format!($($a)*)) } }
#[macro_export]
macro_rules! avert { ($($a:tt)*) => { $crate::journal::ecrire("WARN", &format!($($a)*)) } }
#[macro_export]
macro_rules! erreur { ($($a:tt)*) => { $crate::journal::ecrire("ERROR", &format!($($a)*)) } }
