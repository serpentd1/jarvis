//! Fil d'ecoute : micro -> mot-cle -> enregistrement (VAD) -> reconnaissance vocale.
use crate::config::{ConfigEcoute, EvenementEcoute};
use crate::micro;
use crate::mot_cle::MotCle;
use crate::stt::Stt;
use crate::texte;
use crate::vad::Vad;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const BLOC: usize = 1280; // 80 ms a 16 kHz
const DUREE_BLOC: f32 = 0.08;
const AVANT_BLOCS: usize = 25; // 2 s de memoire avant le mot-cle
const PREFIXE_DESSUS_BLOCS: usize = 10; // 0,8 s gardees avant ta voix quand tu parles par-dessus Jarvis
/// Premiere transcription partielle des 0,4 s de voix, puis toutes les 300 ms.
const PARTIEL_DES_S: f32 = 0.4;
const PARTIEL_TOUTES: Duration = Duration::from_millis(300);

pub fn verrou<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Inner {
    pub cfg: ConfigEcoute,
    pub rappel: Box<dyn Fn(EvenementEcoute) + Send + Sync>,
    pub stop: AtomicBool,
    pub micro_on: AtomicBool,
    pub parle: AtomicBool,
    pub ecouter: AtomicBool,
    pub annuler: AtomicBool,
    pub stt: Mutex<Option<Stt>>,
    pub dernier: Mutex<Instant>,
    pub occupe: AtomicUsize,
    pub injection: Mutex<VecDeque<i16>>,
    pub fils: Mutex<Vec<JoinHandle<()>>>,
    /// Une transcription partielle est en cours (il n'y en a jamais deux a la fois).
    pub partiel_en_cours: AtomicBool,
    /// Numero de l'enonce en cours par-dessus Jarvis : un partiel d'un enonce fini n'est pas emis.
    pub serie_partiel: AtomicU64,
}

impl Inner {
    pub fn emettre(&self, ev: EvenementEcoute) {
        (self.rappel)(ev);
    }

    /// Charge le modele STT s'il ne l'est pas ; renvoie le temps de chargement (ms, 0 s'il l'etait deja).
    pub fn charger_stt(&self) -> Result<u32, String> {
        let mut g = verrou(&self.stt);
        let mut ms = 0;
        if g.is_none() {
            let t = Instant::now();
            *g = Some(Stt::charger(&self.cfg.dossier_modeles.join("parakeet"), self.cfg.threads)?);
            ms = t.elapsed().as_millis() as u32;
            log::info!("STT charge en {ms} ms");
        }
        *verrou(&self.dernier) = Instant::now();
        Ok(ms)
    }

    /// Transcrit (charge le modele au besoin). Renvoie (texte final, calcul_ms).
    pub fn transcrire(&self, audio: &[f32]) -> Result<(String, u32), String> {
        self.occupe.fetch_add(1, SeqCst);
        let r = (|| {
            let mut g = verrou(&self.stt);
            if g.is_none() {
                let t = Instant::now();
                *g = Some(Stt::charger(&self.cfg.dossier_modeles.join("parakeet"), self.cfg.threads)?);
                log::info!("STT charge en {} ms", t.elapsed().as_millis());
            }
            let t = Instant::now();
            let brut = g.as_mut().unwrap().transcrire(audio)?;
            let ms = t.elapsed().as_millis() as u32;
            *verrou(&self.dernier) = Instant::now();
            Ok((texte::finaliser(&brut), ms))
        })();
        self.occupe.fetch_sub(1, SeqCst);
        r
    }

    fn lancer_fil(self: &Arc<Self>, f: impl FnOnce(Arc<Inner>) + Send + 'static) {
        let moi = self.clone();
        let h = std::thread::spawn(move || f(moi));
        let mut v = verrou(&self.fils);
        v.retain(|h| !h.is_finished());
        v.push(h);
    }

