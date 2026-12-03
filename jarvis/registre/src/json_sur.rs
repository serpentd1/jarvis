//! Lecture et écriture SÛRES des fichiers JSON de l'appli : l'équivalent Rust de `core/jsonsur.py` (mêmes règles).
//!
//! * [`lire`] : fichier absent -> `None`. Fichier qui ne se décode pas (abîmé, vide, coupé) -> renommé en
//!   `<nom>.corrompu` (`<nom>.corrompu-<secondes>` s'il en existe déjà un), journalisé, puis on repart de la
//!   sauvegarde `<nom>.bak` si elle se lit (elle est remise à la place du fichier), sinon `None` (= valeur par défaut).
//! * [`ecrire`] : écrit dans un fichier temporaire du même dossier, flush + fsync, garde la version précédente en
//!   `<nom>.bak` (si elle était valide), puis remplace (rename, atomique). Refuse un contenu vide ou `null`.
//!
//! Ce fichier est partagé tel quel avec la barre (`#[path]` dans `barre/src/main.rs`) : il n'utilise que la
//! bibliothèque standard et serde_json, et reçoit son journal en paramètre.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static VERROU: Mutex<()> = Mutex::new(());

fn frere(p: &Path, suffixe: &str) -> PathBuf {
    let mut nom = p.file_name().unwrap_or_default().to_os_string();
    nom.push(suffixe);
    p.with_file_name(nom)
}

fn secondes() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Le texte du fichier sans BOM ; `None` s'il est vide.
fn texte_de(octets: &[u8]) -> Option<String> {
    let t = String::from_utf8(octets.to_vec()).ok()?;
    let t = t.strip_prefix('\u{feff}').unwrap_or(&t).to_string();
    if t.trim().is_empty() { None } else { Some(t) }
}

fn decoder_fichier<T>(chemin: &Path, decoder: &dyn Fn(&str) -> Option<T>) -> Result<T, std::io::Error> {
    let octets = std::fs::read(chemin)?;
    texte_de(&octets).and_then(|t| decoder(&t)).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "ne se décode pas"))
}

fn mettre_de_cote(chemin: &Path, journal: &dyn Fn(&str)) {
    let mut cible = frere(chemin, ".corrompu");
    if cible.exists() {
        cible = frere(chemin, &format!(".corrompu-{}", secondes()));
        let mut n = 1;
        while cible.exists() {
            n += 1;
            cible = frere(chemin, &format!(".corrompu-{}-{n}", secondes()));
        }
    }
    match std::fs::rename(chemin, &cible) {
        Ok(()) => journal(&format!("jsonsur : {} abîmé -> mis de côté en {}", chemin.display(), cible.display())),
        Err(e) => journal(&format!("jsonsur : impossible de mettre {} de côté : {e}", chemin.display())),
    }
}

/// Lit `chemin` avec `decoder` (qui renvoie `None` si le texte n'est pas valide). `None` = prendre la valeur par défaut.
pub fn lire<T>(chemin: &Path, decoder: &dyn Fn(&str) -> Option<T>, journal: &dyn Fn(&str)) -> Option<T> {
    let _g = VERROU.lock().unwrap_or_else(|e| e.into_inner());
    match decoder_fichier(chemin, decoder) {
        Ok(v) => return Some(v),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) if e.kind() != std::io::ErrorKind::InvalidData => {
            journal(&format!("jsonsur : {} illisible ({e}) : valeur par défaut", chemin.display()));
            return None;
        }
        Err(_) => mettre_de_cote(chemin, journal),
    }
    let bak = frere(chemin, ".bak");
    match decoder_fichier(&bak, decoder) {
        Ok(v) => {
            journal(&format!("jsonsur : {} restauré depuis sa sauvegarde .bak", chemin.display()));
            if let Err(e) = std::fs::copy(&bak, chemin) {
                journal(&format!("jsonsur : restauration de {} impossible : {e}", chemin.display()));
            }
            Some(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            journal(&format!("jsonsur : pas de sauvegarde .bak pour {} : valeur par défaut", chemin.display()));
            None
        }
        Err(_) => {
            mettre_de_cote(&bak, journal);
            journal(&format!("jsonsur : la sauvegarde de {} est abîmée aussi : valeur par défaut", chemin.display()));
            None
        }
    }
}

