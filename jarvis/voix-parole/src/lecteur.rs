//! Lecture sur les haut-parleurs (cpal). Le flux de sortie n'existe que pendant la lecture.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};

use crate::reech::Reechantillonneur;

pub const FREQ_REFERENCE: u32 = 16000;
/// Le flux reste ouvert ce temps apres la fin du son (evite d'ouvrir/fermer entre deux phrases).
const MAINTIEN: Duration = Duration::from_millis(1200);

pub type RappelReference = Arc<dyn Fn(&[f32]) + Send + Sync>;

pub enum Msg {
    /// Ouvre le flux a l'avance (la carte son met ~50 ms a repondre).
    Ouvrir,
    Audio { gen: u64, rate: u32, data: Vec<f32> },
    /// Quand tout ce qui precede est joue, on previent avec `id`.
    Marque { gen: u64, id: u64 },
    Sortie(Option<String>),
    Reference(Option<RappelReference>),
    Arret,
}

pub enum Evt {
    Marque(u64),
    Erreur(String),
}

struct Tampon {
    file: VecDeque<f32>,
    ecrits: u64,
    lus: u64,
}

pub struct Partage {
    tampon: Mutex<Tampon>,
    pub generation: AtomicU64,
    ref_active: AtomicBool,
    ref_file: Mutex<Vec<f32>>,
    pub latence_ms: AtomicU32,
    pub freq_peripherique: AtomicU32,
    /// Gain cible applique a la sortie, en direct (f32 en bits ; 1,0 = normal).
    gain_cible: AtomicU32,
}

/// Duree de la rampe du gain (evite le clic d'un changement de volume brutal).
const RAMPE_GAIN_S: f32 = 0.05;

/// Un pas de rampe : rapproche `courant` de `cible` de `pas` au plus.
pub fn pas_de_gain(courant: f32, cible: f32, pas: f32) -> f32 {
    if (cible - courant).abs() <= pas {
        cible
    } else if cible > courant {
        courant + pas
    } else {
        courant - pas
    }
}

impl Partage {
    /// Coupe net : vide tout ce qui n'est pas encore sorti.
    pub fn vider(&self) {
        let mut t = self.tampon.lock().unwrap();
        t.lus = t.ecrits;
        t.file.clear();
    }

    /// Volume relatif voulu pour ce qui sort des haut-parleurs (borne a 0..1).
    pub fn regler_gain(&self, facteur: f32) {
        let f = if facteur.is_finite() { facteur.clamp(0.0, 1.0) } else { 1.0 };
        self.gain_cible.store(f.to_bits(), Ordering::Relaxed);
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain_cible.load(Ordering::Relaxed))
    }

    pub fn reste(&self) -> usize {
        self.tampon.lock().unwrap().file.len()
    }
}

pub struct Lecteur {
    tx: Sender<Msg>,
    pub partage: Arc<Partage>,
    fil: Option<JoinHandle<()>>,
}

pub fn liste_sorties() -> Vec<String> {
    let hote = cpal::default_host();
    match hote.output_devices() {
        Ok(d) => d.filter_map(|x| x.name().ok()).collect(),
        Err(e) => {
            log::warn!("liste des haut-parleurs illisible : {e}");
            Vec::new()
        }
    }
}

impl Lecteur {
    pub fn new(sortie: Option<String>, evt: Arc<dyn Fn(Evt) + Send + Sync>) -> Self {
        let partage = Arc::new(Partage {
            tampon: Mutex::new(Tampon { file: VecDeque::new(), ecrits: 0, lus: 0 }),
            generation: AtomicU64::new(0),
            ref_active: AtomicBool::new(false),
            ref_file: Mutex::new(Vec::new()),
            latence_ms: AtomicU32::new(0),
            freq_peripherique: AtomicU32::new(0),
            gain_cible: AtomicU32::new(1.0f32.to_bits()),
        });
        let (tx, rx) = mpsc::channel();
        let p = partage.clone();
        let fil = std::thread::Builder::new()
            .name("parole-lecteur".into())
            .spawn(move || boucle(rx, p, sortie, evt))
            .expect("fil lecteur");
        Lecteur { tx, partage, fil: Some(fil) }
    }

    pub fn envoyer(&self, m: Msg) {
        // le fil du lecteur est parti (plantage de la sortie audio) : la parole est perdue, on le dit
        if self.tx.send(m).is_err() {
            log::warn!("lecteur audio arrete : un ordre de parole est perdu");
        }
    }
}

impl Drop for Lecteur {
    fn drop(&mut self) {
        // a l'arret, le fil peut deja etre termine : un envoi sans destinataire est normal
        let _ = self.tx.send(Msg::Arret);
        if let Some(f) = self.fil.take() {
            if f.join().is_err() {
                log::warn!("le fil du lecteur audio avait plante");
            }
        }
    }
}

