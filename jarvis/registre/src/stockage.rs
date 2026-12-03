//! Petites bases de données JSON (tâches, rappels, habitudes…) dans `%APPDATA%\Jarvis\donnees\<nom>.json` :
//! l'équivalent de `core/stockage.py`, même fichier et même format (UTF-8, indentation d'un espace).

use serde_json::Value;
use serde_json::ser::{PrettyFormatter, Serializer};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Stockage {
    chemin: PathBuf,
    donnees: Mutex<Value>,
}

impl Stockage {
    /// Ouvre `<dossier>/<nom>.json` (crée rien tant qu'on n'enregistre pas). `defaut` si le fichier manque ou est illisible.
    pub fn ouvrir(dossier: &Path, nom: &str, defaut: Value) -> Stockage {
        let chemin = dossier.join(format!("{nom}.json"));
        // fichier abîmé : mis de côté en .corrompu, puis la sauvegarde .bak, puis `defaut` (crate::json_sur)
        let donnees = crate::json_sur::lire(&chemin, &|t| serde_json::from_str(t).ok(), &|m| crate::journal::erreur(m)).unwrap_or(defaut);
        Stockage { chemin, donnees: Mutex::new(donnees) }
    }

    /// Lit ou modifie les données ; elles sont enregistrées après la closure (sauf panique).
    /// Attention : le verrou n'est pas réentrant (pas d'appel à `avec` sur le même stockage depuis la closure).
    pub fn avec<R>(&self, f: impl FnOnce(&mut Value) -> R) -> R {
        let mut d = self.donnees.lock().unwrap_or_else(|e| e.into_inner());
        let r = f(&mut d);
        self.ecrire(&d);
        r
    }

    /// Copie des données actuelles (sans enregistrer).
    pub fn lire(&self) -> Value {
        self.donnees.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn ecrire(&self, d: &Value) {
        if let Some(parent) = self.chemin.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut tampon = Vec::new();
        let mut s = Serializer::with_formatter(&mut tampon, PrettyFormatter::with_indent(b" "));
        if d.serialize(&mut s).is_err() {
            return;
        }
        // atomique, garde le .bak, refuse un contenu vide
        let texte = String::from_utf8_lossy(&tampon).to_string();
        if !crate::json_sur::ecrire(&self.chemin, &texte, true, &|m| crate::journal::erreur(m)) {
            crate::journal::erreur(&format!("stockage {} non enregistré", self.chemin.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enregistre_et_relit() {
        let d = std::env::temp_dir().join(format!("jarvis-registre-stockage-{}", std::process::id()));
        let s = Stockage::ouvrir(&d, "rappels", serde_json::json!([]));
        s.avec(|v| v.as_array_mut().unwrap().push(serde_json::json!({"texte": "été"})));
        let s2 = Stockage::ouvrir(&d, "rappels", serde_json::json!([]));
        assert_eq!(s2.lire()[0]["texte"], "été");
        assert!(std::fs::read_to_string(d.join("rappels.json")).unwrap().contains("\"texte\": \"été\""));
        let _ = std::fs::remove_dir_all(&d);
    }
}
