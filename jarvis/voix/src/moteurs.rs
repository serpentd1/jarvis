//! Les deux « sens » de Jarvis vus par l'orchestration : `Oreilles` (micro, mot-cle, transcription) et `Bouche`
//! (synthese et haut-parleur). Les vraies implementations sont dans `adaptateurs.rs` (feature `reels`) ;
//! `factices` permet de compiler et de tester sans modele ni carte son.

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum Evt {
    MotCle(f32),
    DebutParole,
    FinParole,
    Transcription { texte: String, audio_ms: u32, calcul_ms: u32 },
    /// Transcription provisoire de ce que tu dis par-dessus Jarvis (depuis ton premier mot).
    Partiel(String),
    RienEntendu,
    Erreur(String),
}

#[derive(Debug, Clone)]
pub enum EvtParole {
    Debut,
    Fin,
    Interrompu,
    /// Une phrase (un `dire`) vient d'etre jouee en entier.
    PhraseLue,
    Erreur(String),
}

#[derive(Debug, Clone)]
pub struct ParamsOreilles {
    pub dossier_modeles: PathBuf,
    pub micro: Option<String>,
    pub seuil_mot_cle: f32,
    pub seuil_vad: f32,
    pub silence_fin_ms: u32,
    pub duree_max_ms: u32,
    pub attente_parole_ms: u32,
    pub stt_decharger_apres_s: u32,
    pub threads: usize,
    pub seuil_mot_cle_parole: f32,
    pub volume_min: f32,
    pub volume_min_conversation: f32,
    /// N'ouvre jamais le micro (tests : JARVIS_SANS_MICRO=1 ; on injecte des WAV).
    pub sans_micro: bool,
    /// Ecoute ta voix par-dessus celle de Jarvis (micro.couper_en_parlant).
    pub ecoute_pendant_parole: bool,
    pub seuil_voix_pendant: f32,
    pub volume_min_parole: f32,
}

#[derive(Debug, Clone)]
pub struct ParamsBouche {
    pub dossier_modeles: PathBuf,
    pub moteur: String,
    pub voix: String,
    pub vitesse: f32,
    pub volume: f32,
    pub sortie: Option<String>,
    pub repli_hors_ligne: bool,
}

pub trait Oreilles: Send + Sync {
    /// Ecoute tout de suite, sans attendre « Hey Jarvis ».
    fn ecouter_maintenant(&self);
    /// Abandonne l'ecoute en cours.
    fn annuler(&self);
    fn micro_actif(&self, actif: bool);
    /// Dit a l'ecoute que Jarvis parle (elle devient plus exigeante, anti-echo).
    fn jarvis_parle(&self, parle: bool);
    fn transcrire_wav(&self, chemin: &Path) -> Result<String, String>;
    /// Noms des micros du PC.
    fn liste_micros(&self) -> Vec<String>;
    /// Test : injecte un WAV comme s'il venait du micro.
    fn injecter_wav(&self, _chemin: &Path) -> Result<(), String> {
        Err("injection non prise en charge".into())
    }
}

pub trait Bouche: Send + Sync {
    /// Non bloquant : la phrase est mise en file.
    fn dire(&self, texte: &str);
    fn stop(&self);
    /// Vrai tant qu'une phrase est en cours ou en file.
    fn parle(&self) -> bool;
    fn ding(&self);
    /// Volume RELATIF de la lecture en cours (1,0 = normal, 0,3 = baisse a 30 %), applique tout de suite au son deja
    /// en file ; `stop()` le remet a 1,0.
    fn volume_relatif(&self, _facteur: f32) {}
    /// Ouvre la connexion de la voix en ligne a l'avance (des le mot-cle) pour gagner du temps.
    fn prechauffer(&self) {}
    /// Charge la voix locale tout de suite, en arrière-plan (au démarrage), au lieu de la 1re phrase.
    fn precharger(&self) {}
    fn reconfigurer(&self, params: &ParamsBouche) -> Result<(), String>;
    /// (nom, titre) des voix que le moteur sait dire.
    #[allow(dead_code)]
    fn voix_disponibles(&self) -> Vec<(String, String)>;
}

pub type RappelEcoute = Arc<dyn Fn(Evt) + Send + Sync>;
pub type RappelParole = Arc<dyn Fn(EvtParole) + Send + Sync>;

