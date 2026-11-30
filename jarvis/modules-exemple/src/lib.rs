//! Module de référence : montre comment porter un module Python (`modules/*.py`) vers le registre Rust.
//!
//! Il porte l'outil `dire_heure` de `modules/systeme.py` (outil + règle « quelle heure est-il »). Comme le Python
//! de secours expose le même outil, c'est aussi la preuve que, en cas de doublon, l'outil Rust gagne.
//!
//! Pour un nouveau lot : un crate qui dépend de `jarvis-registre`, une structure par module qui implémente
//! [`Module`], et `modules()` qui les liste ; JarvisVoix appelle `installer` de chacun au démarrage.

use jarvis_registre::temps::maintenant;
use jarvis_registre::{Module, Registre, Resultat, appel};
use serde_json::json;

/// « Il est 14 heures 05. » : même phrase que le Python.
pub fn phrase_heure(heure: u16, minute: u16) -> String {
    let s = if heure > 1 { "s" } else { "" };
    let m = if minute > 0 { format!(" {minute:02}") } else { String::new() };
    format!("Il est {heure} heure{s}{m}.")
}

pub struct Heure;

impl Module for Heure {
    fn installer(&self, reg: &mut Registre) {
        reg.outil("dire_heure", "Donne l'heure qu'il est.", vec![], &[], |_| {
            let m = maintenant();
            Resultat::dire(phrase_heure(m.heure, m.minute))
        });
        reg.regle(
            r"^(?:quelle heure (?:est il|il est)|il est quelle heure|l'heure|donne moi l'heure|t'as l'heure)$",
            5,
            |_, _| Some(vec![appel("dire_heure", json!({}))]),
        );
    }
}

/// Tous les modules de ce crate, dans l'ordre d'installation.
pub fn modules() -> Vec<Box<dyn Module>> {
    vec![Box::new(Heure)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{Avant, Ctx};

    #[test]
    fn phrases() {
        assert_eq!(phrase_heure(1, 0), "Il est 1 heure.");
        assert_eq!(phrase_heure(14, 5), "Il est 14 heures 05.");
        assert_eq!(phrase_heure(0, 30), "Il est 0 heure 30.");
    }

    #[test]
    fn outil_et_regle() {
        let mut reg = Registre::new(Ctx::pour_tests());
        for m in modules() {
            m.installer(&mut reg);
        }
        assert!(reg.executer("dire_heure", json!({})).dire.starts_with("Il est "));
        assert!(matches!(reg.avant("Quelle heure est-il ?"), Avant::Appels { .. }));
        assert_eq!(reg.schemas()[0]["function"]["name"], "dire_heure");
    }
}
