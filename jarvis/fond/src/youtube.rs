//! --youtube : télécharge la vidéo SEULE (sans audio) avec yt-dlp, dans %LOCALAPPDATA%\Jarvis\fonds\<id>.<ext>.
//! Rien n'est téléchargé tant que yt-dlp est absent : on quitte avec SORTIE_YTDLP_ABSENT.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::Foundation::HANDLE;

use crate::{SORTIE_TELECHARGEMENT, SORTIE_YTDLP_ABSENT, arret_demande, dossier_jarvis, log};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FORMAT: &str = "bv*[vcodec^=avc1][height<=1080]/bv*[height<=1080]/bv*";
const EXTENSIONS: [&str; 4] = ["mp4", "webm", "mkv", "mov"];

/// yt-dlp : PATH, puis à côté de l'exe, puis %LOCALAPPDATA%\Jarvis\outils\yt-dlp.exe.
fn trouver_ytdlp() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let c = d.join("yt-dlp.exe");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            let c = d.join("yt-dlp.exe");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    let c = dossier_jarvis().join("outils").join("yt-dlp.exe");
    c.is_file().then_some(c)
}

/// Identifiant de la vidéo (v=…, youtu.be/…, /shorts/…, /embed/…, /live/…), nettoyé pour un nom de fichier.
fn id_video(url: &str) -> String {
    let nettoie = |s: &str| -> String {
        s.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()
    };
    let mut id = String::new();
    if let Some(i) = url.find("v=") {
        if i > 0 && matches!(url.as_bytes()[i - 1], b'?' | b'&') {
            id = nettoie(&url[i + 2..]);
        }
    }
    if id.is_empty() {
        for marque in ["youtu.be/", "/shorts/", "/embed/", "/live/"] {
            if let Some(i) = url.find(marque) {
                id = nettoie(&url[i + marque.len()..]);
                break;
            }
        }
    }
    if id.is_empty() {
        // Repli : empreinte simple de l'URL.
        let mut h: u64 = 0xcbf29ce484222325;
        for b in url.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        id = format!("url-{h:016x}");
    }
    id
}

fn fichier_en_cache(dossier: &Path, id: &str) -> Option<PathBuf> {
    for ext in EXTENSIONS {
        let p = dossier.join(format!("{id}.{ext}"));
        if p.is_file() && std::fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}

/// Ok(Some(fichier)) ; Ok(None) si l'arrêt a été demandé pendant le téléchargement ; Err((code de sortie, message)).
pub fn telecharger(url: &str, stop: HANDLE) -> Result<Option<PathBuf>, (i32, String)> {
    let id = id_video(url);
    let dossier = dossier_jarvis().join("fonds");
    let _ = std::fs::create_dir_all(&dossier);
    if let Some(p) = fichier_en_cache(&dossier, &id) {
        log(&format!("youtube : fichier déjà en cache ({})", p.display()));
        return Ok(Some(p));
    }
    let Some(ytdlp) = trouver_ytdlp() else {
        return Err((
            SORTIE_YTDLP_ABSENT,
            "yt-dlp.exe introuvable (PATH, dossier de l'exe, %LOCALAPPDATA%\\Jarvis\\outils) : installation nécessaire"
                .to_string(),
        ));
    };
    log(&format!("youtube : téléchargement de {id} avec {}", ytdlp.display()));
    let modele = dossier.join(format!("{id}.%(ext)s"));
    let mut cmd = Command::new(&ytdlp);
    cmd.args(["-f", FORMAT, "--no-playlist", "--no-warnings", "--no-progress", "-q", "-o"])
        .arg(&modele)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let mut enfant = cmd.spawn().map_err(|e| (SORTIE_TELECHARGEMENT, format!("yt-dlp ne démarre pas : {e}")))?;
    // Attente sans boucle active : on sonde toutes les 250 ms (arrêt possible pendant le téléchargement).
    let statut = loop {
        match enfant.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err((SORTIE_TELECHARGEMENT, format!("yt-dlp : {e}"))),
        }
        if arret_demande(stop) {
            let _ = enfant.kill();
            let _ = enfant.wait();
            log("youtube : arrêt demandé pendant le téléchargement");
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    };
    if !statut.success() {
        let mut err = String::new();
        if let Some(mut s) = enfant.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut s, &mut err);
        }
        let err: String = err.trim().chars().take(400).collect();
        return Err((SORTIE_TELECHARGEMENT, format!("yt-dlp a échoué ({statut}) : {err}")));
    }
    match fichier_en_cache(&dossier, &id) {
        Some(p) => Ok(Some(p)),
        None => Err((SORTIE_TELECHARGEMENT, "yt-dlp n'a produit aucun fichier vidéo reconnu".to_string())),
    }
}
