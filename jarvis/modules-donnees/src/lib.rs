//! Lot « donnees » : les modules Python portes en Rust (guide : ../registre/PORTAGE.md).
//! Un fichier par module (`mod mon_module;`), chacun avec une struct qui implemente `Module`, listee dans `modules()`.

use jarvis_registre::Module;

/// Les modules de ce lot, dans l'ordre d'installation (JarvisVoix les installe au demarrage).
pub fn modules() -> Vec<Box<dyn Module>> {
    Vec::new()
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