/// Écrit `texte` (du JSON déjà sérialisé) de façon atomique. `false` si refusé (vide, `null`) ou en échec.
pub fn ecrire(chemin: &Path, texte: &str, garder_bak: bool, journal: &dyn Fn(&str)) -> bool {
    let t = texte.trim();
    if t.is_empty() || t == "null" {
        journal(&format!("jsonsur : refus d'écrire un contenu vide dans {} (le fichier est gardé tel quel)", chemin.display()));
        return false;
    }
    let _g = VERROU.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = chemin.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = frere(chemin, &format!(".{}.tmp", std::process::id()));
    let ecrit = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(texte.as_bytes())?;
        f.flush()?;
        f.sync_all()
    })();
    if let Err(e) = ecrit {
        let _ = std::fs::remove_file(&tmp);
        journal(&format!("jsonsur : {} non enregistré : {e}", chemin.display()));
        return false;
    }
    if garder_bak && chemin.is_file() {
        // on ne remplace pas une bonne sauvegarde par un fichier abîmé
        let valide = std::fs::read(chemin).ok().and_then(|o| texte_de(&o)).map(|t| serde_json::from_str::<serde_json::Value>(&t).is_ok()).unwrap_or(false);
        if valide {
            let _ = std::fs::copy(chemin, frere(chemin, ".bak"));
        }
    }
    if let Err(e) = std::fs::rename(&tmp, chemin) {
        let _ = std::fs::remove_file(&tmp);
        journal(&format!("jsonsur : {} non enregistré : {e}", chemin.display()));
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jarvis-json-sur-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn dec(t: &str) -> Option<serde_json::Value> {
        serde_json::from_str(t).ok()
    }
    fn rien(_: &str) {}

    #[test]
    fn ecrire_garde_le_bak_et_refuse_le_vide() {
        let d = dossier("bak");
        let f = d.join("x.json");
        assert!(lire(&f, &dec, &rien).is_none());
        assert!(ecrire(&f, "{\"v\":1}", true, &rien) && ecrire(&f, "{\"v\":2}", true, &rien));
        assert_eq!(lire(&f, &dec, &rien).unwrap()["v"], 2);
        assert_eq!(std::fs::read_to_string(d.join("x.json.bak")).unwrap(), "{\"v\":1}");
        assert!(!ecrire(&f, "", true, &rien) && !ecrire(&f, " null ", true, &rien));
        assert_eq!(lire(&f, &dec, &rien).unwrap()["v"], 2);
        assert!(ecrire(&f, "[]", true, &rien));                      // une liste vide reste une vraie valeur
        let noms: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(!noms.iter().any(|n| n.ends_with(".tmp")), "{noms:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fichier_abime_mis_de_cote_et_restaure() {
        let d = dossier("corrompu");
        let f = d.join("x.json");
        ecrire(&f, "{\"v\":1}", true, &rien);
        ecrire(&f, "{\"v\":2}", true, &rien);
        std::fs::write(&f, "{\"v\": 2, \"coup").unwrap();
        assert_eq!(lire(&f, &dec, &rien).unwrap()["v"], 1);
        assert!(d.join("x.json.corrompu").is_file());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\"v\":1}");
        // sans .bak : valeur par défaut, et un second fichier abîmé est horodaté
        let g = d.join("y.json");
        std::fs::write(&g, "").unwrap();
        assert!(lire(&g, &dec, &rien).is_none());
        std::fs::write(&g, "pas du json").unwrap();
        assert!(lire(&g, &dec, &rien).is_none());
        let n = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("y.json.corrompu")).count();
        assert_eq!(n, 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