struct Ouvert {
    _flux: Stream,
    freq: u32,
    nom: String,
}

fn choisir_peripherique(nom: &Option<String>) -> Option<cpal::Device> {
    let hote = cpal::default_host();
    if let Some(n) = nom.as_ref().filter(|n| !n.trim().is_empty()) {
        let n = n.to_lowercase();
        if let Ok(it) = hote.output_devices() {
            for d in it {
                if d.name().map(|x| x.to_lowercase().contains(&n)).unwrap_or(false) {
                    return Some(d);
                }
            }
        }
        log::warn!("sortie audio « {n} » introuvable : sortie Windows par defaut");
    }
    hote.default_output_device()
}

fn ouvrir(nom: &Option<String>, p: &Arc<Partage>) -> Result<Ouvert, String> {
    let d = choisir_peripherique(nom).ok_or("aucun haut-parleur")?;
    let nom_p = d.name().unwrap_or_default();
    let cfg = d.default_output_config().map_err(|e| format!("configuration de sortie : {e}"))?;
    let freq = cfg.sample_rate().0;
    let canaux = cfg.channels() as usize;
    let format = cfg.sample_format();
    let config = cfg.config();
    let flux = match format {
        SampleFormat::F32 => construire::<f32>(&d, &config, canaux, p),
        SampleFormat::I16 => construire::<i16>(&d, &config, canaux, p),
        SampleFormat::U16 => construire::<u16>(&d, &config, canaux, p),
        SampleFormat::I32 => construire::<i32>(&d, &config, canaux, p),
        f => Err(format!("format de sortie non gere : {f:?}")),
    }?;
    flux.play().map_err(|e| format!("lecture : {e}"))?;
    p.freq_peripherique.store(freq, Ordering::Relaxed);
    log::debug!("sortie audio ouverte : {nom_p} ({freq} Hz, {canaux} canaux, {format:?})");
    Ok(Ouvert { _flux: flux, freq, nom: nom_p })
}

fn construire<T>(d: &cpal::Device, config: &cpal::StreamConfig, canaux: usize, p: &Arc<Partage>) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let p = p.clone();
    let silence = T::from_sample(0.0f32);
    let pas = 1.0 / (RAMPE_GAIN_S * config.sample_rate.0 as f32).max(1.0);
    let mut gain = p.gain();
    d.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            if let Some(l) = ts.playback.duration_since(&ts.callback) {
                p.latence_ms.store(l.as_millis().min(5000) as u32, Ordering::Relaxed);
            }
            let ref_on = p.ref_active.load(Ordering::Relaxed);
            let mut t = p.tampon.lock().unwrap();
            let mut copie: Vec<f32> = Vec::new();
            let cible = p.gain();
            for trame in data.chunks_mut(canaux) {
                let v = t.file.pop_front();
                if v.is_some() {
                    t.lus += 1;
                }
                gain = pas_de_gain(gain, cible, pas);
                // le gain est applique AVANT la copie de reference : l'anti-echo recoit ce qui sort vraiment
                let v = v.unwrap_or(0.0) * gain;
                let s = T::from_sample(v.clamp(-1.0, 1.0));
                for c in trame.iter_mut() {
                    *c = s;
                }
                if ref_on {
                    copie.push(v);
                }
            }
            drop(t);
            if ref_on {
                if let Ok(mut r) = p.ref_file.try_lock() {
                    r.extend_from_slice(&copie);
                }
            }
            let _ = silence;
        },
        |e| log::warn!("erreur du flux audio : {e}"),
        None,
    )
    .map_err(|e| format!("ouverture de la sortie : {e}"))
}

