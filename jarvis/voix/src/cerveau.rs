//! Le cerveau vu de la voix : la barre (POST 127.0.0.1:47802/cerveau, flux NDJSON phrase par phrase). Si elle
//! ne repond pas, le cerveau de secours du Python (POST 127.0.0.1:47801/demander avec « direct »).
//! Les outils, raccourcis et intercepteurs des modules sont appeles par la barre elle-meme, sur le Python.

use crate::config::Config;
use crate::http;
use serde_json::{Value, json};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct Reponse {
    pub texte: String,
    /// Jarvis a pose une question : il reecoute tout de suite.
    pub suivi: bool,
    /// Ce qu'il reste a dire apres les phrases deja donnees en direct (None = tout).
    pub reste: Option<String>,
    /// Le `{"fin":true}` du flux a vraiment ete recu (faux : reponse coupee ou flux casse en route).
    pub fin_recue: bool,
}

/// Ce que la barre sait d'une reponse coupee par l'utilisateur (champs ajoutes a POST /cerveau, seulement apres une coupure).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContexteCoupure {
    /// La demande dont la reponse a ete coupee.
    pub question_coupee: String,
    /// Le texte a redire si l'utilisateur accepte la reprise : la phrase en cours au moment de la coupure, depuis son
    /// debut, puis toutes les phrases suivantes deja recues.
    pub reprise_depuis: String,
    /// Le `{"fin":true}` de la reponse coupee a ete recu avant l'annulation.
    pub pas_dit_complet: bool,
}

/// Le JSON de POST /cerveau. `coupe` / `pas_dit` : ce qui a ete dit et pas dit (vide = pas de coupure) ; `contexte`
/// n'ajoute `question_coupee`, `reprise_depuis` et `pas_dit_complet` qu'apres une coupure.
pub fn corps_cerveau(texte: &str, source: &str, coupe: &str, pas_dit: &str, contexte: Option<&ContexteCoupure>, reglages: Value) -> Value {
    let mut corps = json!({"texte": texte, "source": source, "coupe": coupe,
        "pas_dit": if coupe.is_empty() { "" } else { pas_dit }, "reglages": reglages});
    if let Some(c) = contexte {
        corps["question_coupee"] = json!(c.question_coupee);
        corps["reprise_depuis"] = json!(c.reprise_depuis);
        corps["pas_dit_complet"] = json!(c.pas_dit_complet);
    }
    corps
}

/// Permet de couper une reponse en cours (la barre arrete alors l'IA).
#[derive(Clone, Default)]
pub struct Annulable {
    annule: Arc<AtomicBool>,
    flux: Arc<Mutex<Option<TcpStream>>>,
}

impl Annulable {
    pub fn couper(&self) {
        self.annule.store(true, Ordering::SeqCst);
        if let Some(s) = self.flux.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
    pub fn coupe(&self) -> bool {
        self.annule.load(Ordering::SeqCst)
    }
}

pub struct Cerveau {
    cfg: Config,
    absente_jusqua: Mutex<Instant>,
    secours: Arc<crate::secours::Secours>,
}

impl Cerveau {
    pub fn new(cfg: Config, secours: Arc<crate::secours::Secours>) -> Cerveau {
        Cerveau { cfg, absente_jusqua: Mutex::new(Instant::now()), secours }
    }

    fn absente(&self, duree: u64) {
        *self.absente_jusqua.lock().unwrap() = Instant::now() + Duration::from_secs(duree);
    }

    /// `sur_phrase` recoit chaque phrase des qu'elle est prete.
    pub fn repondre(
        &self,
        texte: &str,
        source: &str,
        coupe: &str,
        pas_dit: &str,
        contexte: Option<&ContexteCoupure>,
        annulable: &Annulable,
        sur_phrase: &mut dyn FnMut(String),
    ) -> Reponse {
        if let Some(r) = self.par_la_barre(texte, source, coupe, pas_dit, contexte, annulable, sur_phrase) {
            return r;
        }
        if annulable.coupe() {
            return Reponse { reste: Some(String::new()), ..Default::default() };
        }
        // secours : le cerveau Python (qui parle a Ollama), sans repasser par nous
        match self.secours.appel("POST", "/cerveau/demander", Some(&json!({"texte": texte, "source": source})), Duration::from_secs(130), true) {
            Some((200, j)) => {
                Reponse {
                    texte: j["reponse"].as_str().unwrap_or("").to_string(),
                    suivi: j["attend_confirmation"].as_bool().unwrap_or(false),
                    reste: None,
                    fin_recue: true,
                }
            }
            _ => Reponse { texte: "Oups, j'ai eu un bug. Tu peux répéter ?".into(), ..Default::default() },
        }
    }

