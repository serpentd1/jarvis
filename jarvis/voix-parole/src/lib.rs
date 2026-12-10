//! `voix-parole` : synthese vocale (Edge, Piper, Kokoro) et lecture sur les haut-parleurs.
//! Remplace `core/tts.py` et `core/sortie.py`. Priorite : memoire minimale.
//!
//! * Rien n'est charge tant qu'on ne parle pas ; Piper, Kokoro et espeak sont decharges apres 300 s d'inactivite.
//! * Le flux de sortie audio n'est ouvert que pendant la lecture.
//! * La bibliotheque n'initialise PAS `ort` : l'appelant fait `ort::init_from(dll).commit()` une fois.

mod drm;
mod edge;
mod espeak;
mod kokoro;
mod lecteur;
mod ort_util;
mod piper;
mod reech;
mod texte;
mod wav;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use lecteur::liste_sorties as liste_sorties_audio;
use lecteur::{Evt, Lecteur, Msg};

/// Delai d'inactivite avant de decharger les modeles locaux (secondes).
pub const DECHARGE_APRES_S: u64 = 300;

#[derive(Clone, Debug)]
pub struct ConfigParole {
    /// Dossier des modeles (`jarvis\modeles`) : `piper\`, `kokoro\`. Le dossier `runtime\` est son voisin
    /// (`jarvis\runtime`), sauf si la variable d'environnement `JARVIS_RUNTIME` le designe.
    pub dossier_modeles: PathBuf,
    /// "edge" | "piper" | "kokoro"
    pub moteur: String,
    /// Nom de la voix : cle du catalogue Jarvis (« denise », « siwis »…) ou nom du moteur
    /// (« fr-FR-DeniseNeural », « fr_FR-siwis-medium », « fr_FR-upmc-medium:pierre », « ff_siwis »).
    /// Une cle du catalogue impose son moteur.
    pub voix: String,
    /// Vitesse : 1,0 normal, 1,25 plus rapide (= 1 / `lenteur` de config.toml).
    pub vitesse: f32,
    /// Gain applique au son (1,0 = inchange).
    pub volume: f32,
    /// Sortie audio (morceau du nom du haut-parleur) ; `None` = sortie Windows.
    pub sortie: Option<String>,
    /// Si Edge echoue avant tout son, la phrase est dite par Piper.
    pub repli_hors_ligne: bool,
}