    /// Pre-charge le STT en arriere-plan (des que le mot-cle est entendu).
    pub fn precharger(self: &Arc<Self>) {
        match self.stt.try_lock() {
            Ok(g) if g.is_some() => {
                *verrou(&self.dernier) = Instant::now();
                return;
            }
            Ok(_) => {}
            Err(_) => return, // deja en cours de chargement ou d'utilisation
        }
        self.occupe.fetch_add(1, SeqCst);
        self.lancer_fil(|i| {
            if let Err(e) = i.charger_stt() {
                i.emettre(EvenementEcoute::Erreur(format!("chargement du STT : {e}")));
            }
            i.occupe.fetch_sub(1, SeqCst);
        });
    }

    /// Transcription provisoire (par-dessus Jarvis) : dans un fil a part, sans bloquer la capture du micro. Sans effet si
    /// une autre est deja en cours. Le resultat n'est emis que si l'enonce n'est pas fini entre-temps.
    fn lancer_partiel(self: &Arc<Self>, audio: Vec<i16>, serie: u64) {
        if self.partiel_en_cours.swap(true, SeqCst) {
            return;
        }
        self.lancer_fil(move |i| {
            let f: Vec<f32> = audio.iter().map(|&s| s as f32 / 32768.0).collect();
            drop(audio);
            let r = i.transcrire(&f);
            i.partiel_en_cours.store(false, SeqCst);
            if i.serie_partiel.load(SeqCst) != serie {
                return;
            }
            match r {
                Ok((t, _)) if !t.is_empty() => i.emettre(EvenementEcoute::Partiel { texte: t }),
                Ok(_) => {}
                Err(e) => log::warn!("transcription partielle : {e}"),
            }
        });
    }

