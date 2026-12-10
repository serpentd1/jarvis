//! Adaptateurs vers les vraies bibliotheques : `voix-ecoute` (feature `ecoute-reelle`) et `voix-parole`
//! (feature `parole-reelle`).
//!
//! Comportement de voix-ecoute : apres « Hey Jarvis » elle enregistre toute seule la phrase, puis emet
//! DebutParole / FinParole / Transcription (ou RienEntendu). Pendant que Jarvis parle (`jarvis_parle(true)`) :
//! - le mot-cle (seuil releve) declenche toujours ;
//! - si `ecoute_pendant_parole` (micro.couper_en_parlant), ta voix par-dessus la sienne (VAD strict, volume au-dessus
//!   de l'echo) emet DebutParole, des `Partiel` (transcription provisoire toutes les ~300 ms), FinParole, puis la
//!   Transcription complete de l'enonce ENTIER. C'est l'orchestration (`orchestre.rs`) qui decide de baisser la
//!   voix, de la couper ou de continuer (casque ou enceintes : les mots entendus sont compares a ce que Jarvis dit).

use std::path::Path;

/// Charge ONNX Runtime une seule fois (les bibliotheques l'utilisent sans l'initialiser).
pub fn init_ort(racine: &Path) -> Result<(), String> {
    let dll = racine.join("runtime").join("onnxruntime.dll");
    ort::init_from(dll.to_string_lossy().to_string()).commit().map_err(|e| format!("ONNX Runtime ({}) : {e}", dll.display()))?;
    Ok(())
}

#[cfg(feature = "ecoute-reelle")]
mod ecoute {
    use crate::moteurs::*;
    use std::path::Path;
    use std::sync::Arc;

    struct OreillesReelles(voix_ecoute::Ecoute);

    impl Oreilles for OreillesReelles {
        fn ecouter_maintenant(&self) {
            self.0.ecouter_maintenant();
        }
        fn annuler(&self) {
            self.0.annuler();
        }
        fn micro_actif(&self, actif: bool) {
            self.0.micro_actif(actif);
        }
        fn jarvis_parle(&self, parle: bool) {
            self.0.jarvis_parle(parle);
        }
        fn transcrire_wav(&self, chemin: &Path) -> Result<String, String> {
            self.0.transcrire_wav(chemin)
        }
        fn liste_micros(&self) -> Vec<String> {
            voix_ecoute::Ecoute::liste_micros()
        }
        fn injecter_wav(&self, chemin: &Path) -> Result<(), String> {
            self.0.injecter_wav(chemin)
        }
    }

    pub fn ouvrir_oreilles(p: &ParamsOreilles, rappel: RappelEcoute) -> Result<Arc<dyn Oreilles>, String> {
        use voix_ecoute::{ConfigEcoute, EvenementEcoute as E};
        let cfg = ConfigEcoute {
            dossier_modeles: p.dossier_modeles.clone(),
            micro: p.micro.clone(),
            seuil_mot_cle: p.seuil_mot_cle,
            seuil_vad: p.seuil_vad,
            silence_fin_ms: p.silence_fin_ms,
            duree_max_ms: p.duree_max_ms,
            attente_parole_ms: p.attente_parole_ms,
            stt_decharger_apres_s: p.stt_decharger_apres_s,
            threads: p.threads,
            seuil_mot_cle_parole: p.seuil_mot_cle_parole,
            volume_min: p.volume_min,
            volume_min_conversation: p.volume_min_conversation,
            sans_micro: p.sans_micro,
            ecoute_pendant_parole: p.ecoute_pendant_parole,
            seuil_voix_pendant: p.seuil_voix_pendant,
            volume_min_parole: p.volume_min_parole,
        };
        let e = voix_ecoute::Ecoute::demarrer(cfg, move |ev| {
            rappel(match ev {
                E::MotCle { score } => Evt::MotCle(score),
                E::DebutParole => Evt::DebutParole,
                E::FinParole => Evt::FinParole,
                E::Transcription { texte, audio_ms, calcul_ms } => Evt::Transcription { texte, audio_ms, calcul_ms },
                E::Partiel { texte } => Evt::Partiel(texte),
                E::RienEntendu => Evt::RienEntendu,
                E::Erreur(m) => Evt::Erreur(m),
            })
        })?;
        Ok(Arc::new(OreillesReelles(e)))
    }
}
#[cfg(feature = "ecoute-reelle")]
pub use ecoute::ouvrir_oreilles;

#[cfg(feature = "parole-reelle")]
mod parole {
    use crate::moteurs::*;
    use std::sync::Arc;

    struct BoucheReelle(voix_parole::Parole);

    /// `vitesse` = 1 / lenteur (deja calcule dans ParamsBouche) ; `voix` = cle du catalogue ou identifiant.
    fn config_parole(p: &ParamsBouche, cle_catalogue: Option<&str>) -> voix_parole::ConfigParole {
        voix_parole::ConfigParole {
            dossier_modeles: p.dossier_modeles.clone(),
            moteur: p.moteur.clone(),
            voix: cle_catalogue.map(str::to_string).unwrap_or_else(|| p.voix.clone()),
            vitesse: p.vitesse,
            volume: p.volume,
            sortie: p.sortie.clone(),
            repli_hors_ligne: p.repli_hors_ligne,
        }
    }

    /// Une cle du catalogue (« denise »…) impose son moteur dans la bibliotheque.
    fn cle(p: &ParamsBouche) -> Option<&'static str> {
        CATALOGUE.iter().find(|v| v.1 == p.moteur && v.2 == p.voix).map(|v| v.0)
    }

    impl Bouche for BoucheReelle {
        fn dire(&self, texte: &str) {
            self.0.dire(texte);
        }
        fn stop(&self) {
            self.0.stop();
        }
        fn parle(&self) -> bool {
            self.0.parle()
        }
        fn ding(&self) {
            self.0.son(voix_parole::Son::Ding);
        }
        fn volume_relatif(&self, facteur: f32) {
            self.0.attenuer(facteur);
        }
        fn prechauffer(&self) {
            self.0.prechauffer();
        }
        fn precharger(&self) {
            self.0.precharger();
        }
        fn reconfigurer(&self, params: &ParamsBouche) -> Result<(), String> {
            self.0.reconfigurer(config_parole(params, cle(params)));
            Ok(())
        }
        fn voix_disponibles(&self) -> Vec<(String, String)> {
            self.0.voix_disponibles()
        }
    }

    pub fn ouvrir_bouche(p: &ParamsBouche, rappel: RappelParole) -> Result<Arc<dyn Bouche>, String> {
        use voix_parole::EvenementParole as E;
        let b = voix_parole::Parole::demarrer(config_parole(p, cle(p)), move |ev| {
            rappel(match ev {
                E::Debut => EvtParole::Debut,
                E::Fin => EvtParole::Fin,
                E::Interrompu => EvtParole::Interrompu,
                E::PhraseLue => EvtParole::PhraseLue,
                E::Erreur(m) => EvtParole::Erreur(m),
            })
        })?;
        Ok(Arc::new(BoucheReelle(b)))
    }
}
#[cfg(feature = "parole-reelle")]
pub use parole::ouvrir_bouche;