/// Le catalogue des voix (memes noms et titres que core/catalogue.py) : (nom, moteur, voix, titre).
/// Pour Piper, « voix » = « modele » ou « modele:locuteur ».
pub const CATALOGUE: [(&str, &str, &str, &str); 10] = [
    ("denise", "edge", "fr-FR-DeniseNeural", "Denise (femme, en ligne)"),
    ("henri", "edge", "fr-FR-HenriNeural", "Henri (homme, en ligne)"),
    ("vivienne", "edge", "fr-FR-VivienneMultilingualNeural", "Vivienne (femme, en ligne)"),
    ("remy", "edge", "fr-FR-RemyMultilingualNeural", "Rémy (homme, en ligne)"),
    ("siwis_hd", "kokoro", "ff_siwis", "Siwis HD (femme, la plus naturelle)"),
    ("jarvis", "kokoro", "bm_george", "Jarvis (homme, accent anglais, expérimental)"),
    ("tom", "piper", "fr_FR-tom-medium", "Tom (homme)"),
    ("pierre", "piper", "fr_FR-upmc-medium:pierre", "Pierre (homme)"),
    ("jessica", "piper", "fr_FR-upmc-medium:jessica", "Jessica (femme)"),
    ("siwis", "piper", "fr_FR-siwis-medium", "Siwis (femme, rapide)"),
];

pub fn voix_du_catalogue(nom: &str) -> Option<(&'static str, &'static str)> {
    CATALOGUE.iter().find(|v| v.0 == nom).map(|v| (v.1, v.2))
}

/// Implementations factices : pas de micro, pas de haut-parleur. Reglables par l'environnement, pour les tests :
/// - `JARVIS_FACTICE_PAROLE` : ce que l'ecoute « entend » (defaut « bonjour ») ; vide = rien entendu ;
/// - `JARVIS_FACTICE_MOT_CLE_MS` : si present, « Hey Jarvis » est entendu une fois apres ce delai ;
/// - `JARVIS_FACTICE_DIT` : fichier ou la bouche ajoute chaque phrase dite (« DIT: ... »).
pub mod factices {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    pub struct FausseOreille {
        rappel: RappelEcoute,
        actif: AtomicBool,
        generation: AtomicU64,
    }

    impl FausseOreille {
        fn sequence(self: &Arc<Self>) {
            let moi = self.clone();
            let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            std::thread::spawn(move || {
                let vivant = |m: &Arc<FausseOreille>| m.generation.load(Ordering::SeqCst) == g && m.actif.load(Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(40));
                if !vivant(&moi) {
                    return;
                }
                let texte = std::env::var("JARVIS_FACTICE_PAROLE").unwrap_or_else(|_| "bonjour".into());
                if texte.is_empty() {
                    (moi.rappel)(Evt::RienEntendu);
                    return;
                }
                (moi.rappel)(Evt::DebutParole);
                std::thread::sleep(Duration::from_millis(40));
                if !vivant(&moi) {
                    return;
                }
                (moi.rappel)(Evt::FinParole);
                (moi.rappel)(Evt::Transcription { texte, audio_ms: 1000, calcul_ms: 5 });
            });
        }
    }

    /// `Oreilles` est implementee pour `Arc<FausseOreille>` pour pouvoir relancer des fils.
    pub struct Oreille(Arc<FausseOreille>);

    impl Oreilles for Oreille {
        fn ecouter_maintenant(&self) {
            self.0.sequence();
        }
        fn annuler(&self) {
            self.0.generation.fetch_add(1, Ordering::SeqCst);
        }
        fn micro_actif(&self, actif: bool) {
            self.0.actif.store(actif, Ordering::SeqCst);
        }
        fn jarvis_parle(&self, _parle: bool) {}
        fn transcrire_wav(&self, _chemin: &Path) -> Result<String, String> {
            Ok(std::env::var("JARVIS_FACTICE_PAROLE").unwrap_or_default())
        }
        fn liste_micros(&self) -> Vec<String> {
            vec!["Micro factice".into(), "Autre micro factice".into()]
        }
    }

