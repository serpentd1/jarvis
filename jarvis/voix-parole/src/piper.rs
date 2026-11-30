//! Piper : voix locale (ONNX). Phonemisation espeak-ng, puis inference.

use std::collections::HashMap;
use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;
use unicode_normalization::UnicodeNormalization;

use crate::espeak::Espeak;

pub struct Piper {
    session: Session,
    ids: HashMap<String, Vec<i64>>,
    pub freq: u32,
    voix_espeak: String,
    bruit: f32,
    bruit_w: f32,
    nb_locuteurs: i64,
    locuteurs: HashMap<String, i64>,
    locuteur_defaut: i64,
}

impl Piper {
    pub fn charger(onnx: &Path) -> Result<Self, String> {
        let json = std::path::PathBuf::from(format!("{}.json", onnx.display()));
        let texte = std::fs::read_to_string(&json).map_err(|e| format!("{} : {e}", json.display()))?;
        let c: serde_json::Value = serde_json::from_str(&texte).map_err(|e| format!("{} : {e}", json.display()))?;
        let mut ids = HashMap::new();
        for (k, v) in c["phoneme_id_map"].as_object().ok_or("phoneme_id_map absent")? {
            ids.insert(k.clone(), v.as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default());
        }
        let mut locuteurs = HashMap::new();
        if let Some(m) = c["speaker_id_map"].as_object() {
            for (k, v) in m {
                if let Some(i) = v.as_i64() {
                    locuteurs.insert(k.clone(), i);
                }
            }
        }
        let session = crate::ort_util::session(onnx)?;
        Ok(Piper {
            session,
            ids,
            freq: c["audio"]["sample_rate"].as_u64().unwrap_or(22050) as u32,
            voix_espeak: c["espeak"]["voice"].as_str().unwrap_or("fr").to_string(),
            bruit: c["inference"]["noise_scale"].as_f64().unwrap_or(0.667) as f32,
            bruit_w: c["inference"]["noise_w"].as_f64().unwrap_or(0.8) as f32,
            nb_locuteurs: c["num_speakers"].as_i64().unwrap_or(1),
            locuteurs,
            locuteur_defaut: c["default_speaker_id"].as_i64().unwrap_or(0),
        })
    }

    /// Phonemes par phrase (comme `EspeakPhonemizer.phonemize` de piper).
    fn phonemiser(&self, esp: &mut Espeak, texte: &str) -> Result<Vec<Vec<String>>, String> {
        esp.definir_voix(&self.voix_espeak)?;
        let mut phrases: Vec<Vec<String>> = Vec::new();
        let mut courante: Vec<String> = Vec::new();
        for cl in esp.phonemiser(texte, 0x02) {
            let mut ph = retirer_parentheses(&cl.phonemes);
            ph.push_str(&cl.terminaison);
            if matches!(cl.terminaison.as_str(), "," | ":" | ";") {
                ph.push(' ');
            }
            courante.extend(ph.nfd().map(|c| c.to_string()));
            if cl.fin_phrase {
                phrases.push(std::mem::take(&mut courante));
            }
        }
        if !courante.is_empty() {
            phrases.push(courante);
        }
        Ok(phrases)
    }

    fn vers_ids(&self, ph: &[String]) -> Vec<i64> {
        let mut v = Vec::with_capacity(ph.len() * 2 + 4);
        let pad = self.ids.get("_").cloned().unwrap_or_default();
        v.extend(self.ids.get("^").cloned().unwrap_or_default());
        v.extend(&pad);
        for p in ph {
            match self.ids.get(p) {
                Some(i) => {
                    v.extend(i);
                    v.extend(&pad);
                }
                None => log::debug!("piper : phoneme inconnu {p:?}"),
            }
        }
        v.extend(self.ids.get("$").cloned().unwrap_or_default());
        v
    }

    /// Synthetise `texte` (une phrase ou plus). `longueur` = length_scale (1.0 normal, <1 plus rapide).
    pub fn synthetiser(&mut self, esp: &mut Espeak, texte: &str, longueur: f32, locuteur: Option<&str>) -> Result<Vec<f32>, String> {
        let phrases = self.phonemiser(esp, texte)?;
        log::trace!("piper : {:?}", phrases);
        let sid = match locuteur {
            Some(n) => self.locuteurs.get(n).copied(),
            None => None,
        };
        let mut audio: Vec<f32> = Vec::new();
        for ph in phrases.iter().filter(|p| !p.is_empty()) {
            let ids = self.vers_ids(ph);
            let n = ids.len();
            let e = |x: ort::Error| format!("piper : {x}");
            let entree = Tensor::from_array(([1usize, n], ids)).map_err(e)?;
            let longueurs = Tensor::from_array(([1usize], vec![n as i64])).map_err(e)?;
            let echelles = Tensor::from_array(([3usize], vec![self.bruit, longueur, self.bruit_w])).map_err(e)?;
            let sortie = if self.nb_locuteurs > 1 {
                let s = sid.unwrap_or(self.locuteur_defaut);
                let sidt = Tensor::from_array(([1usize], vec![s])).map_err(e)?;
                self.session
                    .run(ort::inputs!["input" => entree, "input_lengths" => longueurs, "scales" => echelles, "sid" => sidt])
                    .map_err(e)?
            } else {
                self.session
                    .run(ort::inputs!["input" => entree, "input_lengths" => longueurs, "scales" => echelles])
                    .map_err(e)?
            };
            let (_, donnees) = sortie[0].try_extract_tensor::<f32>().map_err(e)?;
            audio.extend_from_slice(donnees);
        }
        Ok(audio)
    }
}

pub fn retirer_parentheses(s: &str) -> String {
    // supprime les marques de langue « (en) » que espeak ajoute autour des mots etrangers
    let mut o = String::with_capacity(s.len());
    let mut prof = 0;
    for c in s.chars() {
        match c {
            '(' => prof += 1,
            ')' if prof > 0 => prof -= 1,
            _ if prof == 0 => o.push(c),
            _ => {}
        }
    }
    o
}