    fn lancer_stt(self: &Arc<Self>, audio: Vec<i16>) {
        self.occupe.fetch_add(1, SeqCst);
        self.lancer_fil(move |i| {
            let f: Vec<f32> = audio.iter().map(|&s| s as f32 / 32768.0).collect();
            let audio_ms = (audio.len() / 16) as u32;
            drop(audio);
            match i.transcrire(&f) {
                Ok((t, ms)) if !t.is_empty() => i.emettre(EvenementEcoute::Transcription { texte: t, audio_ms, calcul_ms: ms }),
                Ok(_) => i.emettre(EvenementEcoute::RienEntendu),
                Err(e) => i.emettre(EvenementEcoute::Erreur(format!("transcription : {e}"))),
            }
            i.occupe.fetch_sub(1, SeqCst);
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    Conversation,
}

struct Moteur {
    i: Arc<Inner>,
    mot: MotCle,
    vad: Vad,
    tx: SyncSender<Vec<i16>>,
    rx: Receiver<Vec<i16>>,
    flux: Option<cpal::Stream>,
    attente_micro: Instant,
    dernier_son: Instant,
    en_attente: Vec<i16>,
    avant: VecDeque<Vec<i16>>,
    bruit: VecDeque<f32>,
}

pub fn niveau(b: &[i16]) -> f32 {
    if b.is_empty() {
        return 0.0;
    }
    let s: f64 = b.iter().map(|&x| (x as f64) * (x as f64)).sum();
    (s / b.len() as f64).sqrt() as f32
}

/// Chargement séquentiel demandé (diagnostic, retour en arrière) : JARVIS_CHARGEMENT_SEQUENTIEL=1.
pub fn chargement_sequentiel() -> bool {
    std::env::var("JARVIS_CHARGEMENT_SEQUENTIEL").is_ok_and(|v| v == "1")
}

/// Le mot-clé (3 modèles) et le VAD ne dépendent pas l'un de l'autre : chargés en parallèle. Une erreur dans l'un
/// ou l'autre est renvoyée avec le nom de ce qui a échoué (les deux si les deux échouent).
fn charger_mot_cle_et_vad(dossier: &std::path::Path) -> Result<(MotCle, Vad), String> {
    let mot = || MotCle::nouveau(&dossier.join("openwakeword")).map_err(|e| format!("mot-cle : {e}"));
    let vad = || Vad::nouveau(&dossier.join("vad").join("silero_vad_v6.onnx")).map_err(|e| format!("VAD : {e}"));
    let (m, v) = if chargement_sequentiel() {
        (mot(), vad())
    } else {
        std::thread::scope(|s| {
            let h = s.spawn(vad);
            let m = mot();
            let v = h.join().unwrap_or_else(|_| Err("VAD : le chargement a plante".into()));
            (m, v)
        })
    };
    match (m, v) {
        (Ok(m), Ok(v)) => Ok((m, v)),
        (Err(a), Err(b)) => Err(format!("{a} ; {b}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

pub fn demarrer_fil(i: Arc<Inner>) -> Result<JoinHandle<()>, String> {
    let (pret_tx, pret_rx) = sync_channel::<Result<(), String>>(1);
    let h = std::thread::Builder::new()
        .name("voix-ecoute".into())
        .spawn(move || {
            // le flux cpal n'est pas `Send` : tout est cree dans ce fil
            let dossier = i.cfg.dossier_modeles.clone();
            let charge = charger_mot_cle_et_vad(&dossier);
            let (mot, vad) = match charge {
                Ok(x) => x,
                Err(e) => {
                    let _ = pret_tx.send(Err(e));
                    return;
                }
            };
            let _ = pret_tx.send(Ok(()));
            let (tx, rx) = sync_channel::<Vec<i16>>(128);
            let mut m = Moteur {
                i,
                mot,
                vad,
                tx,
                rx,
                flux: None,
                attente_micro: Instant::now() - Duration::from_secs(10),
                dernier_son: Instant::now(),
                en_attente: Vec::with_capacity(BLOC * 2),
                avant: VecDeque::with_capacity(AVANT_BLOCS + 1),
                bruit: VecDeque::with_capacity(26),
            };
            m.boucle();
        })
        .map_err(|e| e.to_string())?;
    match pret_rx.recv() {
        Ok(Ok(())) => Ok(h),
        Ok(Err(e)) => {
            let _ = h.join();
            Err(e)
        }
        Err(_) => Err("le fil d'ecoute s'est arrete au demarrage".into()),
    }
}

impl Moteur {
    fn gerer_micro(&mut self) {
        let voulu = self.i.micro_on.load(SeqCst) && !self.i.cfg.sans_micro;
        if !voulu {
            if self.flux.take().is_some() {
                log::info!("micro ferme");
                self.en_attente.clear();
                while self.rx.try_recv().is_ok() {}
            }
            return;
        }
        if self.flux.is_some() && self.dernier_son.elapsed() > Duration::from_secs(2) {
            log::warn!("micro muet depuis 2 s : reouverture");
            self.flux = None;
        }
        if self.flux.is_none() && self.attente_micro.elapsed() > Duration::from_secs(3) {
            self.attente_micro = Instant::now();
            match micro::ouvrir(&self.i.cfg.micro, self.tx.clone()) {
                Ok(f) => {
                    self.flux = Some(f);
                    self.dernier_son = Instant::now();
                }
                Err(e) => self.i.emettre(EvenementEcoute::Erreur(format!("micro : {e}"))),
            }
        }
    }

    fn decharger_si_inactif(&self) {
        let d = self.i.cfg.stt_decharger_apres_s;
        if d == 0 || self.i.occupe.load(SeqCst) > 0 {
            return;
        }
        if let Ok(mut g) = self.i.stt.try_lock() {
            if g.is_some() && verrou(&self.i.dernier).elapsed() > Duration::from_secs(d as u64) {
                *g = None;
                log::info!("STT decharge (inactif depuis {d} s)");
            }
        }
    }

    /// Prochain bloc de 80 ms : fichier injecte en priorite, sinon micro.
    fn bloc(&mut self, delai: Duration) -> Option<Vec<i16>> {
        {
            let mut q = verrou(&self.i.injection);
            if !q.is_empty() {
                let n = q.len().min(BLOC);
                let mut b: Vec<i16> = q.drain(..n).collect();
                b.resize(BLOC, 0);
                drop(q);
                self.noter(&b);
                return Some(b);
            }
        }
        if self.en_attente.len() < BLOC {
            match self.rx.recv_timeout(delai) {
                Ok(v) => {
                    self.dernier_son = Instant::now();
                    self.en_attente.extend_from_slice(&v);
                }
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        if self.en_attente.len() < BLOC {
            return None;
        }
        let b: Vec<i16> = self.en_attente.drain(..BLOC).collect();
        self.noter(&b);
        Some(b)
    }

    fn noter(&mut self, b: &[i16]) {
        if self.bruit.len() >= 25 {
            self.bruit.pop_front();
        }
        self.bruit.push_back(niveau(b));
    }

    fn fond(&self) -> f32 {
        if self.bruit.is_empty() {
            return 200.0;
        }
        let mut v: Vec<f32> = self.bruit.iter().copied().collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let rang = 0.2 * (v.len() - 1) as f32;
        let (i, f) = (rang as usize, rang.fract());
        let p = v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * f;
        p.min(500.0)
    }

    fn boucle(&mut self) {
        let mut derniere_verif = Instant::now();
        let (mut parlait, mut dessus) = (false, 0.0f32);
        while !self.i.stop.load(SeqCst) {
            self.gerer_micro();
            if derniere_verif.elapsed() > Duration::from_secs(1) {
                derniere_verif = Instant::now();
                self.decharger_si_inactif();
            }
            self.i.annuler.store(false, SeqCst);
            let Some(b) = self.bloc(Duration::from_millis(100)) else { continue };
            let parle = self.i.parle.load(SeqCst);
            if !parle && self.i.ecouter.swap(false, SeqCst) {
                self.enregistrer(Mode::Conversation, Vec::new());
                continue;
            }
            let score = match self.mot.score(&b) {
                Ok(s) => s,
                Err(e) => {
                    self.i.emettre(EvenementEcoute::Erreur(format!("mot-cle : {e}")));
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            };
            if parle && !parlait {
                self.vad.reinitialiser(); // le VAD n'a rien vu pendant le silence : il repart propre
                dessus = 0.0;
            }
            parlait = parle;
            let seuil = if parle { self.i.cfg.seuil_mot_cle.max(self.i.cfg.seuil_mot_cle_parole) } else { self.i.cfg.seuil_mot_cle };
            let mut recycle = if self.avant.len() >= AVANT_BLOCS { self.avant.pop_front() } else { None };
            match recycle.as_mut() {
                Some(v) => {
                    v.clear();
                    v.extend_from_slice(&b);
                }
                None => recycle = Some(b),
            }
            self.avant.push_back(recycle.unwrap());
            if score >= seuil {
                log::info!("mot-cle : score {score:.2}");
                self.i.emettre(EvenementEcoute::MotCle { score });
                self.mot.reinitialiser();
                self.i.precharger();
                let prefixe: Vec<Vec<i16>> = self.avant.drain(..).collect();
                self.enregistrer(Mode::Normal, prefixe);
                continue;
            }
            // ta voix par-dessus celle de Jarvis : voix franche (VAD strict) et assez forte, 0,24 s de suite
            if parle && self.i.cfg.ecoute_pendant_parole {
                let fort = match self.vad.proba(self.avant.back().map(|b| &b[..]).unwrap_or(&[])) {
                    Ok(p) => p >= self.i.cfg.seuil_voix_pendant && niveau(self.avant.back().map(|b| &b[..]).unwrap_or(&[])) > self.seuil_dessus(),
                    Err(_) => false,
                };
                dessus = if fort { dessus + DUREE_BLOC } else { 0.0 };
                if dessus >= 0.24 {
                    dessus = 0.0;
                    let n = self.avant.len().min(PREFIXE_DESSUS_BLOCS);
                    let debut = self.avant.len() - n;
                    let prefixe: Vec<Vec<i16>> = self.avant.drain(debut..).collect();
                    self.avant.clear();
                    self.enregistrer_dessus(prefixe);
                    self.vad.reinitialiser();
                }
            }
        }
    }

    /// Niveau minimal de ta voix par-dessus Jarvis : au-dessus de l'echo de ses enceintes (mesure juste avant).
    fn seuil_dessus(&self) -> f32 {
        (self.fond() * 1.5).max(self.i.cfg.volume_min_parole)
    }

    fn abandon(&self) -> bool {
        self.i.stop.load(SeqCst) || self.i.annuler.swap(false, SeqCst) || !self.i.micro_on.load(SeqCst)
    }

    /// Enregistre une phrase (portage de Micro.enregistrer_commande), puis lance la transcription.
    fn enregistrer(&mut self, mode: Mode, prefixe: Vec<Vec<i16>>) {
        let cfg = self.i.cfg.clone();
        let conv = mode == Mode::Conversation;
        let (ignorer_debut, voix_min, volume_min, p_debut) = if conv {
            (0.0f32, 0.35f32, cfg.volume_min_conversation, cfg.seuil_vad.min(0.35))
        } else {
            (0.3, 0.24, cfg.volume_min, cfg.seuil_vad)
        };
        let seuil = (self.fond() * 3.0).max(volume_min);
        let silence_fin = cfg.silence_fin_ms as f32 / 1000.0;
        let duree_max = cfg.duree_max_ms as f32 / 1000.0;
        let mut attente = cfg.attente_parole_ms as f32 / 1000.0;
        self.vad.reinitialiser();
        let mut deja = 0.0f32;
        for b in &prefixe {
            if self.vad.proba(b).unwrap_or(0.0) >= 0.5 && niveau(b) > seuil {
                deja += DUREE_BLOC;
            }
        }
        let deja_dit = deja >= 1.3;
        let mut parle_signale = false;
        if deja_dit {
            attente = attente.min(1.0);
            self.i.emettre(EvenementEcoute::DebutParole);
            parle_signale = true;
        }
        let mut avant_voix: VecDeque<Vec<i16>> = VecDeque::new();
        let mut audio: Vec<i16> = Vec::new();
        let (mut parle, mut silence, mut temps, mut continu, mut parole) = (false, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut plus_fort, mut proba_max) = (0.0f32, 0.0f32);
        loop {
            if self.abandon() {
                return;
            }
            self.gerer_micro();
            let Some(b) = self.bloc(Duration::from_millis(100)) else { continue };
            temps += DUREE_BLOC;
            let p = match self.vad.proba(&b) {
                Ok(p) => p,
                Err(e) => {
                    self.i.emettre(EvenementEcoute::Erreur(format!("VAD : {e}")));
                    return;
                }
            };
            let n = niveau(&b);
            plus_fort = plus_fort.max(n);
            proba_max = proba_max.max(p);
            let fort = if parle { p >= 0.35 && n > seuil * 0.5 } else { p >= p_debut && n > seuil };
            if !parle {
                if avant_voix.len() >= 10 {
                    avant_voix.pop_front(); // 0,8 s gardees avant le debut de la voix
                }
                avant_voix.push_back(b);
                continu = if fort && temps > ignorer_debut { continu + DUREE_BLOC } else { 0.0 };
                if continu >= voix_min {
                    parle = true;
                    for v in &prefixe {
                        audio.extend_from_slice(v);
                    }
                    for v in avant_voix.drain(..) {
                        audio.extend_from_slice(&v);
                    }
                    if !parle_signale {
                        self.i.emettre(EvenementEcoute::DebutParole);
                        parle_signale = true;
                    }
                } else if temps > attente {
                    break;
                }
            } else {
                audio.extend_from_slice(&b);
                parole += DUREE_BLOC;
                silence = if fort { 0.0 } else { silence + DUREE_BLOC };
                if silence >= silence_fin || parole >= duree_max {
                    break;
                }
            }
        }
        if !parle {
            if !deja_dit {
                log::info!("rien entendu : volume max {plus_fort:.0} (seuil {seuil:.0}), voix max {proba_max:.2}");
                self.i.emettre(EvenementEcoute::RienEntendu);
                return;
            }
            for v in &prefixe {
                audio.extend_from_slice(v);
            }
        }
        self.i.emettre(EvenementEcoute::FinParole);
        self.i.lancer_stt(audio);
    }
}

impl Moteur {
    /// Ta voix par-dessus celle de Jarvis (deja detectee par la boucle) : on enregistre jusqu'au silence, en
    /// envoyant des transcriptions partielles tant qu'il parle encore ; la transcription finale couvre TOUT l'enonce,
    /// depuis le premier mot (les 0,8 s gardees avant la voix comprises).
    fn enregistrer_dessus(&mut self, prefixe: Vec<Vec<i16>>) {
        let cfg = self.i.cfg.clone();
        let seuil = self.seuil_dessus();
        let silence_fin = cfg.silence_fin_ms as f32 / 1000.0;
        let duree_max = cfg.duree_max_ms as f32 / 1000.0;
        let serie = self.i.serie_partiel.fetch_add(1, SeqCst) + 1;
        let mut audio: Vec<i16> = prefixe.concat();
        self.i.emettre(EvenementEcoute::DebutParole);
        let (mut silence, mut parole) = (0.0f32, 0.24f32);
        let mut dernier_partiel = Instant::now() - PARTIEL_TOUTES;
        loop {
            if self.abandon() {
                self.i.serie_partiel.fetch_add(1, SeqCst);
                // DebutParole a pu faire baisser la voix de Jarvis : on previent que rien ne vient, il remet le volume
                self.i.emettre(EvenementEcoute::RienEntendu);
                return;
            }
            self.gerer_micro();
            let Some(b) = self.bloc(Duration::from_millis(100)) else { continue };
            let p = match self.vad.proba(&b) {
                Ok(p) => p,
                Err(e) => {
                    self.i.emettre(EvenementEcoute::Erreur(format!("VAD : {e}")));
                    self.i.serie_partiel.fetch_add(1, SeqCst);
                    return;
                }
            };
            let n = niveau(&b);
            let parle = self.i.parle.load(SeqCst);
            // tant que Jarvis parle, l'echo de ses enceintes ne doit pas prolonger l'enonce : meme exigence qu'au debut
            let fort = if parle { p >= 0.6 && n > seuil } else { p >= 0.35 && n > seuil * 0.5 };
            audio.extend_from_slice(&b);
            parole += DUREE_BLOC;
            silence = if fort { 0.0 } else { silence + DUREE_BLOC };
            if silence >= silence_fin || parole >= duree_max {
                break;
            }
            if parle && parole >= PARTIEL_DES_S && dernier_partiel.elapsed() >= PARTIEL_TOUTES && !self.i.partiel_en_cours.load(SeqCst) {
                dernier_partiel = Instant::now();
                self.i.lancer_partiel(audio.clone(), serie);
            }
        }
        self.i.serie_partiel.fetch_add(1, SeqCst); // plus de partiel apres la fin de l'enonce
        self.i.emettre(EvenementEcoute::FinParole);
        self.i.lancer_stt(audio);
    }
}

pub fn _inutile(_: &MutexGuard<'_, ()>) {}

#[cfg(test)]
mod tests_chargement {
    use super::*;

    #[test]
    fn erreurs_de_chargement_remontent_avec_leur_nom() {
        let faux = std::env::temp_dir().join("jarvis-modeles-inexistants");
        let e = charger_mot_cle_et_vad(&faux).err().expect("doit echouer");
        // les deux sont chargés en parallèle : les deux échecs sont rapportés, chacun nommé
        assert!(e.contains("mot-cle :") && e.contains("VAD :"), "{e}");
    }
}
