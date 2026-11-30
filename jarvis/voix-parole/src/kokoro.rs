//! Kokoro : voix locale plus naturelle (ONNX). Phonemisation espeak-ng (fr-fr), jetons du vocabulaire du modele,
//! style de la voix lu a la demande dans `voices-v1.0.bin` (archive npz, entrees non compressees).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use ort::session::Session;
use ort::value::Tensor;

use crate::espeak::Espeak;

pub const FREQ_KOKORO: u32 = 24000;
const MAX_PHONEMES: usize = 510;
const LIGNES_STYLE: usize = 510;
const DIM_STYLE: usize = 256;

pub struct Kokoro {
    session: Session,
    vocab: HashMap<char, i64>,
    voix: PathBuf,
    styles: HashMap<String, Vec<f32>>,
}

impl Kokoro {
    pub fn charger(dossier: &Path) -> Result<Self, String> {
        let modele = dossier.join("kokoro-v1.0.onnx");
        let voix = dossier.join("voices-v1.0.bin");
        if !modele.is_file() || !voix.is_file() {
            return Err(format!("modele Kokoro introuvable dans {}", dossier.display()));
        }
        let brut: HashMap<String, i64> = serde_json::from_str(include_str!("kokoro_vocab.json")).map_err(|e| e.to_string())?;
        let vocab = brut.into_iter().filter_map(|(k, v)| k.chars().next().map(|c| (c, v))).collect();
        let session = crate::ort_util::session(&modele)?;
        Ok(Kokoro { session, vocab, voix, styles: HashMap::new() })
    }

    /// Noms des voix de l'archive.
    #[allow(dead_code)]
    pub fn voix(&self) -> Vec<String> {
        lister_voix(&self.voix).unwrap_or_default().into_iter().map(|(n, _, _)| n).collect()
    }

    fn style(&mut self, nom: &str) -> Result<&Vec<f32>, String> {
        if !self.styles.contains_key(nom) {
            let s = lire_style(&self.voix, nom)?;
            self.styles.insert(nom.to_string(), s);
        }
        Ok(&self.styles[nom])
    }

    fn phonemiser(&self, esp: &mut Espeak, texte: &str) -> Result<String, String> {
        if esp.definir_voix("fr-fr").is_err() {
            esp.definir_voix("fr")?;
        }
        let mut sortie = String::new();
        for c in esp.phonemiser(texte, 0x02) {
            let ph = crate::piper::retirer_parentheses(&c.phonemes);
            if !sortie.is_empty() && !sortie.ends_with(' ') {
                sortie.push(' ');
            }
            sortie.push_str(ph.trim());
            if c.espace_avant {
                sortie.push(' ');
            }
            sortie.push_str(&c.terminaison);
        }
        Ok(sortie.split_whitespace().collect::<Vec<_>>().join(" "))
    }

    pub fn synthetiser(&mut self, esp: &mut Espeak, texte: &str, voix: &str, vitesse: f32) -> Result<Vec<f32>, String> {
        let phonemes = self.phonemiser(esp, texte)?;
        log::trace!("kokoro : {phonemes}");
        let mut audio = Vec::new();
        for morceau in couper_phonemes(&phonemes, MAX_PHONEMES) {
            let jetons: Vec<i64> = morceau.chars().filter_map(|c| self.vocab.get(&c).copied()).collect();
            if jetons.is_empty() {
                continue;
            }
            let ligne = jetons.len().min(LIGNES_STYLE) - 1;
            let style: Vec<f32> = self.style(voix)?[ligne * DIM_STYLE..(ligne + 1) * DIM_STYLE].to_vec();
            let mut entree = vec![0i64];
            entree.extend(&jetons);
            entree.push(0);
            let n = entree.len();
            let e = |x: ort::Error| format!("kokoro : {x}");
            let t_jetons = Tensor::from_array(([1usize, n], entree)).map_err(e)?;
            let t_style = Tensor::from_array(([1usize, DIM_STYLE], style)).map_err(e)?;
            let t_vitesse = Tensor::from_array(([1usize], vec![vitesse])).map_err(e)?;
            let sortie = self
                .session
                .run(ort::inputs!["tokens" => t_jetons, "style" => t_style, "speed" => t_vitesse])
                .map_err(e)?;
            let (_, d) = sortie[0].try_extract_tensor::<f32>().map_err(e)?;
            audio.extend_from_slice(d);
        }
        if audio.is_empty() {
            return Err("Kokoro : aucun phoneme connu dans ce texte".into());
        }
        Ok(audio)
    }
}

