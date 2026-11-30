//! `core/catalogue.py` : les voix de Jarvis, sans aucune bibliotheque audio.

use serde_json::{Value, json};
use std::path::Path;

pub struct Voix {
    pub nom: &'static str,
    pub moteur: &'static str,
    /// edge et kokoro : le nom de la voix chez le moteur ; piper : vide
    pub voix: &'static str,
    /// piper : le modele
    pub modele: &'static str,
    pub locuteur: &'static str,
    pub titre: &'static str,
}

const fn v(nom: &'static str, moteur: &'static str, voix: &'static str, modele: &'static str, locuteur: &'static str, titre: &'static str) -> Voix {
    Voix { nom, moteur, voix, modele, locuteur, titre }
}

/// `CATALOGUE`, dans l'ordre du Python.
pub const CATALOGUE: [Voix; 10] = [
    v("denise", "edge", "fr-FR-DeniseNeural", "", "", "Denise (femme, en ligne)"),
    v("henri", "edge", "fr-FR-HenriNeural", "", "", "Henri (homme, en ligne)"),
    v("vivienne", "edge", "fr-FR-VivienneMultilingualNeural", "", "", "Vivienne (femme, en ligne)"),
    v("remy", "edge", "fr-FR-RemyMultilingualNeural", "", "", "Rémy (homme, en ligne)"),
    v("siwis_hd", "kokoro", "ff_siwis", "", "", "Siwis HD (femme, la plus naturelle)"),
    v("jarvis", "kokoro", "bm_george", "", "", "Jarvis (homme, accent anglais, expérimental)"),
    v("tom", "piper", "", "fr_FR-tom-medium", "", "Tom (homme)"),
    v("pierre", "piper", "", "fr_FR-upmc-medium", "pierre", "Pierre (homme)"),
    v("jessica", "piper", "", "fr_FR-upmc-medium", "jessica", "Jessica (femme)"),
    v("siwis", "piper", "", "fr_FR-siwis-medium", "", "Siwis (femme, rapide)"),
];

pub const KOKORO_URL: &str = "https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/";
pub const KOKORO_FICHIERS: [&str; 2] = ["kokoro-v1.0.onnx", "voices-v1.0.bin"];

pub fn trouver(nom: &str) -> Option<&'static Voix> {
    CATALOGUE.iter().find(|v| v.nom == nom)
}

/// Les noms, dans l'ordre.
pub fn noms() -> Vec<&'static str> {
    CATALOGUE.iter().map(|v| v.nom).collect()
}

/// `nom_depuis_config` : le nom de la voix choisie (accepte l'ancien reglage « modele = fr_FR-… »). `cfg` : la section [voix].
pub fn nom_depuis_config(cfg: &Value) -> String {
    let texte = |c: &str| match cfg.get(c) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    };
    let nom = texte("voix").trim().to_lowercase();
    if trouver(&nom).is_some() {
        return nom;
    }
    if let Some(v) = CATALOGUE.iter().find(|v| v.moteur == "edge" && v.voix.to_lowercase() == nom) {
        return v.nom.to_string();
    }
    let ancien = texte("modele");
    CATALOGUE.iter().find(|v| !v.modele.is_empty() && v.modele == ancien && v.locuteur.is_empty()).map_or("siwis_hd", |v| v.nom).to_string()
}

/// `est_telechargee` : les modeles de la voix sont-ils sur le PC ? `jarvis` : le dossier de Jarvis (modeles\ dedans).
pub fn est_telechargee(jarvis: &Path, nom: &str) -> bool {
    let Some(v) = trouver(nom) else { return false };
    let modeles = jarvis.join("modeles");
    match v.moteur {
        "edge" => true,
        "kokoro" => KOKORO_FICHIERS.iter().all(|f| modeles.join("kokoro").join(f).is_file()),
        _ => modeles.join("piper").join(format!("{}.onnx", v.modele)).is_file(),
    }
}

/// La liste `[{"nom", "titre"}]` de l'API parametres.
pub fn liste_json() -> Vec<Value> {
    CATALOGUE.iter().map(|v| json!({"nom": v.nom, "titre": v.titre})).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comme_le_python() {
        assert_eq!(noms()[0], "denise");
        assert_eq!(noms().len(), 10);
        assert_eq!(nom_depuis_config(&json!({"voix": "Henri"})), "henri");
        assert_eq!(nom_depuis_config(&json!({"voix": "fr-FR-RemyMultilingualNeural"})), "remy");
        assert_eq!(nom_depuis_config(&json!({"voix": "", "modele": "fr_FR-tom-medium"})), "tom");
        assert_eq!(nom_depuis_config(&json!({"voix": "", "modele": "fr_FR-upmc-medium"})), "siwis_hd");
        assert!(est_telechargee(Path::new("C:/n/existe/pas"), "denise"));
        assert!(!est_telechargee(Path::new("C:/n/existe/pas"), "tom"));
    }
}
