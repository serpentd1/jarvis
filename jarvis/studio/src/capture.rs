//! Capture du micro (cpal/WASAPI) en 16 kHz mono 16 bits, avec détection de fin de parole.
//!
//! Tout est bloquant et fait pour tourner dans un fil à part : l'interface ne l'attend jamais.
//! La logique (rééchantillonnage, détection de fin de parole) est séparée du micro pour être testée avec des signaux synthétiques.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const TAUX: u32 = 16_000;
/// Une trame d'analyse = 20 ms.
pub const TRAME: usize = 320;
const MS_PAR_TRAME: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fin {
    /// ~1,2 s de silence après la parole.
    Silence,
    /// Durée maximale atteinte.
    Max,
    /// Rien dit pendant le délai d'attente.
    RienEntendu,
    /// Arrêt demandé.
    Manuel,
}

#[derive(Clone, Debug)]
pub struct Params {
    /// Faux = pas de fin automatique (dictée : on s'arrête au clic).
    pub auto_fin: bool,
    pub max_ms: u32,
    pub silence_fin_ms: u32,
    pub attente_parole_ms: u32,
}

impl Params {
    pub fn api(max_secondes: u32) -> Params {
        Params { auto_fin: true, max_ms: max_secondes.clamp(1, 120) * 1000, silence_fin_ms: 1200, attente_parole_ms: 10_000 }
    }
    pub fn dictee() -> Params {
        Params { auto_fin: false, max_ms: 180_000, silence_fin_ms: 1200, attente_parole_ms: 10_000 }
    }
}

// ---------------------------------------------------------------------------------------------------- rééchantillonnage

/// Ramène un flux mono de `taux_entree` Hz à 16 kHz (moyenne pondérée sur chaque fenêtre : filtre simple, sans repli audible).
pub struct Reechantillonneur {
    ratio: f64,
    pos: f64,
    tampon: Vec<f32>,
}

impl Reechantillonneur {
    pub fn new(taux_entree: u32) -> Self {
        Reechantillonneur { ratio: taux_entree as f64 / TAUX as f64, pos: 0.0, tampon: Vec::new() }
    }

    pub fn pousser(&mut self, x: &[f32]) -> Vec<f32> {
        if (self.ratio - 1.0).abs() < 1e-9 {
            return x.to_vec();
        }
        self.tampon.extend_from_slice(x);
        let mut sortie = Vec::with_capacity((x.len() as f64 / self.ratio) as usize + 2);
        loop {
            let (a, b) = (self.pos, self.pos + self.ratio);
            if b > self.tampon.len() as f64 {
                break;
            }
            let (i0, i1) = (a.floor() as usize, (b.ceil() as usize).min(self.tampon.len()));
            let (mut s, mut w) = (0.0f64, 0.0f64);
            for i in i0..i1 {
                let poids = ((i + 1) as f64).min(b) - (i as f64).max(a);
                if poids > 0.0 {
                    s += self.tampon[i] as f64 * poids;
                    w += poids;
                }
            }
            sortie.push(if w > 0.0 { (s / w) as f32 } else { 0.0 });
            self.pos = b;
        }
        let jete = (self.pos.floor() as usize).min(self.tampon.len());
        self.tampon.drain(..jete);
        self.pos -= jete as f64;
        sortie
    }
}

// ---------------------------------------------------------------------------------------------------- fin de parole

pub fn rms(trame: &[i16]) -> f32 {
    if trame.is_empty() {
        return 0.0;
    }
    let s: f64 = trame.iter().map(|&x| (x as f64) * (x as f64)).sum();
    (s / trame.len() as f64).sqrt() as f32
}

/// Détecteur de fin de parole sur trames de 20 ms. Le seuil de voix suit le bruit ambiant : 3 fois le bruit mesuré,
/// jamais en dessous de 150 (RMS int16, comme l'écoute de Jarvis). Les 250 premières ms calibrent le bruit.
pub struct Detecteur {
    p: Params,
    trames: u32,
    calibrage: Vec<f32>,
    pub bruit: f32,
    voix_consecutive: u32,
    pub parole: bool,
    silence: u32,
}

