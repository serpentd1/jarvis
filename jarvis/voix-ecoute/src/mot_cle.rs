//! Mot-cle « Hey Jarvis » : openWakeWord (melspectrogram -> embedding -> classifieur), en flux.
use crate::ort_util::{err, session};
use ort::session::Session;
use ort::value::TensorRef;
use std::path::{Path, PathBuf};

const BLOC: usize = 1280; // 80 ms
const RECUL: usize = 160 * 3; // echantillons de contexte ajoutes devant le melspectrogramme
const FENETRE: usize = 76; // trames mel par embedding
const MEL: usize = 32;
const EMB: usize = 96;
const NB_EMB: usize = 16; // embeddings par prediction

pub struct MotCle {
    mel: Session,
    emb: Session,
    clf: Session,
    brut: Vec<f32>,
    mel_buf: Vec<f32>,   // trames x 32
    feat: Vec<f32>,      // NB_EMB x 96
    feat_init: Vec<f32>, // etat initial (bruit), calcule une fois
    reste: Vec<i16>,
    nb_pred: u32,
}

/// Trouve `hey_jarvis*.onnx` dans le dossier.
fn trouver_modele(dossier: &Path) -> Result<PathBuf, String> {
    let lecture = std::fs::read_dir(dossier).map_err(|e| format!("{} : {}", dossier.display(), e))?;
    let mut trouves: Vec<PathBuf> = lecture
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
            n.starts_with("hey_jarvis") && n.ends_with(".onnx")
        })
        .collect();
    trouves.sort();
    trouves.pop().ok_or_else(|| format!("aucun hey_jarvis*.onnx dans {}", dossier.display()))
}

impl MotCle {
    pub fn nouveau(dossier: &Path) -> Result<MotCle, String> {
        let mel = session(&dossier.join("melspectrogram.onnx"), 1, false)?;
        let emb = session(&dossier.join("embedding_model.onnx"), 1, false)?;
        let clf = session(&trouver_modele(dossier)?, 1, false)?;
        let mut m = MotCle {
            mel,
            emb,
            clf,
            brut: Vec::with_capacity(BLOC * 2),
            mel_buf: Vec::new(),
            feat: Vec::new(),
            feat_init: Vec::new(),
            reste: Vec::with_capacity(BLOC),
            nb_pred: 0,
        };
        m.feat_init = m.embeddings_bruit()?;
        m.reinitialiser();
        Ok(m)
    }

    /// Embeddings d'un bruit fixe de 4 s (comme openWakeWord, qui amorce ainsi son tampon).
    fn embeddings_bruit(&mut self) -> Result<Vec<f32>, String> {
        let mut graine: u32 = 12345;
        let bruit: Vec<f32> = (0..16000 * 4)
            .map(|_| {
                graine = graine.wrapping_mul(1664525).wrapping_add(1013904223);
                ((graine >> 16) % 2000) as f32 - 1000.0
            })
            .collect();
        let spec = self.melspectrogramme(&bruit)?;
        let trames = spec.len() / MEL;
        let mut fenetres: Vec<f32> = Vec::new();
        let mut n = 0usize;
        let mut i = 0;
        while i + FENETRE <= trames {
            fenetres.extend_from_slice(&spec[i * MEL..(i + FENETRE) * MEL]);
            n += 1;
            i += 8;
        }
        let sorties = self
            .emb
            .run(ort::inputs!["input_1" => TensorRef::from_array_view(([n as i64, FENETRE as i64, MEL as i64, 1], &fenetres[..])).map_err(err)?])
            .map_err(err)?;
        let (_, v) = sorties[0].try_extract_tensor::<f32>().map_err(err)?;
        let garde = NB_EMB.min(n) * EMB;
        let mut res = v[v.len() - garde..].to_vec();
        // si moins de NB_EMB fenetres (ne devrait pas arriver), on complete par des zeros en tete
        while res.len() < NB_EMB * EMB {
            res.insert(0, 0.0);
        }
        Ok(res)
    }

    fn melspectrogramme(&mut self, echantillons: &[f32]) -> Result<Vec<f32>, String> {
        let sorties = self
            .mel
            .run(ort::inputs!["input" => TensorRef::from_array_view(([1i64, echantillons.len() as i64], echantillons)).map_err(err)?])
            .map_err(err)?;
        let (_, v) = sorties[0].try_extract_tensor::<f32>().map_err(err)?;
        Ok(v.iter().map(|x| x / 10.0 + 2.0).collect())
    }

    /// Remet les tampons a zero (evite un double declenchement).
    pub fn reinitialiser(&mut self) {
        self.brut.clear();
        self.reste.clear();
        self.mel_buf.clear();
        self.mel_buf.resize(FENETRE * MEL, 1.0);
        self.feat.clear();
        self.feat.extend_from_slice(&self.feat_init);
        self.nb_pred = 0;
    }

    /// Fait avancer le detecteur ; renvoie le score maximal sur les 80 ms completes traitees.
    pub fn score(&mut self, bloc: &[i16]) -> Result<f32, String> {
        self.reste.extend_from_slice(bloc);
        let mut meilleur = 0.0f32;
        let mut debut = 0;
        while self.reste.len() - debut >= BLOC {
            let s = self.un_bloc(debut)?;
            debut += BLOC;
            meilleur = meilleur.max(s);
        }
        self.reste.drain(..debut);
        Ok(meilleur)
    }

    fn un_bloc(&mut self, debut: usize) -> Result<f32, String> {
        self.brut.extend(self.reste[debut..debut + BLOC].iter().map(|&s| s as f32));
        if self.brut.len() > BLOC + RECUL {
            let en_trop = self.brut.len() - (BLOC + RECUL);
            self.brut.drain(..en_trop);
        }
        // melspectrogramme des derniers echantillons
        let brut = std::mem::take(&mut self.brut);
        let spec = self.melspectrogramme(&brut);
        self.brut = brut;
        self.mel_buf.extend_from_slice(&spec?);
        let max = 120 * MEL;
        if self.mel_buf.len() > max {
            let en_trop = self.mel_buf.len() - max;
            self.mel_buf.drain(..en_trop);
        }
        // embedding de la derniere fenetre
        let n = self.mel_buf.len();
        let fen = &self.mel_buf[n - FENETRE * MEL..];
        let sorties = self
            .emb
            .run(ort::inputs!["input_1" => TensorRef::from_array_view(([1i64, FENETRE as i64, MEL as i64, 1], fen)).map_err(err)?])
            .map_err(err)?;
        let (_, e) = sorties[0].try_extract_tensor::<f32>().map_err(err)?;
        self.feat.extend_from_slice(e);
        drop(sorties);
        if self.feat.len() > NB_EMB * EMB {
            let en_trop = self.feat.len() - NB_EMB * EMB;
            self.feat.drain(..en_trop);
        }
        // classifieur
        let sorties = self
            .clf
            .run(ort::inputs![TensorRef::from_array_view(([1i64, NB_EMB as i64, EMB as i64], &self.feat[..])).map_err(err)?])
            .map_err(err)?;
        let (_, p) = sorties[0].try_extract_tensor::<f32>().map_err(err)?;
        let p = p.first().copied().unwrap_or(0.0);
        // les 5 premieres predictions apres une remise a zero sont ignorees
        self.nb_pred += 1;
        Ok(if self.nb_pred <= 5 { 0.0 } else { p })
    }
}
