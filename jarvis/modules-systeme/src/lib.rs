//! Lot « systeme » : les modules Python « systeme Windows » portes en Rust (guide : ../registre/PORTAGE.md).
//! Un fichier par module (`mod mon_module;`), chacun avec une struct qui implemente `Module`, listee dans `modules()`.
//!
//! medias, musique, deezer, appareils, fenetres, presse_papiers, applis, pc, systeme, clavier, pc_rust (le pont vers
//! les outils de la barre) et `core/controle.py` (clavier et souris, dans `controle`).

pub mod barre;
pub mod clavier;
pub mod controle;
pub mod minuteur;
pub mod systeme;
pub mod machine;
pub mod pc;
pub mod pc_rust;
pub mod util;

use jarvis_registre::Module;

/// Les modules de ce lot, dans l'ordre d'installation (JarvisVoix les installe au demarrage).
pub fn modules() -> Vec<Box<dyn Module>> {
    vec![
        Box::new(clavier::Clavier::reel()),
        Box::new(systeme::Systeme::reel()),
        Box::new(minuteur::Minuteurs::reel()),
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn les_modules_s_installent() {
        let mut reg = jarvis_registre::Registre::new(jarvis_registre::Ctx::pour_tests());
        for m in super::modules() {
            m.installer(&mut reg);
        }
    }
}
