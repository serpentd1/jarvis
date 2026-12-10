//! Lecture de config.toml (+ config.defaut.toml, + valeurs codees en dur), memes sections que le Python.

use crate::moteurs::{ParamsBouche, ParamsOreilles};
use std::path::{Path, PathBuf};
use toml::Value;

const DEFAUTS: &str = r#"
[general]
nom = "Jarvis"
phrase_demarrage = "Jarvis est prêt."
lancer_givre = true
givre_exe = ""
givre_arguments = ""
[micro]
appareil = ""
seuil_activation = 0.5
silence_fin = 0.6
duree_max = 20
attente_debut = 6
conversation = 5
conversation_continue = true
fin_conversation = 60
volume_conversation = 350
ding = true
interrompre = true
couper_en_parlant = true
mots_pour_couper = 2
baisser_le_son = true
[transcription]
mots = "Jarvis, Pronote"
[voix]
voix = "denise"
lenteur = 1.0
volume = 1.0
sortie = ""
[conversation]
modele = "nvidia/nemotron-3.5-super-vl-120b-a12b"
mode_casque = false
couper_apres = 0.3
seuil_voix_pendant = 0.85
journal_latence = true
[cerveau]
ollama_url = "http://127.0.0.1:11434"
modele = "qwen3.5:4b"
modele_rapide = ""
historique = 3
contexte = 8192
garder_en_memoire = "30m"
temperature = 0.4
[givre]
url = "http://127.0.0.1:47802"
[serveur]
port = 47801
port_modules = 47803
secours_python = true
secours_au_demarrage = true
secours_inactif_s = 0
[annonces]
actif = true
lire_reponses_ile = false
[stt]
moteur = "parakeet"
decharger_apres_s = 300
[audio]
seuil_vad = 0.5
threads = 0
"#;

#[derive(Clone)]
pub struct Config {
    /// Dossier « jarvis » (celui de config.toml, main.py, modeles\, runtime\).
    pub racine: PathBuf,
    pub fichier: PathBuf,
    val: Value,
}

