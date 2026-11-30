//! Jeton des API locales de Jarvis (47801 : voix, 47802 : barre). Un fichier `%APPDATA%\Jarvis\jeton-api` (32 octets
//! aleatoires en hexadecimal) que lisent le serveur ET ses clients ; chacun l'envoie dans l'en-tete `X-Jarvis-Jeton`.
//! `JARVIS_JETON_FICHIER` change le chemin du fichier (tests). La valeur du jeton n'est jamais journalisee.
//! Ce fichier n'a que la bibliotheque standard (+ windows-sys) : la barre l'inclut telle quelle (`#[path]`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Nom de l'en-tete HTTP qui porte le jeton.
pub const ENTETE: &str = "X-Jarvis-Jeton";

/// Le fichier du jeton : `JARVIS_JETON_FICHIER`, sinon `%APPDATA%\Jarvis\jeton-api`.
pub fn chemin() -> PathBuf {
    if let Some(p) = std::env::var_os("JARVIS_JETON_FICHIER").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Jarvis").join("jeton-api")
}

fn lire_fichier(f: &Path) -> Option<String> {
    let t = fs::read_to_string(f).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Le jeton actuel (None : pas de fichier, Jarvis n'a pas encore demarre). Relu a chaque appel : c'est minuscule.
pub fn lire() -> Option<String> {
    lire_fichier(&chemin())
}

/// Lit le jeton, le cree s'il n'existe pas (au demarrage de Jarvis).
pub fn lire_ou_creer() -> io::Result<String> {
    lire_ou_creer_dans(&chemin())
}

/// Creation atomique (fichier temporaire puis lien physique, qui echoue si le fichier existe deja) : si Jarvis, la barre
/// et le Python demarrent en meme temps, un seul jeton gagne et tous lisent le meme.
pub fn lire_ou_creer_dans(f: &Path) -> io::Result<String> {
    if let Some(j) = lire_fichier(f) {
        return Ok(j);
    }
    if let Some(dossier) = f.parent() {
        fs::create_dir_all(dossier)?;
    }
    let jeton = nouveau()?;
    let tmp = f.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, &jeton)?;
    let res = fs::hard_link(&tmp, f);
    let _ = fs::remove_file(&tmp);
    match res {
        Ok(()) => Ok(jeton),
        Err(_) => lire_fichier(f).ok_or_else(|| io::Error::other("jeton illisible")),
    }
}

/// 32 octets aleatoires du systeme, en hexadecimal (64 caracteres).
fn nouveau() -> io::Result<String> {
    let mut octets = [0u8; 32];
    // SAFETY: tampon valide de 32 octets ; 2 = BCRYPT_USE_SYSTEM_PREFERRED_RNG (pas de handle d'algorithme)
    let etat = unsafe { windows_sys::Win32::Security::Cryptography::BCryptGenRandom(std::ptr::null_mut(), octets.as_mut_ptr(), 32, 2) };
    if etat != 0 {
        return Err(io::Error::other("generateur aleatoire indisponible"));
    }
    Ok(octets.iter().map(|o| format!("{o:02x}")).collect())
}

/// Comparaison en temps constant (la duree ne depend pas de l'endroit ou les textes different).
pub fn egal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut d = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        d |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0xff);
    }
    d == 0 && a.len() == b.len()
}

/// Cote serveur : l'en-tete recu est-il le bon jeton ? (Pas de fichier lisible : on refuse tout.)
pub fn verifier(recu: Option<&str>) -> bool {
    match (lire(), recu) {
        (Some(attendu), Some(r)) => egal(&attendu, r.trim()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egal_compare_tout_le_texte() {
        assert!(egal("abc", "abc"));
        assert!(!egal("abc", "abd"));
        assert!(!egal("abc", "abcd"));
        assert!(!egal("abc", ""));
        assert!(egal("", ""));
    }

    #[test]
    fn le_jeton_est_cree_une_fois_puis_relu() {
        let d = std::env::temp_dir().join(format!("jarvis-jeton-test-{}", std::process::id()));
        let f = d.join("jeton-api");
        let _ = fs::remove_dir_all(&d);
        let a = lire_ou_creer_dans(&f).unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(lire_ou_creer_dans(&f).unwrap(), a, "un deuxieme appel relit le meme jeton");
        assert_eq!(lire_fichier(&f).as_deref(), Some(a.as_str()));
        let _ = fs::remove_dir_all(&d);
    }
}
