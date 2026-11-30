//! Etat envoye a la barre (POST 127.0.0.1:47802/jarvis) : l'ile montre si Jarvis ecoute, entend, reflechit ou parle.
//! Un seul fil, dans l'ordre (sinon « parle » pourrait arriver apres « parle_ecoute » et l'ile se tromperait).

use serde_json::{Value, json};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Barre {
    tx: Sender<Value>,
}

impl Barre {
    pub fn demarrer(port: u16) -> Barre {
        let (tx, rx) = channel::<Value>();
        std::thread::spawn(move || {
            let mut absente_jusqua = Instant::now();
            while let Ok(v) = rx.recv() {
                if Instant::now() < absente_jusqua {
                    continue;
                }
                if let Err(e) = crate::http::post_json(port, "/jarvis", &v, 2) {
                    if e.kind() == std::io::ErrorKind::ConnectionRefused || e.kind() == std::io::ErrorKind::TimedOut {
                        absente_jusqua = Instant::now() + Duration::from_secs(10);
                    }
                }
            }
        });
        Barre { tx }
    }

    pub fn etat(&self, etat: &str, texte: &str, question: &str, reponse: &str, duree: f64, toi: &str) {
        let mut d = json!({"etat": etat, "texte": texte});
        if duree > 0.0 {
            d["duree"] = json!((duree * 100.0).round() / 100.0);
        }
        if !toi.is_empty() {
            d["toi"] = json!(toi);
        }
        if !question.is_empty() || !reponse.is_empty() {
            d["question"] = json!(question);
            d["reponse"] = json!(reponse);
        }
        let _ = self.tx.send(d);
    }
}