impl Default for ConfigParole {
    fn default() -> Self {
        ConfigParole {
            dossier_modeles: PathBuf::from("modeles"),
            moteur: "edge".into(),
            voix: "denise".into(),
            vitesse: 1.0,
            volume: 1.0,
            sortie: None,
            repli_hors_ligne: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EvenementParole {
    /// Le premier son de la reponse arrive aux haut-parleurs.
    Debut,
    /// Tout a ete dit.
    Fin,
    /// `stop()` a coupe la parole.
    Interrompu,
    /// Un `dire` vient d'etre joue en entier (un par appel de `dire` qui a produit du son, dans l'ordre).
    PhraseLue,
    Erreur(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Son {
    /// Le « pou-poum » de `son_ding` (deux notes sinusoidales graves).
    Ding,
}

type Rappel = Arc<dyn Fn(EvenementParole) + Send + Sync>;

// ───────────────────────────── catalogue ─────────────────────────────

struct EntreeCatalogue {
    cle: &'static str,
    moteur: &'static str,
    voix: &'static str,
    locuteur: Option<&'static str>,
}

const CATALOGUE: &[EntreeCatalogue] = &[
    EntreeCatalogue { cle: "denise", moteur: "edge", voix: "fr-FR-DeniseNeural", locuteur: None },
    EntreeCatalogue { cle: "henri", moteur: "edge", voix: "fr-FR-HenriNeural", locuteur: None },
    EntreeCatalogue { cle: "vivienne", moteur: "edge", voix: "fr-FR-VivienneMultilingualNeural", locuteur: None },
    EntreeCatalogue { cle: "remy", moteur: "edge", voix: "fr-FR-RemyMultilingualNeural", locuteur: None },
    EntreeCatalogue { cle: "siwis_hd", moteur: "kokoro", voix: "ff_siwis", locuteur: None },
    EntreeCatalogue { cle: "jarvis", moteur: "kokoro", voix: "bm_george", locuteur: None },
    EntreeCatalogue { cle: "tom", moteur: "piper", voix: "fr_FR-tom-medium", locuteur: None },
    EntreeCatalogue { cle: "pierre", moteur: "piper", voix: "fr_FR-upmc-medium", locuteur: Some("pierre") },
    EntreeCatalogue { cle: "jessica", moteur: "piper", voix: "fr_FR-upmc-medium", locuteur: Some("jessica") },
    EntreeCatalogue { cle: "siwis", moteur: "piper", voix: "fr_FR-siwis-medium", locuteur: None },
];

#[derive(Clone, Debug, PartialEq)]
struct VoixResolue {
    moteur: String,
    voix: String,
    locuteur: Option<String>,
}

fn resoudre(cfg: &ConfigParole) -> VoixResolue {
    let v = cfg.voix.trim();
    let bas = v.to_lowercase();
    if let Some(c) = CATALOGUE.iter().find(|c| c.cle == bas || c.voix.to_lowercase() == bas) {
        return VoixResolue { moteur: c.moteur.into(), voix: c.voix.into(), locuteur: c.locuteur.map(String::from) };
    }
    let moteur = cfg.moteur.trim().to_lowercase();
    let (voix, locuteur) = match v.split_once(':') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (v.to_string(), None),
    };
    let voix = if voix.is_empty() {
        match moteur.as_str() {
            "piper" => "fr_FR-siwis-medium".to_string(),
            "kokoro" => "ff_siwis".to_string(),
            _ => "fr-FR-DeniseNeural".to_string(),
        }
    } else {
        voix
    };
    VoixResolue { moteur: if moteur.is_empty() { "edge".into() } else { moteur }, voix, locuteur }
}

fn dossier_runtime(cfg: &ConfigParole) -> PathBuf {
    if let Some(d) = std::env::var_os("JARVIS_RUNTIME") {
        return PathBuf::from(d);
    }
    cfg.dossier_modeles.parent().map(|p| p.join("runtime")).unwrap_or_else(|| PathBuf::from("runtime"))
}

// ───────────────────────────── moteurs (charges a la demande) ─────────────────────────────

struct Moteurs {
    edge: edge::EdgeClient,
    espeak: Option<espeak::Espeak>,
    piper: Option<(String, piper::Piper)>,
    kokoro: Option<kokoro::Kokoro>,
    derniere_utilisation: Instant,
}

impl Moteurs {
    fn new() -> Self {
        Moteurs { edge: edge::EdgeClient::new(), espeak: None, piper: None, kokoro: None, derniere_utilisation: Instant::now() }
    }

    fn assurer_espeak(&mut self, cfg: &ConfigParole) -> Result<(), String> {
        if self.espeak.is_none() {
            let rt = dossier_runtime(cfg).join("espeak-ng");
            self.espeak = Some(espeak::Espeak::charger(&rt.join("espeak-ng.dll"), &rt)?);
            log::debug!("espeak-ng charge");
        }
        Ok(())
    }

    fn decharger_locaux(&mut self) {
        if self.piper.is_some() || self.kokoro.is_some() || self.espeak.is_some() {
            log::debug!("modeles locaux decharges");
        }
        self.piper = None;
        self.kokoro = None;
        self.espeak = None;
    }

    fn entretien(&mut self, delai_decharge: Duration) {
        self.edge.fermer_si_inactif(edge::REPOS_MAX);
        if self.derniere_utilisation.elapsed() > delai_decharge {
            self.decharger_locaux();
        }
    }

    /// Charge (sans rien dire) ce que la voix choisie utilisera : espeak d'abord (Piper et Kokoro en dépendent),
    /// puis le modèle. La voix en ligne (Edge) ne se charge pas : rien à lire sur le disque.
    fn charger_voix(&mut self, cfg: &ConfigParole, v: &VoixResolue) -> Result<(), String> {
        match v.moteur.as_str() {
            "piper" => {
                self.assurer_espeak(cfg)?;
                self.assurer_piper(cfg, v)
            }
            "kokoro" => {
                self.assurer_espeak(cfg)?;
                self.assurer_kokoro(cfg)
            }
            _ => Ok(()),
        }
    }

    fn assurer_piper(&mut self, cfg: &ConfigParole, v: &VoixResolue) -> Result<(), String> {
        let besoin = v.voix.clone();
        if self.piper.as_ref().map(|(n, _)| *n != besoin).unwrap_or(true) {
            self.piper = None;
            let chemin = cfg.dossier_modeles.join("piper").join(format!("{besoin}.onnx"));
            if !chemin.is_file() {
                return Err(format!("modele Piper introuvable : {}", chemin.display()));
            }
            let p = garde_panique(|| piper::Piper::charger(&chemin))?;
            self.piper = Some((besoin, p));
            log::debug!("piper charge");
        }
        Ok(())
    }

    fn assurer_kokoro(&mut self, cfg: &ConfigParole) -> Result<(), String> {
        if self.kokoro.is_none() {
            let d = cfg.dossier_modeles.join("kokoro");
            self.kokoro = Some(garde_panique(|| kokoro::Kokoro::charger(&d))?);
            log::debug!("kokoro charge");
        }
        Ok(())
    }

    /// Synthese complete locale (Piper), PCM mono + frequence.
    fn piper(&mut self, cfg: &ConfigParole, v: &VoixResolue, texte: &str) -> Result<(Vec<f32>, u32), String> {
        self.assurer_espeak(cfg)?;
        let besoin = v.voix.clone();
        if self.piper.as_ref().map(|(n, _)| *n != besoin).unwrap_or(true) {
            self.piper = None;
            let chemin = cfg.dossier_modeles.join("piper").join(format!("{besoin}.onnx"));
            if !chemin.is_file() {
                return Err(format!("modele Piper introuvable : {}", chemin.display()));
            }
            let p = garde_panique(|| piper::Piper::charger(&chemin))?;
            self.piper = Some((besoin, p));
            log::debug!("piper charge");
        }
        let (_, p) = self.piper.as_mut().unwrap();
        let longueur = 1.0 / cfg.vitesse.clamp(0.5, 2.0);
        let esp = self.espeak.as_mut().unwrap();
        let audio = garde_panique(|| p.synthetiser(esp, texte, longueur, v.locuteur.as_deref()))?;
        Ok((audio, p.freq))
    }

    fn kokoro(&mut self, cfg: &ConfigParole, v: &VoixResolue, texte: &str) -> Result<(Vec<f32>, u32), String> {
        self.assurer_espeak(cfg)?;
        if self.kokoro.is_none() {
            let d = cfg.dossier_modeles.join("kokoro");
            self.kokoro = Some(garde_panique(|| kokoro::Kokoro::charger(&d))?);
            log::debug!("kokoro charge");
        }
        let k = self.kokoro.as_mut().unwrap();
        let esp = self.espeak.as_mut().unwrap();
        let vitesse = cfg.vitesse.clamp(0.5, 2.0);
        let audio = garde_panique(|| k.synthetiser(esp, texte, &v.voix, vitesse))?;
        Ok((audio, kokoro::FREQ_KOKORO))
    }
}

fn garde_panique<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => Err("erreur interne (ONNX Runtime a-t-il ete initialise avec ort::init_from(...).commit() ?)".into()),
    }
}

// ───────────────────────────── etat partage ─────────────────────────────

#[derive(Default)]
struct Etat {
    /// Travaux `dire` pas encore entierement joues.
    en_attente: usize,
    parle: bool,
    marques: HashSet<u64>,
    prochaine_marque: u64,
}

enum Travail {
    Dire { texte: String, gen: u64 },
}

struct Inner {
    cfg: Mutex<ConfigParole>,
    rappel: Rappel,
    lecteur: Lecteur,
    etat: Mutex<Etat>,
    file: Mutex<VecDeque<Travail>>,
    reveil: Condvar,
    arret: AtomicBool,
    moteurs: Mutex<Moteurs>,
    decharge: Duration,
    dernier_id: AtomicU64,
}

impl Inner {
    fn gen(&self) -> u64 {
        self.lecteur.partage.generation.load(Ordering::SeqCst)
    }

    fn evenement(&self, e: EvenementParole) {
        (self.rappel)(e);
    }

    fn debut_si_besoin(&self, gen: u64) {
        let emettre = {
            let mut e = self.etat.lock().unwrap();
            if gen == self.gen() && !e.parle {
                e.parle = true;
                true
            } else {
                false
            }
        };
        if emettre {
            self.evenement(EvenementParole::Debut);
        }
    }

    /// Un travail `dire` est fini cote synthese ; `marque` = le son est envoye, on attend qu'il soit joue.
    fn fin_synthese(&self, gen: u64, avec_son: bool) {
        let mut fin = false;
        let mut lue_sans_son = false;
        {
            let mut e = self.etat.lock().unwrap();
            if gen != self.gen() {
                return;
            }
            if avec_son {
                let id = e.prochaine_marque;
                e.prochaine_marque += 1;
                e.marques.insert(id);
                self.lecteur.envoyer(Msg::Marque { gen, id });
                self.dernier_id.store(id, Ordering::SeqCst);
            } else {
                e.en_attente = e.en_attente.saturating_sub(1);
                lue_sans_son = true;
                if e.en_attente == 0 && e.parle {
                    e.parle = false;
                    fin = true;
                }
            }
        }
        if lue_sans_son {
            // phrase sans aucun son : elle compte quand meme comme lue, pour que le compteur de l'orchestre ne prenne pas de retard
            self.evenement(EvenementParole::PhraseLue);
        }
        if fin {
            self.evenement(EvenementParole::Fin);
        }
    }

    fn marque_atteinte(&self, id: u64) {
        let mut fin = false;
        {
            let mut e = self.etat.lock().unwrap();
            if !e.marques.remove(&id) {
                return; // marque d'avant un stop()
            }
            e.en_attente = e.en_attente.saturating_sub(1);
            if e.en_attente == 0 && e.parle {
                e.parle = false;
                fin = true;
            }
        }
        self.evenement(EvenementParole::PhraseLue);
        if fin {
            self.evenement(EvenementParole::Fin);
        }
    }

    fn synth_phrase(&self, cfg: &ConfigParole, phrase: &str, gen: u64) -> Result<(), String> {
        let v = resoudre(cfg);
        let volume = cfg.volume.clamp(0.0, 4.0);
        let mut m = self.moteurs.lock().unwrap();
        m.derniere_utilisation = Instant::now();
        let envoyer = |pcm: &[f32], freq: u32| {
            if gen != self.gen() || pcm.is_empty() {
                return;
            }
            self.debut_si_besoin(gen);
            let data: Vec<f32> = pcm.iter().map(|s| (s * volume).clamp(-1.0, 1.0)).collect();
            self.lecteur.envoyer(Msg::Audio { gen, rate: freq, data });
        };
        match v.moteur.as_str() {
            "piper" => {
                let (a, f) = m.piper(cfg, &v, phrase)?;
                envoyer(&a, f);
                Ok(())
            }
            "kokoro" => {
                let (a, f) = m.kokoro(cfg, &v, phrase)?;
                envoyer(&a, f);
                Ok(())
            }
            _ => {
                let debit = ((cfg.vitesse.clamp(0.5, 2.0) - 1.0) * 100.0).round() as i32;
                let continuer = || gen == self.gen() && !self.arret.load(Ordering::SeqCst);
                let r = m.edge.synthese(phrase, &v.voix, debit, &continuer, &mut |pcm| envoyer(pcm, edge::FREQ_EDGE));
                match r {
                    Ok(()) => Ok(()),
                    Err(e) if gen != self.gen() => {
                        log::debug!("edge interrompu ({})", e.message);
                        Ok(())
                    }
                    Err(e) if e.donne => {
                        log::warn!("voix en ligne coupee en route ({})", e.message);
                        Ok(())
                    }
                    Err(e) if cfg.repli_hors_ligne => {
                        log::warn!("voix en ligne indisponible ({}) : voix locale", e.message);
                        let secours = VoixResolue { moteur: "piper".into(), voix: "fr_FR-siwis-medium".into(), locuteur: None };
                        let (a, f) = m.piper(cfg, &secours, phrase)?;
                        envoyer(&a, f);
                        Ok(())
                    }
                    Err(e) => Err(format!("voix en ligne : {}", e.message)),
                }
            }
        }
    }

    fn traiter_dire(&self, texte: &str, gen: u64) {
        let cfg = self.cfg.lock().unwrap().clone();
        let propre = texte::nettoyer(texte);
        if !texte::a_des_mots(&propre) {
            self.fin_synthese(gen, false);
            return;
        }
        self.lecteur.envoyer(Msg::Ouvrir);
        let mut avec_son = false;
        for phrase in texte::decouper_phrases(&propre, 40) {
            if gen != self.gen() || self.arret.load(Ordering::SeqCst) {
                break;
            }
            if !texte::a_des_mots(&phrase) {
                continue;
            }
            avec_son = true;
            if let Err(e) = self.synth_phrase(&cfg, &phrase, gen) {
                log::warn!("synthese : {e}");
                if gen == self.gen() {
                    self.evenement(EvenementParole::Erreur(e));
                }
            }
        }
        self.fin_synthese(gen, avec_son);
    }
}

fn boucle_travail(inner: Arc<Inner>) {
    loop {
        let travail = {
            let mut f = inner.file.lock().unwrap();
            loop {
                if inner.arret.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(t) = f.pop_front() {
                    break Some(t);
                }
                let (g, r) = inner.reveil.wait_timeout(f, Duration::from_secs(5)).unwrap();
                f = g;
                if r.timed_out() && f.is_empty() {
                    break None;
                }
            }
        };
        match travail {
            Some(Travail::Dire { texte, gen }) => {
                if gen == inner.gen() {
                    inner.traiter_dire(&texte, gen);
                }
            }
            None => {
                let occupe = {
                    let e = inner.etat.lock().unwrap();
                    e.parle || e.en_attente > 0
                };
                if let Ok(mut m) = inner.moteurs.try_lock() {
                    if occupe {
                        m.derniere_utilisation = Instant::now();
                    }
                    m.entretien(inner.decharge);
                }
            }
        }
    }
}

// ───────────────────────────── API publique ─────────────────────────────

pub struct Parole {
    inner: Arc<Inner>,
    fil: Mutex<Option<JoinHandle<()>>>,
}

impl Parole {
    /// Demarre le moteur vocal. Rien n'est charge : ni modele, ni connexion, ni flux audio.
    pub fn demarrer(cfg: ConfigParole, rappel: impl Fn(EvenementParole) + Send + Sync + 'static) -> Result<Parole, String> {
        let decharge = std::env::var("VOIX_PAROLE_DECHARGE_S")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(DECHARGE_APRES_S);
        let sortie = cfg.sortie.clone();
        let rappel: Rappel = Arc::new(rappel);
        let inner = Arc::new_cyclic(|faible: &std::sync::Weak<Inner>| {
            let f = faible.clone();
            let lecteur = Lecteur::new(
                sortie,
                Arc::new(move |e| {
                    if let Some(i) = f.upgrade() {
                        match e {
                            Evt::Marque(id) => i.marque_atteinte(id),
                            Evt::Erreur(m) => {
                                log::warn!("sortie audio : {m}");
                                i.evenement(EvenementParole::Erreur(m));
                            }
                        }
                    }
                }),
            );
            Inner {
                cfg: Mutex::new(cfg),
                rappel,
                lecteur,
                etat: Mutex::new(Etat::default()),
                file: Mutex::new(VecDeque::new()),
                reveil: Condvar::new(),
                arret: AtomicBool::new(false),
                moteurs: Mutex::new(Moteurs::new()),
                decharge: Duration::from_secs(decharge),
                dernier_id: AtomicU64::new(0),
            }
        });
        let i2 = inner.clone();
        let fil = std::thread::Builder::new()
            .name("parole-synthese".into())
            .spawn(move || boucle_travail(i2))
            .map_err(|e| format!("fil de synthese : {e}"))?;
        Ok(Parole { inner, fil: Mutex::new(Some(fil)) })
    }

    /// Dit le texte (non bloquant, mis en file). La lecture commence des la premiere phrase prete.
    pub fn dire(&self, texte: &str) {
        let gen = self.inner.gen();
        {
            let mut e = self.inner.etat.lock().unwrap();
            e.en_attente += 1;
        }
        self.inner.file.lock().unwrap().push_back(Travail::Dire { texte: texte.to_string(), gen });
        self.inner.reveil.notify_one();
    }

    /// Coupe net (interruption par l'utilisateur) et vide la file.
    pub fn stop(&self) {
        let etait = {
            let mut e = self.inner.etat.lock().unwrap();
            let etait = e.parle || e.en_attente > 0;
            self.inner.lecteur.partage.generation.fetch_add(1, Ordering::SeqCst);
            self.inner.file.lock().unwrap().clear();
            e.en_attente = 0;
            e.parle = false;
            e.marques.clear();
            self.inner.lecteur.partage.vider();
            self.inner.lecteur.partage.regler_gain(1.0); // la prochaine phrase repart au volume normal
            etait
        };
        if etait {
            self.inner.evenement(EvenementParole::Interrompu);
        }
    }

    /// Vrai tant que Jarvis parle (texte en file, en synthese ou pas encore joue).
    pub fn parle(&self) -> bool {
        let e = self.inner.etat.lock().unwrap();
        e.parle || e.en_attente > 0
    }

    /// Baisse (ou remet) la voix EN COURS de lecture, tout de suite et sans clic (rampe de ~50 ms) : `facteur` 1,0 =
    /// volume normal, 0,3 = 30 %. Touche le son deja en file, pas seulement la phrase suivante. `stop()` le remet a 1,0.
    pub fn attenuer(&self, facteur: f32) {
        self.inner.lecteur.partage.regler_gain(facteur);
    }

    /// Joue un son (sans passer par la file de synthese).
    pub fn son(&self, s: Son) {
        let (data, freq) = match s {
            Son::Ding => son_ding(false, 0.22),
        };
        let gen = self.inner.gen();
        self.inner.lecteur.envoyer(Msg::Audio { gen, rate: freq, data });
    }

    /// Change de voix, de vitesse, de volume ou de sortie, a chaud.
    pub fn reconfigurer(&self, cfg: ConfigParole) {
        let sortie_change = {
            let mut c = self.inner.cfg.lock().unwrap();
            let ch = c.sortie != cfg.sortie;
            *c = cfg.clone();
            ch
        };
        if sortie_change {
            self.inner.lecteur.envoyer(Msg::Sortie(cfg.sortie));
        }
    }

    /// Paires (moteur, voix) utilisables : les voix Edge, et les voix locales dont les fichiers sont presents.
    pub fn voix_disponibles(&self) -> Vec<(String, String)> {
        let cfg = self.inner.cfg.lock().unwrap().clone();
        let mut v = Vec::new();
        for c in CATALOGUE {
            let present = match c.moteur {
                "edge" => true,
                "piper" => cfg.dossier_modeles.join("piper").join(format!("{}.onnx", c.voix)).is_file(),
                _ => {
                    let d = cfg.dossier_modeles.join("kokoro");
                    d.join("kokoro-v1.0.onnx").is_file() && d.join("voices-v1.0.bin").is_file()
                }
            };
            if present {
                v.push((c.moteur.to_string(), c.cle.to_string()));
            }
        }
        v
    }

    /// Synthetise `texte` dans un WAV (PCM 16 bits mono), sans le jouer. Bloquant.
    pub fn synthetiser_wav(&self, texte: &str, chemin: &Path) -> Result<(), String> {
        let cfg = self.inner.cfg.lock().unwrap().clone();
        let propre = texte::nettoyer(texte);
        if !texte::a_des_mots(&propre) {
            return Err("rien a dire".into());
        }
        let v = resoudre(&cfg);
        let volume = cfg.volume.clamp(0.0, 4.0);
        let mut m = self.inner.moteurs.lock().unwrap();
        m.derniere_utilisation = Instant::now();
        let mut pcm: Vec<f32> = Vec::new();
        let mut freq = edge::FREQ_EDGE;
        let phrases = texte::decouper_phrases(&propre, 40);
        for p in phrases.iter().filter(|p| texte::a_des_mots(p)) {
            match v.moteur.as_str() {
                "piper" => {
                    let (a, f) = m.piper(&cfg, &v, p)?;
                    pcm.extend(a);
                    freq = f;
                }
                "kokoro" => {
                    let (a, f) = m.kokoro(&cfg, &v, p)?;
                    pcm.extend(a);
                    freq = f;
                }
                _ => {
                    let debit = ((cfg.vitesse.clamp(0.5, 2.0) - 1.0) * 100.0).round() as i32;
                    let mut recu: Vec<f32> = Vec::new();
                    let r = m.edge.synthese(p, &v.voix, debit, &|| true, &mut |x| recu.extend_from_slice(x));
                    match r {
                        Ok(()) => {
                            pcm.extend(recu);
                            freq = edge::FREQ_EDGE;
                        }
                        Err(e) if cfg.repli_hors_ligne && !e.donne => {
                            log::warn!("voix en ligne indisponible ({}) : voix locale", e.message);
                            let s = VoixResolue { moteur: "piper".into(), voix: "fr_FR-siwis-medium".into(), locuteur: None };
                            let (a, f) = m.piper(&cfg, &s, p)?;
                            pcm.extend(a);
                            freq = f;
                        }
                        Err(e) => return Err(format!("voix en ligne : {}", e.message)),
                    }
                }
            }
            // petite respiration entre deux phrases
            pcm.extend(std::iter::repeat(0.0).take((freq as usize) / 20));
        }
        if pcm.is_empty() {
            return Err("aucun son produit".into());
        }
        for s in pcm.iter_mut() {
            *s = (*s * volume).clamp(-1.0, 1.0);
        }
        wav::ecrire(chemin, &pcm, freq)
    }

    /// Liste des haut-parleurs (noms Windows).
    pub fn liste_sorties() -> Vec<String> {
        lecteur::liste_sorties()
    }

    // ── extensions (hors API de base) ──

    /// Ouvre la connexion Edge a l'avance (a appeler quand l'utilisateur commence a parler). Sans effet pour Piper/Kokoro.
    pub fn prechauffer(&self) {
        let i = self.inner.clone();
        let cfg = i.cfg.lock().unwrap().clone();
        if resoudre(&cfg).moteur == "edge" {
            std::thread::spawn(move || {
                if let Ok(mut m) = i.moteurs.try_lock() {
                    if let Err(e) = m.edge.prechauffer() {
                        log::debug!("voix en ligne : prechauffage impossible (hors ligne ?) : {e}");
                    }
                }
            });
        }
    }

    /// Charge la voix locale choisie (Piper / Kokoro + espeak) dès maintenant, en arrière-plan, au lieu d'attendre la
    /// première phrase. Une erreur remonte par un événement `Erreur`. Sans effet pour la voix en ligne.
    pub fn precharger(&self) -> Option<JoinHandle<()>> {
        let i = self.inner.clone();
        let cfg = i.cfg.lock().unwrap().clone();
        let voix = resoudre(&cfg);
        if voix.moteur == "edge" {
            return None;
        }
        let nom = format!("{} ({})", voix.voix, voix.moteur);
        let rappel_i = i.clone();
        std::thread::Builder::new().name("parole-precharge".into()).spawn(move || {
            let t = Instant::now();
            let r = i.moteurs.lock().map_err(|_| "verrou des moteurs empoisonne".to_string()).and_then(|mut m| {
                let r = m.charger_voix(&cfg, &voix);
                m.derniere_utilisation = Instant::now();
                r
            });
            match r {
                Ok(()) => log::info!("voix {nom} chargee en {} ms", t.elapsed().as_millis()),
                Err(e) => rappel_i.evenement(EvenementParole::Erreur(format!("chargement de la voix {nom} : {e}"))),
            }
        })
        .map_err(|e| log::warn!("fil de prechargement de la voix : {e}"))
        .ok()
    }

    /// Anti-echo : recoit le signal reellement envoye aux haut-parleurs, en mono 16 kHz (blocs de ~15 ms).
    /// `None` retire le rappel.
    pub fn signal_joue(&self, rappel: Option<Arc<dyn Fn(&[f32]) + Send + Sync>>) {
        self.inner.lecteur.envoyer(Msg::Reference(rappel));
    }

    /// Latence estimee de la sortie audio (ms), pour regler le retard de l'anti-echo ; 0 si inconnue.
    pub fn latence_sortie_ms(&self) -> u32 {
        self.inner.lecteur.partage.latence_ms.load(Ordering::Relaxed)
    }
}

impl Drop for Parole {
    fn drop(&mut self) {
        self.inner.arret.store(true, Ordering::SeqCst);
        self.inner.lecteur.partage.generation.fetch_add(1, Ordering::SeqCst);
        self.inner.lecteur.partage.vider();
        self.inner.reveil.notify_all();
        if let Some(f) = self.fil.lock().unwrap().take() {
            let _ = f.join();
        }
        // le Lecteur se ferme dans son propre Drop (quand `inner` est libere)
        if let Ok(mut m) = self.inner.moteurs.lock() {
            m.edge.fermer();
            m.decharger_locaux();
        }
    }
}

/// Le « pou-poum » : deux notes graves et rondes qui s'eteignent doucement (`son_ding` de core/audio.py).
fn son_ding(aigu: bool, volume: f32) -> (Vec<f32>, u32) {
    let freq = 22050u32;
    let note = |hauteur: f32, duree: f32| -> Vec<f32> {
        let n = (freq as f32 * duree) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / freq as f32;
                let onde = (2.0 * std::f32::consts::PI * hauteur * t).sin() + 0.25 * (2.0 * std::f32::consts::PI * 2.0 * hauteur * t).sin();
                onde * (t / 0.012).min(1.0) * (-t * 14.0).exp()
            })
            .collect()
    };
    let (f1, f2) = if aigu { (392.0, 523.0) } else { (294.0, 392.0) };
    let mut s = note(f1, 0.13);
    s.extend(std::iter::repeat(0.0).take((freq as f32 * 0.03) as usize));
    s.extend(note(f2, 0.24));
    (s.into_iter().map(|x| x / 1.25 * volume).collect(), freq)
}

#[allow(dead_code)]
fn _inutilise(_: HashMap<u8, u8>) {}
