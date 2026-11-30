//! Journal des modules. L'hôte branche sa propre sortie (le fichier jarvis-voix.log) avec [`brancher`] ;
//! sans hôte, les lignes vont sur la sortie d'erreur.

use std::sync::OnceLock;

type Sortie = Box<dyn Fn(&str, &str) + Send + Sync>;
static SORTIE: OnceLock<Sortie> = OnceLock::new();

/// Branche la sortie du journal : `f(niveau, message)` avec niveau « INFO », « WARN » ou « ERROR ». Une seule fois.
pub fn brancher(f: impl Fn(&str, &str) + Send + Sync + 'static) {
    let _ = SORTIE.set(Box::new(f));
}

/// Écrit une ligne (`niveau` : « INFO », « WARN », « ERROR »).
pub fn ecrire(niveau: &str, message: &str) {
    match SORTIE.get() {
        Some(f) => f(niveau, message),
        None => eprintln!("{niveau} {message}"),
    }
}

pub fn info(message: &str) {
    ecrire("INFO", message)
}
pub fn avert(message: &str) {
    ecrire("WARN", message)
}
pub fn erreur(message: &str) {
    ecrire("ERROR", message)
}
