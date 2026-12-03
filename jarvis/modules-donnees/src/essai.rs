//! Aides pour les tests : un contexte sur des dossiers temporaires (jamais les vraies donnees de l'utilisateur).

use jarvis_registre::{Ctx, HoteMuet, Pont};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

/// Un contexte dont le « dossier de Jarvis » et le « dossier de donnees » sont des dossiers temporaires neufs.
pub fn ctx_tmp(nom: &str) -> (Ctx, PathBuf, Arc<HoteMuet>) {
    ctx_tmp_cfg(nom, json!({}))
}

/// Pareil avec une config precise.
pub fn ctx_tmp_cfg(nom: &str, config: Value) -> (Ctx, PathBuf, Arc<HoteMuet>) {
    let d = std::env::temp_dir().join(format!("jarvis-donnees-{nom}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let hote = Arc::new(HoteMuet::default());
    // port de la barre sur lequel personne n'ecoute : les appels echouent tout de suite
    let mut config = config;
    if config.get("givre").is_none() {
        config["givre"] = json!({"url": "http://127.0.0.1:47849"});
    }
    if config.get("serveur").is_none() {
        config["serveur"] = json!({"port": 47848});
    }
    let ctx = Ctx::nouveau(config, d.clone(), d.join("appdata"), hote.clone(), Arc::new(Pont::new()));
    (ctx, d, hote)
}

use crate::mise_a_jour::{ErreurReseau, Info, Reseau};
use std::path::Path;
use std::sync::Mutex;

/// Un faux GitHub : une reponse prete, et la trace de ce qu'on lui demande. Ne telecharge ni n'installe rien.
    pub struct Faux {
        pub reponse: Mutex<Result<Option<Info>, String>>,
        pub trace: Mutex<Vec<String>>,
        /// SHA256 que « calcule » le faux pour le fichier « téléchargé » (par défaut : celui de la Release simulée).
        pub hash_telecharge: Mutex<String>,
    }

    /// L'empreinte publiée par la Release simulée.
    pub const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    impl Faux {
        pub fn avec(info: Option<(&str, &str)>) -> Faux {
            Faux { reponse: Mutex::new(Ok(info.map(|(v, u)| Info { version: v.into(), url: u.into(), sha256: HASH.into() }))), trace: Mutex::default(), hash_telecharge: Mutex::new(HASH.into()) }
        }
    }

    impl Reseau for Faux {
        fn derniere_version(&self, depot: &str) -> Result<Option<Info>, ErreurReseau> {
            self.trace.lock().unwrap().push(format!("api {depot}"));
            self.reponse.lock().unwrap().clone().map_err(ErreurReseau::Injoignable)
        }
        fn telecharger(&self, url: &str, cible: &Path) -> Result<(), ErreurReseau> {
            self.trace.lock().unwrap().push(format!("telecharger {url} -> {}", cible.file_name().unwrap().to_string_lossy()));
            Ok(())
        }
        fn sha256(&self, _fichier: &Path) -> Result<String, ErreurReseau> {
            Ok(self.hash_telecharge.lock().unwrap().clone())
        }
        fn lancer_installeur(&self, installeur: &Path, _racine: &Path) -> Result<(), ErreurReseau> {
            self.trace.lock().unwrap().push(format!("lancer {}", installeur.file_name().unwrap().to_string_lossy()));
            Ok(())
        }
    }