const TRAMES_CALIBRAGE: u32 = 12;

impl Detecteur {
    pub fn new(p: Params) -> Self {
        Detecteur { p, trames: 0, calibrage: Vec::new(), bruit: 40.0, voix_consecutive: 0, parole: false, silence: 0 }
    }

    pub fn seuil(&self) -> f32 {
        (self.bruit * 3.0).max(150.0)
    }

    pub fn pousser(&mut self, trame: &[i16]) -> Option<Fin> {
        let r = rms(trame);
        self.trames += 1;
        let ecoule_ms = self.trames * MS_PAR_TRAME;
        if self.trames <= TRAMES_CALIBRAGE {
            self.calibrage.push(r);
            self.bruit = (self.calibrage.iter().sum::<f32>() / self.calibrage.len() as f32).max(5.0);
        } else if r > self.seuil() {
            self.voix_consecutive += 1;
            self.silence = 0;
            if self.voix_consecutive >= 5 {
                self.parole = true;
            }
        } else {
            self.voix_consecutive = 0;
            self.bruit = (self.bruit * 0.95 + r * 0.05).max(5.0);
            if self.parole {
                self.silence += 1;
            }
        }
        if ecoule_ms >= self.p.max_ms {
            return Some(Fin::Max);
        }
        if self.p.auto_fin {
            if self.parole && self.silence * MS_PAR_TRAME >= self.p.silence_fin_ms {
                return Some(Fin::Silence);
            }
            if !self.parole && ecoule_ms >= self.p.attente_parole_ms {
                return Some(Fin::RienEntendu);
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------------- collecteur

/// Reçoit des échantillons du micro (n'importe quel taux), garde le PCM 16 kHz et dit quand s'arrêter.
pub struct Collecteur {
    reech: Reechantillonneur,
    det: Detecteur,
    pub pcm: Vec<i16>,
    analyse: usize,
    pub niveau: f32,
    pub pic: i16,
}

impl Collecteur {
    pub fn new(taux_entree: u32, p: Params) -> Self {
        Collecteur { reech: Reechantillonneur::new(taux_entree), det: Detecteur::new(p), pcm: Vec::new(), analyse: 0, niveau: 0.0, pic: 0 }
    }

    pub fn parole_entendue(&self) -> bool {
        self.det.parole
    }

    pub fn pousser(&mut self, entree: &[f32]) -> Option<Fin> {
        let sortie = self.reech.pousser(entree);
        self.pcm.extend(sortie.iter().map(|&x| (x.clamp(-1.0, 1.0) * 32767.0) as i16));
        while self.pcm.len() >= self.analyse + TRAME {
            let trame = &self.pcm[self.analyse..self.analyse + TRAME];
            self.pic = self.pic.max(trame.iter().map(|x| x.saturating_abs()).max().unwrap_or(0));
            self.niveau = (rms(trame) / 3000.0).clamp(0.0, 1.0);
            let fin = self.det.pousser(trame);
            self.analyse += TRAME;
            if fin.is_some() {
                return fin;
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------------- WAV

pub fn octets_wav(pcm: &[i16]) -> Vec<u8> {
    let n = (pcm.len() * 2) as u32;
    let mut o = Vec::with_capacity(44 + n as usize);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes()); // PCM
    o.extend_from_slice(&1u16.to_le_bytes()); // mono
    o.extend_from_slice(&TAUX.to_le_bytes());
    o.extend_from_slice(&(TAUX * 2).to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&n.to_le_bytes());
    for s in pcm {
        o.extend_from_slice(&s.to_le_bytes());
    }
    o
}

/// Lit un WAV PCM 16 bits (mono ou stéréo, n'importe quel taux) et le ramène en 16 kHz mono (tests, synthèse vocale).
#[allow(dead_code)] // utilisé par les tests de transcription réelle
pub fn lire_wav_16k(octets: &[u8]) -> Result<Vec<i16>, String> {
    if octets.len() < 44 || &octets[..4] != b"RIFF" || &octets[8..12] != b"WAVE" {
        return Err("fichier WAV illisible".into());
    }
    let (mut pos, mut taux, mut canaux, mut bits) = (12usize, 0u32, 0u16, 0u16);
    while pos + 8 <= octets.len() {
        let id = &octets[pos..pos + 4];
        let taille = u32::from_le_bytes(octets[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let debut = pos + 8;
        if id == b"fmt " && debut + 16 <= octets.len() {
            canaux = u16::from_le_bytes(octets[debut + 2..debut + 4].try_into().unwrap());
            taux = u32::from_le_bytes(octets[debut + 4..debut + 8].try_into().unwrap());
            bits = u16::from_le_bytes(octets[debut + 14..debut + 16].try_into().unwrap());
        } else if id == b"data" {
            if bits != 16 || canaux == 0 || taux == 0 {
                return Err("WAV : seul le PCM 16 bits est pris en charge".into());
            }
            let fin = (debut + taille).min(octets.len());
            let echantillons: Vec<f32> = octets[debut..fin].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
            let mono: Vec<f32> = echantillons.chunks(canaux as usize).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
            let sortie = Reechantillonneur::new(taux).pousser(&mono);
            return Ok(sortie.iter().map(|&x| (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16).collect());
        }
        pos = debut + taille + (taille & 1);
    }
    Err("WAV sans données".into())
}

// ---------------------------------------------------------------------------------------------------- micro

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErreurMicro {
    Aucun,
    /// Bloqué par la confidentialité de Windows (accès refusé ou micro muet).
    Bloque,
    Autre(String),
    /// Le micro est déjà utilisé par une autre écoute de Studio.
    Occupe,
}

impl ErreurMicro {
    pub fn message(&self) -> String {
        match self {
            ErreurMicro::Aucun => "Aucun micro n'a été trouvé. Branche un micro ou choisis-en un dans les paramètres de son de Windows.".into(),
            ErreurMicro::Bloque => "Le micro est bloqué par Windows. Ouvre Paramètres > Confidentialité et sécurité > Microphone, et autorise les applications de bureau.".into(),
            ErreurMicro::Autre(e) => format!("Le micro ne répond pas : {e}"),
            ErreurMicro::Occupe => "Le micro est déjà utilisé par Studio (dictée ou écoute de l'île).".into(),
        }
    }
}

fn classer(e: &str) -> ErreurMicro {
    let m = e.to_lowercase();
    if m.contains("0x80070005") || m.contains("denied") || m.contains("accès") || m.contains("acces") || m.contains("access") {
        ErreurMicro::Bloque
    } else if m.contains("devicenotavailable") || m.contains("not available") || m.contains("no longer") {
        ErreurMicro::Aucun
    } else {
        ErreurMicro::Autre(e.to_string())
    }
}

static MICRO_PRIS: AtomicBool = AtomicBool::new(false);

/// Un seul enregistrement du micro à la fois dans Studio.
pub struct VerrouMicro;

impl VerrouMicro {
    pub fn prendre() -> Option<VerrouMicro> {
        MICRO_PRIS.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| VerrouMicro)
    }
}

impl Drop for VerrouMicro {
    fn drop(&mut self) {
        MICRO_PRIS.store(false, Ordering::SeqCst);
    }
}

pub struct Enregistrement {
    pub pcm: Vec<i16>,
    pub fin: Fin,
    pub parole: bool,
}

/// Enregistre le micro par défaut jusqu'à `arret`, la fin de parole ou `max_ms`. `niveau` reçoit le volume (0..1, bits f32).
pub fn enregistrer(p: &Params, arret: &AtomicBool, niveau: &AtomicU32) -> Result<Enregistrement, ErreurMicro> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let _verrou = VerrouMicro::prendre().ok_or(ErreurMicro::Occupe)?;
    let hote = cpal::default_host();
    let appareil = hote.default_input_device().ok_or(ErreurMicro::Aucun)?;
    let cfg = appareil.default_input_config().map_err(|e| classer(&e.to_string()))?;
    let (taux, canaux, format) = (cfg.sample_rate().0, cfg.channels() as usize, cfg.sample_format());
    let conf: cpal::StreamConfig = cfg.into();
    let (tx, rx) = channel::<Vec<f32>>();
    let erreur_flux: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let e2 = erreur_flux.clone();
    let err_fn = move |e: cpal::StreamError| {
        if let Ok(mut g) = e2.lock() {
            *g = Some(e.to_string());
        }
    };
    fn mono<T: Copy>(d: &[T], canaux: usize, f: impl Fn(T) -> f32) -> Vec<f32> {
        d.chunks(canaux.max(1)).map(|c| c.iter().map(|&x| f(x)).sum::<f32>() / c.len() as f32).collect()
    }
    let flux = match format {
        cpal::SampleFormat::F32 => appareil.build_input_stream(&conf, move |d: &[f32], _| drop(tx.send(mono(d, canaux, |x| x))), err_fn, None),
        cpal::SampleFormat::I16 => appareil.build_input_stream(&conf, move |d: &[i16], _| drop(tx.send(mono(d, canaux, |x| x as f32 / 32768.0))), err_fn, None),
        cpal::SampleFormat::U16 => appareil.build_input_stream(&conf, move |d: &[u16], _| drop(tx.send(mono(d, canaux, |x| (x as f32 - 32768.0) / 32768.0))), err_fn, None),
        autre => return Err(ErreurMicro::Autre(format!("format audio non pris en charge ({autre:?})"))),
    }
    .map_err(|e| classer(&e.to_string()))?;
    flux.play().map_err(|e| classer(&e.to_string()))?;

    let mut col = Collecteur::new(taux, p.clone());
    let debut = Instant::now();
    let mut fin = Fin::Manuel;
    loop {
        if arret.load(Ordering::SeqCst) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(bloc) => {
                let f = col.pousser(&bloc);
                niveau.store(col.niveau.to_bits(), Ordering::Relaxed);
                if let Some(f) = f {
                    fin = f;
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if col.pcm.is_empty() && debut.elapsed() > Duration::from_secs(3) {
                    return Err(ErreurMicro::Autre("aucun son n'arrive du micro (est-il débranché ou désactivé ?)".to_string()));
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(e) = erreur_flux.lock().ok().and_then(|g| g.clone()) {
            return Err(classer(&e));
        }
    }
    drop(flux);
    niveau.store(0f32.to_bits(), Ordering::Relaxed);
    // silence numérique total pendant plus d'une seconde : Windows fournit des zéros quand la confidentialité bloque le micro
    if col.pcm.len() >= TAUX as usize && col.pic == 0 {
        return Err(ErreurMicro::Bloque);
    }
    let parole = col.parole_entendue();
    Ok(Enregistrement { pcm: col.pcm, fin, parole })
}

// ---------------------------------------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn silence(ms: u32, bruit: f32, graine: &mut u32) -> Vec<f32> {
        (0..(ms * 48)).map(|_| {
            *graine = graine.wrapping_mul(1664525).wrapping_add(1013904223);
            ((*graine >> 8) as f32 / 8_388_608.0 - 1.0) * bruit
        }).collect()
    }

    fn parole(ms: u32, amp: f32) -> Vec<f32> {
        (0..(ms * 48)).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0).sin() * amp).collect()
    }

    /// Pousse le signal par blocs de 10 ms à 48 kHz ; renvoie la fin et la position (ms) où elle a été décidée.
    fn jouer(col: &mut Collecteur, signal: &[f32]) -> Option<(Fin, u32)> {
        for (k, bloc) in signal.chunks(480).enumerate() {
            if let Some(f) = col.pousser(bloc) {
                return Some((f, (k as u32 + 1) * 10));
            }
        }
        None
    }

    #[test]
    fn silence_parole_silence_termine_apres_1_2_s() {
        let mut g = 1;
        let mut col = Collecteur::new(48_000, Params::api(30));
        let mut s = silence(1000, 0.001, &mut g);
        s.extend(parole(1500, 0.15));
        s.extend(silence(3000, 0.001, &mut g));
        let (fin, quand) = jouer(&mut col, &s).expect("la fin de parole doit être détectée");
        assert_eq!(fin, Fin::Silence);
        // la parole finit à 2500 ms ; fin attendue entre 1,2 s et 1,35 s plus tard
        assert!((3700..=3860).contains(&quand), "fin à {quand} ms");
        assert!(col.parole_entendue());
        assert!((col.pcm.len() as i64 - (quand as i64 * 16)).abs() < 700, "PCM 16 kHz de la bonne longueur : {}", col.pcm.len());
    }

    #[test]
    fn le_seuil_suit_le_bruit() {
        // bruit de fond fort (≈ 600 en RMS) : il ne doit jamais compter comme de la parole
        let mut g = 7;
        let mut col = Collecteur::new(48_000, Params::api(30));
        let bruit = silence(12_000, 0.032, &mut g);
        let r = jouer(&mut col, &bruit);
        assert_eq!(r.map(|x| x.0), Some(Fin::RienEntendu));
        assert!(!col.parole_entendue());
        // la même parole au-dessus de ce bruit est bien entendue
        let mut col = Collecteur::new(48_000, Params::api(30));
        let mut s = silence(1000, 0.032, &mut g);
        let mut voix = parole(1500, 0.4);
        for (v, b) in voix.iter_mut().zip(silence(1500, 0.032, &mut g)) {
            *v += b;
        }
        s.extend(voix);
        s.extend(silence(3000, 0.032, &mut g));
        assert_eq!(jouer(&mut col, &s).map(|x| x.0), Some(Fin::Silence));
    }

    #[test]
    fn rien_entendu_et_duree_max() {
        let mut g = 3;
        let mut col = Collecteur::new(48_000, Params::api(30));
        assert_eq!(jouer(&mut col, &silence(12_000, 0.001, &mut g)).map(|x| x.0), Some(Fin::RienEntendu));
        let mut col = Collecteur::new(48_000, Params::api(2));
        assert_eq!(jouer(&mut col, &parole(5000, 0.15)).map(|x| x.0), Some(Fin::Max));
    }

    #[test]
    fn dictee_sans_fin_automatique() {
        let mut g = 5;
        let mut col = Collecteur::new(16_000, Params::dictee());
        let mut s = parole(1000, 0.15);
        s.extend(silence(5000, 0.001, &mut g));
        // à 16 kHz : on réutilise le signal 48 kHz en le sous-échantillonnant par 3 pour ce test
        let s16: Vec<f32> = s.iter().step_by(3).copied().collect();
        assert!(jouer(&mut col, &s16).is_none());
    }

    #[test]
    fn reechantillonnage_conserve_la_duree() {
        let mut r = Reechantillonneur::new(44_100);
        let x = vec![0.1f32; 44_100];
        let y = r.pousser(&x);
        assert!((y.len() as i32 - 16_000).abs() <= 2, "{}", y.len());
        assert!(y.iter().all(|v| (v - 0.1).abs() < 1e-4));
    }

    #[test]
    fn wav_aller_retour() {
        let pcm: Vec<i16> = (0..1600).map(|i| (i * 7 % 2000) as i16).collect();
        let w = octets_wav(&pcm);
        assert_eq!(lire_wav_16k(&w).unwrap(), pcm);
    }
}
