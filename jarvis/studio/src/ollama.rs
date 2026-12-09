//! Installation d'un modèle avec Ollama : `POST /api/pull` en streaming, avec progression.
//! Le téléchargement ne démarre QUE depuis `installer`, appelé après le clic de confirmation de l'utilisateur.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Default, Clone, Debug)]
pub struct Progression {
    pub tag: String,
    pub statut: String,
    /// digest de la couche -> (téléchargé, total) en octets.
    pub couches: HashMap<String, (u64, u64)>,
    pub fini: bool,
    pub erreur: Option<String>,
}

impl Progression {
    pub fn octets(&self) -> (u64, u64) {
        self.couches.values().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1))
    }
    pub fn fraction(&self) -> f32 {
        let (d, t) = self.octets();
        if self.fini { 1.0 } else if t == 0 { 0.0 } else { (d as f32 / t as f32).clamp(0.0, 1.0) }
    }
}

/// Une ligne JSON du flux : `{"status":"pulling manifest"}`, `{"status":"pulling abc","digest":"abc","total":N,"completed":M}`, `{"status":"success"}`.
pub fn appliquer_ligne(p: &mut Progression, ligne: &str) {
    let Ok(v) = serde_json::from_str::<Value>(ligne) else { return };
    if let Some(e) = v.get("error").and_then(|x| x.as_str()) {
        p.erreur = Some(e.to_string());
        return;
    }
    if let Some(s) = v.get("status").and_then(|x| x.as_str()) {
        p.statut = s.to_string();
        if s == "success" {
            p.fini = true;
        }
    }
    if let (Some(d), Some(t)) = (v.get("digest").and_then(|x| x.as_str()), v.get("total").and_then(|x| x.as_u64())) {
        let c = v.get("completed").and_then(|x| x.as_u64()).unwrap_or(0);
        p.couches.insert(d.to_string(), (c, t));
    }
}

/// Lance le téléchargement dans un fil. À n'appeler qu'après la confirmation explicite de l'utilisateur.
pub fn installer(tag: &str, prog: Arc<Mutex<Progression>>, annuler: Arc<AtomicBool>, ctx: eframe::egui::Context) {
    if let Ok(mut p) = prog.lock() {
        *p = Progression { tag: tag.to_string(), statut: "Démarrage…".into(), ..Default::default() };
    }
    let tag = tag.to_string();
    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(3)).timeout_read(Duration::from_secs(600)).build();
        let r = agent.post("http://127.0.0.1:11434/api/pull").send_json(json!({"model": tag, "stream": true}));
        let fin = |e: Option<String>| {
            if let Ok(mut p) = prog.lock() {
                if e.is_some() {
                    p.erreur = e;
                }
            }
            ctx.request_repaint();
        };
        match r {
            Err(ureq::Error::Status(c, _)) => return fin(Some(format!("Ollama a répondu HTTP {c} (tag inconnu ?)"))),
            Err(e) => return fin(Some(format!("Ollama ne répond pas : {e}"))),
            Ok(resp) => {
                for l in BufReader::new(resp.into_reader()).lines() {
                    if annuler.load(Ordering::Relaxed) {
                        return fin(Some("Installation annulée.".into()));
                    }
                    let Ok(l) = l else { break };
                    if let Ok(mut p) = prog.lock() {
                        appliquer_ligne(&mut p, &l);
                    }
                    ctx.request_repaint();
                }
            }
        }
        let incomplet = prog.lock().map(|p| !p.fini && p.erreur.is_none()).unwrap_or(false);
        fin(if incomplet { Some("La connexion s'est interrompue avant la fin.".into()) } else { None });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progression_du_flux() {
        let mut p = Progression::default();
        appliquer_ligne(&mut p, r#"{"status":"pulling manifest"}"#);
        assert_eq!(p.fraction(), 0.0);
        appliquer_ligne(&mut p, r#"{"status":"pulling aaa","digest":"aaa","total":1000,"completed":250}"#);
        appliquer_ligne(&mut p, r#"{"status":"pulling bbb","digest":"bbb","total":1000,"completed":750}"#);
        assert!((p.fraction() - 0.5).abs() < 1e-6);
        appliquer_ligne(&mut p, "pas du json");
        appliquer_ligne(&mut p, r#"{"status":"success"}"#);
        assert!(p.fini && p.fraction() == 1.0);
        let mut e = Progression::default();
        appliquer_ligne(&mut e, r#"{"error":"pull model manifest: file does not exist"}"#);
        assert!(e.erreur.is_some());
    }
}