fn fusionner(dest: &mut Value, src: Value) {
    if let (Value::Table(d), Value::Table(s)) = (&mut *dest, &src) {
        for (k, v) in s {
            match d.get_mut(k) {
                Some(existant) if existant.is_table() && v.is_table() => fusionner(existant, v.clone()),
                _ => {
                    d.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

fn lire(chemin: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(chemin).ok()?;
    match t.parse::<Value>() {
        Ok(v) => Some(v),
        Err(e) => {
            crate::avert!("{} illisible : {e}", chemin.display());
            None
        }
    }
}

impl Config {
    pub fn charger(racine: &Path, fichier: Option<PathBuf>) -> Config {
        let mut val: Value = DEFAUTS.parse().expect("defauts valides");
        if let Some(d) = lire(&racine.join("config.defaut.toml")) {
            fusionner(&mut val, d);
        }
        let fichier = fichier.unwrap_or_else(|| racine.join("config.toml"));
        if let Some(c) = lire(&fichier) {
            fusionner(&mut val, c);
        }
        Config { racine: racine.to_path_buf(), fichier, val }
    }

    fn get(&self, section: &str, cle: &str) -> Option<&Value> {
        self.val.get(section)?.get(cle)
    }

    pub fn txt(&self, section: &str, cle: &str) -> String {
        match self.get(section, cle) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        }
    }

    pub fn num(&self, section: &str, cle: &str) -> f64 {
        match self.get(section, cle) {
            Some(Value::Float(f)) => *f,
            Some(Value::Integer(i)) => *i as f64,
            Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
            Some(Value::Boolean(b)) => f64::from(u8::from(*b)),
            _ => 0.0,
        }
    }

    pub fn oui(&self, section: &str, cle: &str) -> bool {
        match self.get(section, cle) {
            Some(Value::Boolean(b)) => *b,
            Some(v) => self.num(section, cle) != 0.0 && !matches!(v, Value::String(s) if s.is_empty()),
            None => false,
        }
    }

    /// Toute une section en JSON (envoyee a la barre dans « reglages »).
    pub fn section_json(&self, section: &str) -> serde_json::Value {
        match self.val.get(section) {
            Some(v) => serde_json::to_value(v).unwrap_or_default(),
            None => serde_json::json!({}),
        }
    }

    pub fn port_barre(&self) -> u16 {
        port_de(&self.txt("givre", "url")).unwrap_or(47802)
    }
    /// Le port de l'API locale (47801) : JarvisVoix l'écoute.
    pub fn port(&self) -> u16 {
        self.num("serveur", "port") as u16
    }
    /// Le port interne du Python de secours (47803).
    pub fn port_secours(&self) -> u16 {
        self.num("serveur", "port_modules") as u16
    }
    /// Toute la config en JSON (donnée aux modules Rust dans `Ctx`).
    pub fn json(&self) -> serde_json::Value {
        serde_json::to_value(&self.val).unwrap_or_default()
    }
    pub fn dossier_modeles(&self) -> PathBuf {
        self.racine.join("modeles")
    }

    /// Le prompt systeme (prompt-systeme.txt, lignes « # » ignorees ; copie du defaut si absent).
    pub fn prompt_systeme(&self) -> String {
        let p = self.racine.join("prompt-systeme.txt");
        let d = self.racine.join("prompt-systeme.defaut.txt");
        if !p.is_file() && d.is_file() {
            let _ = std::fs::copy(&d, &p);
        }
        let Ok(t) = std::fs::read_to_string(&p) else { return String::new() };
        t.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n").trim().to_string()
    }
}

impl Config {
    /// Le nom de la voix choisie (accepte aussi l'identifiant du moteur, ex. « fr-FR-DeniseNeural »).
    pub fn nom_voix(&self) -> String {
        let v = self.txt("voix", "voix").trim().to_lowercase();
        if crate::moteurs::voix_du_catalogue(&v).is_some() {
            return v;
        }
        crate::moteurs::CATALOGUE.iter().find(|c| c.2.to_lowercase() == v).map(|c| c.0.to_string()).unwrap_or_else(|| "denise".into())
    }

    /// Nombre de mots reels entendus par-dessus Jarvis qui lui coupent la parole (micro.mots_pour_couper, 1 a 6).
    pub fn mots_pour_couper(&self) -> usize {
        (self.num("micro", "mots_pour_couper").round() as i64).clamp(1, 6) as usize
    }

    pub fn params_oreilles(&self, micro: Option<&str>) -> ParamsOreilles {
        let s = |c: &str| self.num("micro", c);
        let micro = micro.map(str::to_string).unwrap_or_else(|| self.txt("micro", "appareil"));
        // l'attente avant la parole est geree ici (selon le mode d'ecoute) : la bibliotheque prend la plus longue
        let attente = s("attente_debut").max(s("conversation")).max(if self.oui("micro", "conversation_continue") { s("fin_conversation") } else { 0.0 });
        ParamsOreilles {
            dossier_modeles: self.dossier_modeles(),
            micro: Some(micro).filter(|m| !m.trim().is_empty()),
            seuil_mot_cle: s("seuil_activation") as f32,
            seuil_vad: self.num("audio", "seuil_vad") as f32,
            silence_fin_ms: (s("silence_fin") * 1000.0) as u32,
            duree_max_ms: (s("duree_max") * 1000.0) as u32,
            attente_parole_ms: (attente * 1000.0) as u32,
            stt_decharger_apres_s: self.num("stt", "decharger_apres_s") as u32,
            seuil_mot_cle_parole: (s("seuil_activation") as f32).max(0.7),
            volume_min: 150.0,
            volume_min_conversation: s("volume_conversation") as f32,
            sans_micro: std::env::var("JARVIS_SANS_MICRO").is_ok_and(|v| v == "1"),
            ecoute_pendant_parole: self.oui("micro", "couper_en_parlant"),
            seuil_voix_pendant: match self.num("conversation", "seuil_voix_pendant") as f32 { v if v > 0.0 => v, _ => 0.85 },
            volume_min_parole: s("volume_conversation") as f32,
            threads: match self.num("audio", "threads") as usize { 0 => 2, n => n },
        }
    }

    /// Reglages de la bouche pour une voix du catalogue. `vitesse` = 1 / lenteur (1,25 = plus rapide).
    pub fn params_bouche(&self, nom_voix: &str) -> ParamsBouche {
        let (moteur, voix) = crate::moteurs::voix_du_catalogue(nom_voix).unwrap_or(("edge", "fr-FR-DeniseNeural"));
        let lenteur = self.num("voix", "lenteur");
        let sortie = self.txt("voix", "sortie");
        ParamsBouche {
            dossier_modeles: self.dossier_modeles(),
            moteur: moteur.to_string(),
            voix: voix.to_string(),
            vitesse: if lenteur > 0.0 { (1.0 / lenteur) as f32 } else { 1.0 },
            volume: self.num("voix", "volume") as f32,
            sortie: Some(sortie).filter(|m| !m.trim().is_empty()),
            repli_hors_ligne: true,
        }
    }
}

fn port_de(url: &str) -> Option<u16> {
    url.rsplit(':').next()?.trim_matches('/').parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defauts_et_fusion() {
        let dossier = std::env::temp_dir().join("jarvis-voix-test-config");
        let _ = std::fs::create_dir_all(&dossier);
        std::fs::write(dossier.join("config.toml"), "[micro]\nduree_max = 30\n[voix]\nvoix = \"henri\"\n").unwrap();
        let c = Config::charger(&dossier, None);
        assert_eq!(c.num("micro", "duree_max"), 30.0);
        assert_eq!(c.num("micro", "silence_fin"), 0.6);
        assert_eq!(c.txt("voix", "voix"), "henri");
        assert!(c.oui("micro", "ding"));
        assert_eq!(c.port_barre(), 47802);
        assert_eq!(c.port(), 47801);
        assert_eq!(c.port_secours(), 47803);
        assert_eq!(c.mots_pour_couper(), 2);
        assert!(c.oui("micro", "baisser_le_son"));
    }

    #[test]
    fn mots_pour_couper_borne() {
        let dossier = std::env::temp_dir().join("jarvis-voix-test-mots");
        let _ = std::fs::create_dir_all(&dossier);
        for (v, attendu) in [("0", 1), ("1", 1), ("3", 3), ("9", 6), ("-4", 1)] {
            std::fs::write(dossier.join("config.toml"), format!("[micro]
mots_pour_couper = {v}
")).unwrap();
            assert_eq!(Config::charger(&dossier, None).mots_pour_couper(), attendu, "{v}");
        }
    }
}