/// Coupe au plus pres de la fin d'une phrase, d'une proposition, puis d'un mot.
fn couper_phonemes(p: &str, max: usize) -> Vec<String> {
    let mut reste: Vec<char> = p.chars().collect();
    let mut sortie = Vec::new();
    while reste.len() > max {
        let fenetre = &reste[..max];
        let coupe = [".!?…", ",;:", " "]
            .iter()
            .find_map(|marques| fenetre.iter().rposition(|c| marques.contains(*c)))
            .map(|i| i + 1)
            .unwrap_or(max);
        let (a, b) = reste.split_at(coupe);
        sortie.push(a.iter().collect::<String>().trim().to_string());
        reste = b.to_vec();
    }
    let fin: String = reste.iter().collect();
    if !fin.trim().is_empty() {
        sortie.push(fin.trim().to_string());
    }
    sortie.retain(|s| !s.is_empty());
    sortie
}

// ── lecture minimale d'une archive npz (zip, entrees stockees) ──

fn u16le(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}
fn u32le(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

/// (nom, decalage de l'en-tete local, taille) de chaque entree `.npy`.
fn lister_voix(chemin: &Path) -> Result<Vec<(String, usize, usize)>, String> {
    let mut f = File::open(chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
    let taille = f.metadata().map_err(|e| e.to_string())?.len() as usize;
    let lecture = taille.min(1 << 16);
    f.seek(SeekFrom::Start((taille - lecture) as u64)).map_err(|e| e.to_string())?;
    let mut fin = vec![0u8; lecture];
    f.read_exact(&mut fin).map_err(|e| e.to_string())?;
    let eocd = (0..fin.len().saturating_sub(21))
        .rev()
        .find(|&i| fin[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or("archive de voix illisible (fin de zip introuvable)")?;
    let nb = u16le(&fin, eocd + 10);
    let taille_rep = u32le(&fin, eocd + 12);
    let debut_rep = u32le(&fin, eocd + 16);
    f.seek(SeekFrom::Start(debut_rep as u64)).map_err(|e| e.to_string())?;
    let mut rep = vec![0u8; taille_rep];
    f.read_exact(&mut rep).map_err(|e| e.to_string())?;
    let mut i = 0;
    let mut v = Vec::new();
    for _ in 0..nb {
        if i + 46 > rep.len() || rep[i..i + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let methode = u16le(&rep, i + 10);
        let taille_u = u32le(&rep, i + 24);
        let ln = u16le(&rep, i + 28);
        let le = u16le(&rep, i + 30);
        let lc = u16le(&rep, i + 32);
        let decalage = u32le(&rep, i + 42);
        let nom = String::from_utf8_lossy(&rep[i + 46..i + 46 + ln]).into_owned();
        if methode != 0 {
            return Err("archive de voix compressee : non geree".into());
        }
        v.push((nom.trim_end_matches(".npy").to_string(), decalage, taille_u));
        i += 46 + ln + le + lc;
    }
    Ok(v)
}

fn lire_style(chemin: &Path, nom: &str) -> Result<Vec<f32>, String> {
    let (_, decalage, taille) = lister_voix(chemin)?
        .into_iter()
        .find(|(n, _, _)| n == nom)
        .ok_or_else(|| format!("voix Kokoro « {nom} » introuvable"))?;
    let mut f = File::open(chemin).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(decalage as u64)).map_err(|e| e.to_string())?;
    let mut local = [0u8; 30];
    f.read_exact(&mut local).map_err(|e| e.to_string())?;
    let data_debut = decalage + 30 + u16le(&local, 26) + u16le(&local, 28);
    f.seek(SeekFrom::Start(data_debut as u64)).map_err(|e| e.to_string())?;
    let mut brut = vec![0u8; taille];
    f.read_exact(&mut brut).map_err(|e| e.to_string())?;
    // en-tete .npy : \x93NUMPY, version, longueur de l'en-tete
    if brut.len() < 10 || &brut[1..6] != b"NUMPY" {
        return Err("voix Kokoro : en-tete npy invalide".into());
    }
    let (lh, base) = if brut[6] == 1 { (u16le(&brut, 8), 10) } else { (u32le(&brut, 8), 12) };
    let entete = String::from_utf8_lossy(&brut[base..base + lh]).into_owned();
    if !entete.contains("<f4") {
        return Err(format!("voix Kokoro : type inattendu ({entete})"));
    }
    let donnees = &brut[base + lh..];
    let n = donnees.len() / 4;
    if n != LIGNES_STYLE * DIM_STYLE {
        return Err(format!("voix Kokoro : forme inattendue ({entete})"));
    }
    Ok(donnees.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coupe() {
        let v = couper_phonemes("abc def. ghi jkl", 9);
        assert_eq!(v, vec!["abc def.", "ghi jkl"]);
        assert!(couper_phonemes("aaaaaaaaaaaa", 5).iter().all(|s| s.len() <= 5));
    }
}