    fn par_la_barre(
        &self,
        texte: &str,
        source: &str,
        coupe: &str,
        pas_dit: &str,
        contexte: Option<&ContexteCoupure>,
        annulable: &Annulable,
        sur_phrase: &mut dyn FnMut(String),
    ) -> Option<Reponse> {
        if Instant::now() < *self.absente_jusqua.lock().unwrap() {
            return None;
        }
        let mut reglages = self.cfg.section_json("cerveau");
        reglages["nom"] = json!(self.cfg.txt("general", "nom"));
        reglages["consigne"] = json!(self.cfg.prompt_systeme());
        reglages["modele_api"] = json!(self.cfg.txt("conversation", "modele"));
        let corps = corps_cerveau(texte, source, coupe, pas_dit, contexte, reglages);
        let mut dites: Vec<String> = Vec::new();
        let fin_coupee = |dites: &[String]| Reponse { texte: dites.join(" "), suivi: false, reste: Some(String::new()), fin_recue: false };
        let mut flux = match http::ouvrir(
            "POST",
            self.cfg.port_barre(),
            "/cerveau",
            Some(&corps.to_string()),
            Duration::from_millis(500),
            Duration::from_secs(400),
        ) {
            Ok(f) => f,
            Err(_) => {
                self.absente(10);
                return None;
            }
        };
        if flux.code != 200 {
            crate::avert!("le cerveau Rust a répondu {} : je prends le secours Python", flux.code);
            self.absente(60);
            return None;
        }
        *annulable.flux.lock().unwrap() = flux.poignee().ok();
        let resultat = loop {
            if annulable.coupe() {
                break fin_coupee(&dites);
            }
            match flux.ligne() {
                Ok(Some(l)) if l.trim().is_empty() => continue,
                Ok(Some(l)) => {
                    let Ok(d) = serde_json::from_str::<Value>(&l) else { continue };
                    if let Some(p) = d["phrase"].as_str().filter(|p| !p.is_empty()) {
                        dites.push(p.to_string());
                        sur_phrase(p.to_string());
                    }
                    if d["fin"].as_bool().unwrap_or(false) {
                        break Reponse {
                            texte: d["reponse"].as_str().unwrap_or("").to_string(),
                            suivi: d["suivi"].as_bool().unwrap_or(false),
                            reste: Some(d["reste"].as_str().unwrap_or("").to_string()),
                            fin_recue: true,
                        };
                    }
                }
                Ok(None) | Err(_) => {
                    if annulable.coupe() || !dites.is_empty() {
                        break fin_coupee(&dites); // coupe en route : on garde ce qui est dit
                    }
                    self.absente(10);
                    *annulable.flux.lock().unwrap() = None;
                    return None;
                }
            }
        };
        *annulable.flux.lock().unwrap() = None;
        Some(resultat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corps_sans_coupure_ni_champs_de_reprise() {
        let c = corps_cerveau("quelle heure", "voix", "", "ignore", None, json!({}));
        assert_eq!(c["pas_dit"], "");
        assert!(c.get("question_coupee").is_none() && c.get("reprise_depuis").is_none() && c.get("pas_dit_complet").is_none());
    }

    #[test]
    fn corps_apres_coupure_garde_coupe_et_pas_dit_et_ajoute_le_contexte() {
        let ctx = ContexteCoupure { question_coupee: "raconte une blague".into(), reprise_depuis: "Alors voilà. La suite.".into(), pas_dit_complet: true };
        let c = corps_cerveau("attends non", "voix", "Alors", "voilà La suite", Some(&ctx), json!({"nom": "Jarvis"}));
        assert_eq!((c["coupe"].as_str(), c["pas_dit"].as_str()), (Some("Alors"), Some("voilà La suite")));
        assert_eq!(c["question_coupee"], "raconte une blague");
        assert_eq!(c["reprise_depuis"], "Alors voilà. La suite.");
        assert_eq!(c["pas_dit_complet"], true);
        assert_eq!(c["reglages"]["nom"], "Jarvis");
    }
}
