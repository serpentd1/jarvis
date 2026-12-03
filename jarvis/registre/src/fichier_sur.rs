//! Écriture atomique d'un fichier + verrou (threads ET processus) : l'équivalent Rust de `core/atomique.py`
//! (même protocole : fichier `<nom>.verrou` créé en exclusif, périmé après 15 s, on attend au plus 5 s puis on
//! continue quand même). Sert à config.toml, que ce programme (JarvisVoix.exe) et le Python se partagent :
//! tout « lire, changer, écrire » se fait dans [`avec_verrou`], et l'écriture est [`ecrire_atomique`]
//! (fichier temporaire du même dossier, flush + fsync, rename qui remplace).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

static VERROU_THREADS: Mutex<()> = Mutex::new(());
const ATTENTE_MAX: Duration = Duration::from_secs(5);
const PERIME_APRES: Duration = Duration::from_secs(15);

fn frere(p: &Path, prefixe: &str, suffixe: &str) -> PathBuf {
    let mut nom = std::ffi::OsString::from(prefixe);
    nom.push(p.file_name().unwrap_or_default());
    nom.push(suffixe);
    p.with_file_name(nom)
}

/// Exécute `f` en tenant le verrou de `chemin` (pas réentrant : `f` doit appeler `ecrire_atomique(.., false)`).
pub fn avec_verrou<R>(chemin: &Path, f: impl FnOnce() -> R) -> R {
    let _threads = VERROU_THREADS.lock().unwrap_or_else(|e| e.into_inner());
    let fichier = frere(chemin, "", ".verrou");
    let debut = Instant::now();
    let mut pris = false;
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&fichier) {
            Ok(mut v) => {
                let _ = write!(v, "{}", std::process::id());
                pris = true;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let perime = std::fs::metadata(&fichier)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|age| age > PERIME_APRES);
                if perime && std::fs::remove_file(&fichier).is_ok() {
                    continue; // verrou oublié (processus mort)
                }
                if debut.elapsed() > ATTENTE_MAX {
                    break; // on continue sans : un réglage ne bloque jamais Jarvis
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break, // dossier absent, disque protégé…
        }
    }
    let r = f();
    if pris {
        let _ = std::fs::remove_file(&fichier);
    }
    r
}

/// Écrit `octets` de façon atomique. `verrouiller = false` : l'appelant tient déjà [`avec_verrou`].
pub fn ecrire_atomique(chemin: &Path, octets: &[u8], verrouiller: bool) -> std::io::Result<()> {
    if verrouiller {
        return avec_verrou(chemin, || ecrire_atomique(chemin, octets, false));
    }
    let tmp = frere(chemin, ".", &format!(".{}.tmp", std::process::id()));
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(octets)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, chemin)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecriture_atomique_sans_residu() {
        let d = std::env::temp_dir().join(format!("jarvis-fichier-sur-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("config.toml");
        std::fs::write(&f, "ancien").unwrap();
        ecrire_atomique(&f, "nouveau".as_bytes(), true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "nouveau");
        let noms: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert_eq!(noms, vec!["config.toml"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn threads_en_meme_temps_et_verrou_perime() {
        let d = std::env::temp_dir().join(format!("jarvis-fichier-sur2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("compteur.txt");
        std::fs::write(&f, "0").unwrap();
        let fils: Vec<_> = (0..20)
            .map(|_| {
                let f = f.clone();
                std::thread::spawn(move || {
                    avec_verrou(&f, || {
                        let n: u32 = std::fs::read_to_string(&f).unwrap().trim().parse().unwrap();
                        ecrire_atomique(&f, (n + 1).to_string().as_bytes(), false).unwrap();
                    })
                })
            })
            .collect();
        for t in fils {
            t.join().unwrap();
        }
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "20"); // aucune écriture perdue
        // un verrou vieux de plus de 15 s est repris
        let v = d.join("compteur.txt.verrou");
        std::fs::write(&v, "99999").unwrap();
        let vieux = SystemTime::now() - Duration::from_secs(3600);
        std::fs::OpenOptions::new().write(true).open(&v).unwrap().set_modified(vieux).unwrap();
        ecrire_atomique(&f, b"fin", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "fin");
        assert!(!v.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