    pub fn ouvrir_oreilles(_p: &ParamsOreilles, rappel: RappelEcoute) -> Result<Arc<dyn Oreilles>, String> {
        let o = Arc::new(FausseOreille { rappel, actif: AtomicBool::new(true), generation: AtomicU64::new(0) });
        if let Some(ms) = std::env::var("JARVIS_FACTICE_MOT_CLE_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
            let moi = o.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                (moi.rappel)(Evt::MotCle(0.9));
                moi.sequence();
            });
        }
        Ok(Arc::new(Oreille(o)))
    }

    struct Etat {
        file: std::collections::VecDeque<String>,
        parle: bool,
        coupe: bool,
    }

    pub struct FausseBouche {
        etat: Arc<(Mutex<Etat>, Condvar)>,
    }

    pub fn ouvrir_bouche(_p: &ParamsBouche, rappel: RappelParole) -> Result<Arc<dyn Bouche>, String> {
        let etat = Arc::new((Mutex::new(Etat { file: Default::default(), parle: false, coupe: false }), Condvar::new()));
        let e = etat.clone();
        std::thread::spawn(move || loop {
            let phrase = {
                let (m, cv) = &*e;
                let mut g = m.lock().unwrap();
                while g.file.is_empty() {
                    g = cv.wait(g).unwrap();
                }
                g.coupe = false;
                g.parle = true;
                g.file.pop_front().unwrap()
            };
            rappel(EvtParole::Debut);
            if let Ok(chemin) = std::env::var("JARVIS_FACTICE_DIT") {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(chemin) {
                    let _ = writeln!(f, "DIT: {phrase}");
                }
            }
            crate::info!("(bouche factice) dit : {phrase}");
            let duree = phrase.chars().count().min(60) as u64 * 5;
            let mut interrompu = false;
            for _ in 0..(duree / 10).max(1) {
                std::thread::sleep(Duration::from_millis(10));
                if e.0.lock().unwrap().coupe {
                    interrompu = true;
                    break;
                }
            }
            {
                let mut g = e.0.lock().unwrap();
                g.parle = !g.file.is_empty();
            }
            if !interrompu {
                rappel(EvtParole::PhraseLue);
            }
            rappel(if interrompu { EvtParole::Interrompu } else { EvtParole::Fin });
        });
        Ok(Arc::new(FausseBouche { etat }))
    }

    impl Bouche for FausseBouche {
        fn dire(&self, texte: &str) {
            let (m, cv) = &*self.etat;
            let mut g = m.lock().unwrap();
            g.file.push_back(texte.to_string());
            g.parle = true;
            cv.notify_one();
        }
        fn stop(&self) {
            let mut g = self.etat.0.lock().unwrap();
            g.file.clear();
            g.coupe = true;
        }
        fn parle(&self) -> bool {
            self.etat.0.lock().unwrap().parle
        }
        fn ding(&self) {
            crate::info!("(bouche factice) ding");
        }
        fn reconfigurer(&self, params: &ParamsBouche) -> Result<(), String> {
            crate::info!("(bouche factice) reconfiguree : {} {}", params.moteur, params.voix);
            Ok(())
        }
        fn voix_disponibles(&self) -> Vec<(String, String)> {
            CATALOGUE.iter().map(|v| (v.0.to_string(), v.3.to_string())).collect()
        }
    }
}

/// Quand le micro ou la voix ne s'ouvrent pas : Jarvis reste utilisable par le chat de l'ile.
pub mod muets {
    use super::*;

    pub struct OreillesMuettes;
    impl Oreilles for OreillesMuettes {
        fn ecouter_maintenant(&self) {}
        fn annuler(&self) {}
        fn micro_actif(&self, _: bool) {}
        fn jarvis_parle(&self, _: bool) {}
        fn transcrire_wav(&self, _: &Path) -> Result<String, String> {
            Err("écoute indisponible".into())
        }
        fn liste_micros(&self) -> Vec<String> {
            Vec::new()
        }
    }

    pub struct BoucheMuette;
    impl Bouche for BoucheMuette {
        fn dire(&self, _: &str) {}
        fn stop(&self) {}
        fn parle(&self) -> bool {
            false
        }
        fn ding(&self) {}
        fn reconfigurer(&self, _: &ParamsBouche) -> Result<(), String> {
            Err("voix indisponible".into())
        }
        fn voix_disponibles(&self) -> Vec<(String, String)> {
            Vec::new()
        }
    }
}
