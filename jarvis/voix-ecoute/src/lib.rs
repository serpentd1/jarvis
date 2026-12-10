//! voix-ecoute : micro -> mot-cle « Hey Jarvis » -> VAD -> reconnaissance vocale, en peu de memoire.
//!
//! La bibliotheque n'initialise pas ONNX Runtime : l'appelant fait `ort::init_from(dll).commit()` une fois.
mod config;
mod micro;
mod moteur;
mod ort_util;
mod mot_cle;
mod resample;
mod stt;
mod texte;
mod vad;
mod wav;

pub use config::{ConfigEcoute, EvenementEcoute};

use moteur::{verrou, Inner};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

pub struct Ecoute {
    i: Arc<Inner>,
    fil: Option<JoinHandle<()>>,
}

impl Ecoute {
    /// Charge le mot-cle et le VAD (en parallele), ouvre le micro et lance l'ecoute. Le STT se charge en meme temps,
    /// en arriere-plan.
    pub fn demarrer(cfg: ConfigEcoute, rappel: impl Fn(EvenementEcoute) + Send + Sync + 'static) -> Result<Ecoute, String> {
        let i = Arc::new(Inner {
            cfg,
            rappel: Box::new(rappel),
            stop: AtomicBool::new(false),
            micro_on: AtomicBool::new(true),
            parle: AtomicBool::new(false),
            ecouter: AtomicBool::new(false),
            annuler: AtomicBool::new(false),
            stt: Mutex::new(None),
            dernier: Mutex::new(Instant::now()),
            occupe: AtomicUsize::new(0),
            injection: Mutex::new(VecDeque::new()),
            fils: Mutex::new(Vec::new()),
            partiel_en_cours: AtomicBool::new(false),
            serie_partiel: AtomicU64::new(0),
        });
        // Le STT se charge en même temps que le mot-clé et le VAD (en arrière-plan : « Hey Jarvis » est prêt dès
        // que ceux-là le sont ; si le STT échoue, l'erreur remonte par un événement Erreur).
        if !moteur::chargement_sequentiel() {
            i.precharger();
        }
        let fil = moteur::demarrer_fil(i.clone())?;
        Ok(Ecoute { i, fil: Some(fil) })
    }

    /// Capte une phrase tout de suite, sans mot-cle (suite de conversation, bouton « parler »).
    pub fn ecouter_maintenant(&self) {
        self.i.ecouter.store(true, SeqCst);
    }

    /// Abandonne l'enregistrement en cours (aucun evenement n'est envoye).
    pub fn annuler(&self) {
        self.i.ecouter.store(false, SeqCst);
        self.i.annuler.store(true, SeqCst);
    }

    /// Micro coupe = flux vraiment ferme ; remis = rouvert.
    pub fn micro_actif(&self, actif: bool) {
        self.i.micro_on.store(actif, SeqCst);
        if !actif {
            self.i.ecouter.store(false, SeqCst);
        }
    }

    /// Pendant que Jarvis parle : le mot-cle (seuil releve) declenche toujours ; si `ecoute_pendant_parole`, ta voix
    /// par-dessus la sienne aussi (DebutParole, Partiel, FinParole, Transcription).
    pub fn jarvis_parle(&self, oui: bool) {
        self.i.parle.store(oui, SeqCst);
    }

    /// Transcrit un fichier WAV (charge le STT au besoin).
    pub fn transcrire_wav(&self, chemin: &Path) -> Result<String, String> {
        let pcm = wav::lire_wav_16k(chemin)?;
        let f: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
        drop(pcm);
        self.i.transcrire(&f).map(|(t, _)| t)
    }

    /// Noms des micros disponibles.
    pub fn liste_micros() -> Vec<String> {
        micro::liste_micros()
    }

    // ---- ajouts hors API imposee ----

    /// Entree de test : injecte un fichier WAV dans le pipeline comme s'il venait du micro
    /// (suivi de `attente_parole_ms` + 2 s de silence). Le fichier est traite plus vite que le temps reel.
    pub fn injecter_wav(&self, chemin: &Path) -> Result<(), String> {
        let mut pcm = wav::lire_wav_16k(chemin)?;
        let silence = 16000 * (self.i.cfg.attente_parole_ms as usize / 1000 + 2);
        pcm.extend(std::iter::repeat(0i16).take(silence));
        verrou(&self.i.injection).extend(pcm);
        Ok(())
    }

    /// Charge le STT maintenant ; renvoie le temps de chargement en ms (0 s'il l'etait deja).
    pub fn charger_stt(&self) -> Result<u32, String> {
        self.i.charger_stt()
    }

    /// Decharge le STT maintenant.
    pub fn decharger_stt(&self) {
        *verrou(&self.i.stt) = None;
    }

    pub fn stt_charge(&self) -> bool {
        verrou(&self.i.stt).is_some()
    }
}

impl Drop for Ecoute {
    fn drop(&mut self) {
        self.i.stop.store(true, SeqCst);
        if let Some(h) = self.fil.take() {
            let _ = h.join();
        }
        let fils: Vec<_> = verrou(&self.i.fils).drain(..).collect();
        for h in fils {
            let _ = h.join();
        }
        *verrou(&self.i.stt) = None;
    }
}
