//! Pilotage du clavier et de la souris : arrêt d'urgence, bandeau « Jarvis pilote », touches dangereuses.
//! Équivalent Python : core/pilotage.py (même protocole, deux fichiers dans `%APPDATA%\Jarvis`, partagés par tous
//! les programmes : voix, barre, Python) :
//!   * `arret-urgence` : l'heure (ms) du dernier arrêt demandé (raccourci global Ctrl+Alt+Échap de la barre, « stop » dit) ;
//!   * `pilote`        : le battement de cœur (ms) du pilotage en cours ; la barre affiche le bandeau tant qu'il est récent.
//! Un pilotage commence par [`nouvelle_session`] ; chaque action appelle [`autoriser`] qui renvoie faux si un arrêt a été
//! demandé depuis le début de la session : le pilotage s'arrête entre deux actions.
//! Ce fichier n'a que la bibliothèque standard : la barre l'inclut telle quelle (`#[path]`).

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Le bandeau reste affiché tant que le dernier battement a moins de cette durée (ms).
pub const BANDEAU_MS: u64 = 4000;
/// Le raccourci d'arrêt d'urgence (à documenter, voir LISEZMOI.md).
pub const RACCOURCI: &str = "Ctrl+Alt+Échap";

static DEBUT: AtomicU64 = AtomicU64::new(0);
static DERNIER_BATTEMENT: Mutex<u64> = Mutex::new(0);

pub fn dossier() -> PathBuf {
    if let Some(d) = std::env::var_os("JARVIS_PILOTAGE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Jarvis")
}

pub fn maintenant_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn lire_ms(nom: &str) -> u64 {
    std::fs::read_to_string(dossier().join(nom)).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

fn ecrire_ms(nom: &str, ms: u64) {
    let d = dossier();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join(nom), ms.to_string());
}

/// Arrêt d'urgence : tout pilotage en cours s'arrête avant sa prochaine action.
pub fn demander_arret() {
    ecrire_ms("arret-urgence", maintenant_ms());
}

/// Début d'un pilotage (un outil clavier/souris, ou toute une boucle d'actions).
pub fn nouvelle_session() {
    DEBUT.store(maintenant_ms(), Ordering::SeqCst);
    battement();
}

/// Un arrêt a-t-il été demandé depuis le début de la session ?
pub fn arret_demande() -> bool {
    lire_ms("arret-urgence") > DEBUT.load(Ordering::SeqCst)
}

/// Dit à la barre « Jarvis pilote » (au plus une écriture toutes les 500 ms).
pub fn battement() {
    let now = maintenant_ms();
    let mut dernier = DERNIER_BATTEMENT.lock().unwrap_or_else(|e| e.into_inner());
    if now.saturating_sub(*dernier) >= 500 {
        *dernier = now;
        ecrire_ms("pilote", now);
    }
}

/// À appeler avant chaque action : faux = on s'arrête (arrêt d'urgence demandé).
pub fn autoriser() -> bool {
    if arret_demande() {
        return false;
    }
    battement();
    true
}

/// Le pilotage est-il en cours (pour le bandeau de la barre) ?
pub fn en_cours() -> bool {
    maintenant_ms().saturating_sub(lire_ms("pilote")) < BANDEAU_MS
}

/// Entrée, Alt+F4 ou Suppr : Jarvis demande confirmation avant de les envoyer.
pub fn touches_dangereuses<S: AsRef<str>>(touches: &[S]) -> bool {
    let n: Vec<String> = touches.iter().map(|t| t.as_ref().trim().to_lowercase()).collect();
    let a = |noms: &[&str]| n.iter().any(|t| noms.contains(&t.as_str()));
    a(&["entree", "entrée", "enter", "entrer", "return", "suppr", "supprimer", "delete", "del"]) || (a(&["alt"]) && a(&["f4"]))
}

/// Un texte avec un retour à la ligne envoie « Entrée » en plein milieu.
pub fn texte_dangereux(texte: &str) -> bool {
    texte.contains('\n') || texte.contains('\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arret_d_urgence_entre_deux_actions() {
        let d = std::env::temp_dir().join(format!("jarvis-pilotage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // SAFETY: test seul à utiliser cette variable
        unsafe { std::env::set_var("JARVIS_PILOTAGE_DIR", &d) };
        nouvelle_session();
        assert!(autoriser() && en_cours());
        std::thread::sleep(std::time::Duration::from_millis(5));
        demander_arret();
        assert!(!autoriser());
        std::thread::sleep(std::time::Duration::from_millis(5));
        nouvelle_session(); // un nouvel ordre repart normalement
        assert!(autoriser());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn touches_a_confirmer() {
        assert!(touches_dangereuses(&["entree"]) && touches_dangereuses(&["Suppr"]) && touches_dangereuses(&["alt", "f4"]));
        assert!(!touches_dangereuses(&["ctrl", "c"]) && !touches_dangereuses(&["alt", "tab"]) && !touches_dangereuses(&["f4"]));
        assert!(texte_dangereux("bonjour\nsalut") && !texte_dangereux("bonjour"));
    }
}
