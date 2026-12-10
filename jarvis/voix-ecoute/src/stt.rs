//! Parakeet TDT 0.6B v3 (format onnx-asr) : pretraitement nemo128, encodeur, decodeur TDT glouton.
use crate::ort_util::{err, session};
use ort::session::Session;
use ort::value::{Tensor, TensorRef};
use std::path::Path;

const DUREES: usize = 5; // nombre de durees TDT (sorties apres le vocabulaire)
const MAX_JETONS_PAR_PAS: usize = 10;
const ETAT: usize = 2 * 640;

pub struct Stt {
    pre: Session,
    enc: Session,
    dec: Session,
    vocab: Vec<String>,
    blanc: i32,
    taille_vocab: usize,
}

impl Stt {
    pub fn charger(dossier: &Path, threads: usize) -> Result<Stt, String> {
        let vocab = lire_vocab(&dossier.join("vocab.txt"))?;
        let blanc = vocab.iter().position(|t| t == "<blk>").ok_or("vocab.txt : <blk> absent")? as i32;
        let pre = session(&dossier.join("nemo128.onnx"), 1, false)?;
        let enc = session(&dossier.join("encoder-model.int8.onnx"), threads, false)?;
        let dec = session(&dossier.join("decoder_joint-model.int8.onnx"), 1, false)?;
        let taille_vocab = vocab.len();
        Ok(Stt { pre, enc, dec, vocab, blanc, taille_vocab })
    }

    /// `audio` : mono 16 kHz, valeurs dans [-1, 1].
    pub fn transcrire(&mut self, audio: &[f32]) -> Result<String, String> {
        if audio.len() < 1600 {
            return Ok(String::new());
        }
        let n = audio.len() as i64;
        let Stt { pre, enc, dec, vocab, blanc, taille_vocab } = self;
        let (features, lens) = {
            let s = pre

                .run(ort::inputs![
                    "waveforms" => TensorRef::from_array_view(([1i64, n], audio)).map_err(err)?,
                    "waveforms_lens" => Tensor::from_array(([1i64], vec![n])).map_err(err)?,
                ])
                .map_err(err)?;
            let (forme, f) = s["features"].try_extract_tensor::<f32>().map_err(err)?;
            let t = forme[2];
            let (_, l) = s["features_lens"].try_extract_tensor::<i64>().map_err(err)?;
            (((t, f.to_vec())), l[0])
        };
        let (t_feat, feat) = features;
        let sorties = enc

            .run(ort::inputs![
                "audio_signal" => TensorRef::from_array_view(([1i64, 128, t_feat], &feat[..])).map_err(err)?,
                "length" => Tensor::from_array(([1i64], vec![lens])).map_err(err)?,
            ])
            .map_err(err)?;
        drop(feat);
        let (forme, enc_out) = sorties["outputs"].try_extract_tensor::<f32>().map_err(err)?;
        let (_, enc_len) = sorties["encoded_lengths"].try_extract_tensor::<i64>().map_err(err)?;
        let dim = forme[1] as usize; // 1024
        let t_max = forme[2] as usize;
        let t_len = (enc_len[0] as usize).min(t_max);
        let jetons = decoder(dec, *blanc, *taille_vocab, enc_out, dim, t_max, t_len)?;
        let brut: String = jetons.iter().map(|&j| vocab[j].as_str()).collect();
        Ok(nettoyer_espaces(&brut))
    }

}

/// Decodage TDT glouton (porte d'onnx-asr). `enc_out` : [dim][t_max] (canaux d'abord).
fn decoder(dec: &mut Session, blanc: i32, taille_vocab: usize, enc_out: &[f32], dim: usize, t_max: usize, t_len: usize) -> Result<Vec<usize>, String> {
        let mut etat1 = vec![0.0f32; ETAT];
        let mut etat2 = vec![0.0f32; ETAT];
        let mut jetons: Vec<usize> = Vec::new();
        let mut colonne = vec![0.0f32; dim];
        let (mut t, mut emis) = (0usize, 0usize);
        while t < t_len {
            for c in 0..dim {
                colonne[c] = enc_out[c * t_max + t];
            }
            let cible = jetons.last().map(|&j| j as i32).unwrap_or(blanc);
            let s = dec

                .run(ort::inputs![
                    "encoder_outputs" => TensorRef::from_array_view(([1i64, dim as i64, 1], &colonne[..])).map_err(err)?,
                    "targets" => Tensor::from_array(([1i64, 1], vec![cible])).map_err(err)?,
                    "target_length" => Tensor::from_array(([1i64], vec![1i32])).map_err(err)?,
                    "input_states_1" => TensorRef::from_array_view(([2i64, 1, 640], &etat1[..])).map_err(err)?,
                    "input_states_2" => TensorRef::from_array_view(([2i64, 1, 640], &etat2[..])).map_err(err)?,
                ])
                .map_err(err)?;
            let (_, sortie) = s["outputs"].try_extract_tensor::<f32>().map_err(err)?;
            if sortie.len() < taille_vocab + DUREES {
                return Err(format!("sortie du decodeur inattendue ({} valeurs)", sortie.len()));
            }
            let jeton = argmax(&sortie[..taille_vocab]);
            let pas = argmax(&sortie[taille_vocab..]);
            if jeton as i32 != blanc {
                let (_, e1) = s["output_states_1"].try_extract_tensor::<f32>().map_err(err)?;
                let (_, e2) = s["output_states_2"].try_extract_tensor::<f32>().map_err(err)?;
                etat1.copy_from_slice(e1);
                etat2.copy_from_slice(e2);
                jetons.push(jeton);
                emis += 1;
            }
            if pas > 0 {
                t += pas;
                emis = 0;
            } else if jeton as i32 == blanc || emis == MAX_JETONS_PAR_PAS {
                t += 1;
                emis = 0;
            }
        }
        Ok(jetons)
}

