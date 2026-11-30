//! Silero VAD v6 : probabilite de voix par trame de 32 ms (512 echantillons a 16 kHz).
use crate::ort_util::{err, session};
use ort::session::Session;
use ort::value::TensorRef;
use std::path::Path;

const TRAME: usize = 512;
const CONTEXTE: usize = 64;

pub struct Vad {
    sess: Session,
    h: Vec<f32>,
    c: Vec<f32>,
    entree: Vec<f32>, // contexte (64) + trame (512)
    reste: Vec<f32>,
    derniere: f32,
}

impl Vad {
    pub fn nouveau(chemin: &Path) -> Result<Vad, String> {
        let sess = session(chemin, 1, false)?;
        let mut v = Vad { sess, h: vec![0.0; 128], c: vec![0.0; 128], entree: vec![0.0; CONTEXTE + TRAME], reste: Vec::with_capacity(TRAME * 4), derniere: 0.0 };
        v.reinitialiser();
        Ok(v)
    }

    pub fn reinitialiser(&mut self) {
        self.h.iter_mut().for_each(|x| *x = 0.0);
        self.c.iter_mut().for_each(|x| *x = 0.0);
        self.entree.iter_mut().for_each(|x| *x = 0.0);
        self.reste.clear();
        self.derniere = 0.0;
    }

    /// Plus haute probabilite des trames du bloc (un bloc trop court garde la derniere valeur).
    pub fn proba(&mut self, bloc: &[i16]) -> Result<f32, String> {
        self.reste.extend(bloc.iter().map(|&s| s as f32 / 32768.0));
        let mut meilleure: Option<f32> = None;
        let mut debut = 0;
        while self.reste.len() - debut >= TRAME {
            // le contexte est la fin de la trame precedente, deja en tete de `entree`
            self.entree.copy_within(TRAME..TRAME + CONTEXTE, 0);
            self.entree[CONTEXTE..].copy_from_slice(&self.reste[debut..debut + TRAME]);
            debut += TRAME;
            let sorties = self
                .sess
                .run(ort::inputs![
                    "input" => TensorRef::from_array_view(([1i64, (CONTEXTE + TRAME) as i64], &self.entree[..])).map_err(err)?,
                    "h" => TensorRef::from_array_view(([1i64, 1, 128], &self.h[..])).map_err(err)?,
                    "c" => TensorRef::from_array_view(([1i64, 1, 128], &self.c[..])).map_err(err)?,
                ])
                .map_err(err)?;
            let (_, p) = sorties["speech_probs"].try_extract_tensor::<f32>().map_err(err)?;
            let p = p.first().copied().unwrap_or(0.0);
            let (_, hn) = sorties["hn"].try_extract_tensor::<f32>().map_err(err)?;
            let (_, cn) = sorties["cn"].try_extract_tensor::<f32>().map_err(err)?;
            self.h.copy_from_slice(hn);
            self.c.copy_from_slice(cn);
            meilleure = Some(meilleure.map_or(p, |m: f32| m.max(p)));
        }
        self.reste.drain(..debut);
        if let Some(m) = meilleure {
            self.derniere = m;
        }
        Ok(self.derniere)
    }
}
