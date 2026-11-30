//! Lot « ia » : les modules Python portes en Rust (guide : ../registre/PORTAGE.md).
//! Un fichier par module (`mod mon_module;`), chacun avec une struct qui implemente `Module`, listee dans `modules()`.

mod claude;
mod commun;
mod ecran;
mod lecons;
mod ia;
mod mails;
mod memoire;
mod win;

use jarvis_registre::Module;

/// Les modules de ce lot, dans l'ordre d'installation (JarvisVoix les installe au demarrage).
/// Ordre alphabetique des fichiers Python, comme `modules.charger` : les regles de meme priorite gardent cet ordre.
pub fn modules() -> Vec<Box<dyn Module>> {
    vec![Box::new(claude::Claude), Box::new(ecran::Ecran), Box::new(lecons::Lecons), Box::new(mails::Mails), Box::new(memoire::Memoire)]
}

#[cfg(test)]
mod tests {
    #[test]
    fn les_modules_s_installent() {
        let mut reg = jarvis_registre::Registre::new(crate::commun::ctx_test());
        for m in super::modules() {
            m.installer(&mut reg);
        }
    }
}