fn argmax(v: &[f32]) -> usize {
    let mut meilleur = 0;
    for (i, &x) in v.iter().enumerate() {
        if x > v[meilleur] {
            meilleur = i;
        }
    }
    meilleur
}

fn lire_vocab(chemin: &Path) -> Result<Vec<String>, String> {
    let contenu = std::fs::read_to_string(chemin).map_err(|e| format!("{} : {}", chemin.display(), e))?;
    let mut v: Vec<String> = Vec::with_capacity(8200);
    for ligne in contenu.lines() {
        if ligne.is_empty() {
            continue;
        }
        let (jeton, id) = ligne.rsplit_once(' ').ok_or("vocab.txt : ligne invalide")?;
        let id: usize = id.trim().parse().map_err(|_| "vocab.txt : identifiant invalide")?;
        if v.len() <= id {
            v.resize(id + 1, String::new());
        }
        v[id] = jeton.replace('\u{2581}', " ");
    }
    Ok(v)
}

fn est_mot(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Equivalent de la regex d'onnx-asr `\A\s|\s\B|(\s)\b` : on retire l'espace initial, et tout espace
/// qui n'est pas suivi d'un caractere de mot (ponctuation, fin de texte).
fn nettoyer_espaces(s: &str) -> String {
    let car: Vec<char> = s.chars().collect();
    let mut sortie = String::with_capacity(s.len());
    for (i, &c) in car.iter().enumerate() {
        if c.is_whitespace() {
            if i == 0 {
                continue;
            }
            if car.get(i + 1).map_or(false, |&n| est_mot(n)) {
                sortie.push(' ');
            }
        } else {
            sortie.push(c);
        }
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::nettoyer_espaces;

    #[test]
    fn espaces_comme_onnx_asr() {
        assert_eq!(nettoyer_espaces(" Hey Jarvis , quelle heure ? "), "Hey Jarvis, quelle heure?");
        assert_eq!(nettoyer_espaces("a  b"), "a b");
    }

    /// Mesure (a lancer a la main, en release) : `cargo test --release --lib mesure_stt -- --ignored --nocapture`.
    /// Temps de `Stt::transcrire` sur 1 s et 2 s d'audio synthetique, 2 fils comme JarvisVoix.
    #[test]
    #[ignore]
    fn mesure_stt() {
        let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        ort::init_from(racine.join("runtime").join("onnxruntime.dll").to_string_lossy().to_string()).commit().unwrap();
        let mut stt = super::Stt::charger(&racine.join("modeles").join("parakeet"), 2).expect("modele parakeet");
        for secondes in [1usize, 2, 4] {
            let audio: Vec<f32> = (0..16000 * secondes)
                .map(|i| {
                    let t = i as f32 / 16000.0;
                    0.3 * (2.0 * std::f32::consts::PI * (180.0 + 40.0 * (t * 3.0).sin()) * t).sin() * (0.5 + 0.5 * (t * 7.0).sin())
                })
                .collect();
            let _ = stt.transcrire(&audio); // 1er passage : echauffement
            let mut mesures: Vec<u128> = (0..5)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let _ = stt.transcrire(&audio).unwrap();
                    t.elapsed().as_millis()
                })
                .collect();
            mesures.sort();
            println!("MESURE_STT {secondes} s d'audio : mediane {} ms (min {} ms, max {} ms)", mesures[2], mesures[0], mesures[4]);
        }
    }
}