fn boucle(rx: Receiver<Msg>, p: Arc<Partage>, mut sortie: Option<String>, evt: Arc<dyn Fn(Evt) + Send + Sync>) {
    let mut flux: Option<Ouvert> = None;
    let mut marques: VecDeque<(u64, u64)> = VecDeque::new(); // (position, id)
    let mut reech: Option<(u32, Reechantillonneur)> = None;
    let mut reference: Option<RappelReference> = None;
    let mut reech_ref: Option<(u32, Reechantillonneur)> = None;
    let mut inactif_depuis = Instant::now();
    let mut dernier_echec: Option<Instant> = None;

    loop {
        let attente = if flux.is_some() { Duration::from_millis(15) } else { Duration::from_secs(3600) };
        match rx.recv_timeout(attente) {
            Ok(Msg::Arret) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Sortie(n)) => {
                sortie = n;
                flux = None; // sera rouvert sur la nouvelle sortie
                reech = None;
            }
            Ok(Msg::Reference(r)) => {
                p.ref_active.store(r.is_some(), Ordering::Relaxed);
                p.ref_file.lock().unwrap().clear();
                reference = r;
                reech_ref = None;
            }
            Ok(Msg::Ouvrir) => {
                inactif_depuis = Instant::now();
                assurer(&mut flux, &sortie, &p, &evt, &mut dernier_echec);
            }
            Ok(Msg::Audio { gen, rate, data }) => {
                if gen != p.generation.load(Ordering::SeqCst) {
                    continue;
                }
                if !assurer(&mut flux, &sortie, &p, &evt, &mut dernier_echec) {
                    continue;
                }
                let freq = flux.as_ref().map(|f| f.freq).unwrap_or(48000);
                if reech.as_ref().map(|(r, _)| *r != rate).unwrap_or(true) {
                    reech = Some((rate, Reechantillonneur::new(rate, freq)));
                }
                let mut sortie_pcm = Vec::with_capacity(data.len() * 2);
                reech.as_mut().unwrap().1.traiter(&data, &mut sortie_pcm);
                if gen != p.generation.load(Ordering::SeqCst) {
                    continue;
                }
                let mut t = p.tampon.lock().unwrap();
                t.ecrits += sortie_pcm.len() as u64;
                t.file.extend(sortie_pcm);
                inactif_depuis = Instant::now();
            }
            Ok(Msg::Marque { gen, id }) => {
                if gen != p.generation.load(Ordering::SeqCst) {
                    continue;
                }
                let pos = p.tampon.lock().unwrap().ecrits;
                marques.push_back((pos, id));
                reech = None; // la phrase suivante repart d'un etat propre
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        // marques atteintes (ou periees apres un stop)
        {
            let t = p.tampon.lock().unwrap();
            let lus = t.lus;
            drop(t);
            while let Some(&(pos, id)) = marques.front() {
                if lus >= pos {
                    marques.pop_front();
                    inactif_depuis = Instant::now();
                    evt(Evt::Marque(id));
                } else {
                    break;
                }
            }
        }
        // anti-echo : le signal reellement joue, en 16 kHz
        if let (Some(f), Some(ouvert)) = (&reference, &flux) {
            let brut: Vec<f32> = std::mem::take(&mut *p.ref_file.lock().unwrap());
            if !brut.is_empty() {
                if reech_ref.as_ref().map(|(r, _)| *r != ouvert.freq).unwrap_or(true) {
                    reech_ref = Some((ouvert.freq, Reechantillonneur::new(ouvert.freq, FREQ_REFERENCE)));
                }
                let mut o = Vec::new();
                reech_ref.as_mut().unwrap().1.traiter(&brut, &mut o);
                if !o.is_empty() {
                    f(&o);
                }
            }
        }
        // fermeture du flux quand il n'y a plus rien a jouer
        if flux.is_some() {
            let vide = p.reste() == 0 && marques.is_empty();
            if !vide {
                inactif_depuis = Instant::now();
            } else if inactif_depuis.elapsed() > MAINTIEN {
                if let Some(o) = flux.take() {
                    log::debug!("sortie audio fermee ({})", o.nom);
                }
                reech = None;
            }
        }
    }
}

fn assurer(
    flux: &mut Option<Ouvert>,
    sortie: &Option<String>,
    p: &Arc<Partage>,
    evt: &Arc<dyn Fn(Evt) + Send + Sync>,
    dernier_echec: &mut Option<Instant>,
) -> bool {
    if flux.is_some() {
        return true;
    }
    if let Some(t) = dernier_echec {
        if t.elapsed() < Duration::from_secs(3) {
            return false;
        }
    }
    match ouvrir(sortie, p) {
        Ok(o) => {
            *flux = Some(o);
            *dernier_echec = None;
            true
        }
        Err(e) => {
            *dernier_echec = Some(Instant::now());
            evt(Evt::Erreur(e));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_rampe_de_gain_est_douce_et_arrive_a_la_cible() {
        let pas = 1.0 / (RAMPE_GAIN_S * 48000.0);
        let (mut g, mut n) = (1.0f32, 0);
        while g != 0.3 {
            let suivant = pas_de_gain(g, 0.3, pas);
            assert!((suivant - g).abs() <= pas + f32::EPSILON, "saut trop brusque");
            g = suivant;
            n += 1;
            assert!(n < 5000, "n'arrive jamais");
        }
        assert!(n > 1000, "rampe trop courte : {n} echantillons"); // ~50 ms a 48 kHz
        assert_eq!(pas_de_gain(0.3, 0.3, pas), 0.3);
        assert!(pas_de_gain(0.3, 1.0, pas) > 0.3);
    }
}
