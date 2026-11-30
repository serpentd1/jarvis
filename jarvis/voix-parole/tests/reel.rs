//! Tests « reels » : vrais modeles et vrai reseau. Les moteurs absents (fichiers manquants, pas d'Internet) sont
//! signales et ignores, pour que `cargo test` passe aussi sur une machine sans modeles.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Once;
use std::time::{Duration, Instant};

use voix_parole::{ConfigParole, EvenementParole, Parole};

fn jarvis() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn init_ort() -> bool {
    static UNE_FOIS: Once = Once::new();
    UNE_FOIS.call_once(|| {
        let dll = jarvis().join("runtime").join("onnxruntime.dll");
        if dll.is_file() {
            let _ = ort::init_from(dll.to_string_lossy().to_string()).commit();
        }
    });
    jarvis().join("runtime").join("onnxruntime.dll").is_file()
}

fn cfg(moteur: &str, voix: &str) -> ConfigParole {
    ConfigParole { dossier_modeles: jarvis().join("modeles"), moteur: moteur.into(), voix: voix.into(), ..Default::default() }
}

fn tmp(nom: &str) -> PathBuf {
    let d = std::env::temp_dir().join("voix-parole-tests");
    std::fs::create_dir_all(&d).unwrap();
    d.join(nom)
}

/// Verifie l'en-tete RIFF/WAVE PCM 16 bits mono et renvoie (frequence, duree en secondes, pic).
fn verifier_wav(p: &Path) -> (u32, f32, i16) {
    let b = std::fs::read(p).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..16], b"WAVEfmt ");
    assert_eq!(u16::from_le_bytes([b[20], b[21]]), 1, "PCM");
    assert_eq!(u16::from_le_bytes([b[22], b[23]]), 1, "mono");
    let freq = u32::from_le_bytes([b[24], b[25], b[26], b[27]]);
    assert_eq!(u16::from_le_bytes([b[34], b[35]]), 16);
    assert_eq!(&b[36..40], b"data");
    let n = u32::from_le_bytes([b[40], b[41], b[42], b[43]]) as usize;
    assert_eq!(b.len(), 44 + n);
    let pic = b[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]).saturating_abs()).max().unwrap();
    (freq, (n / 2) as f32 / freq as f32, pic)
}

const TEXTE: &str = "Bonjour, je suis Jarvis. Comment puis-je vous aider aujourd'hui ?";

#[test]
fn wav_piper() {
    if !init_ort() || !jarvis().join("modeles/piper/fr_FR-siwis-medium.onnx").is_file() {
        eprintln!("PIPER IGNORE : modele ou runtime absent");
        return;
    }
    let p = Parole::demarrer(cfg("piper", "siwis"), |_| {}).unwrap();
    let f = tmp("piper.wav");
    p.synthetiser_wav(TEXTE, &f).unwrap();
    let (freq, duree, pic) = verifier_wav(&f);
    assert_eq!(freq, 22050);
    assert!((2.5..6.0).contains(&duree), "duree {duree}");
    assert!(pic > 2000, "pic {pic}");
}

#[test]
fn wav_kokoro() {
    if !init_ort() || !jarvis().join("modeles/kokoro/kokoro-v1.0.onnx").is_file() {
        eprintln!("KOKORO IGNORE : modele ou runtime absent");
        return;
    }
    let p = Parole::demarrer(cfg("kokoro", "ff_siwis"), |_| {}).unwrap();
    let f = tmp("kokoro.wav");
    p.synthetiser_wav(TEXTE, &f).unwrap();
    let (freq, duree, pic) = verifier_wav(&f);
    assert_eq!(freq, 24000);
    assert!((2.5..6.0).contains(&duree), "duree {duree}");
    assert!(pic > 2000, "pic {pic}");
}

#[test]
fn wav_edge() {
    let mut c = cfg("edge", "denise");
    c.repli_hors_ligne = false;
    let p = Parole::demarrer(c, |_| {}).unwrap();
    let f = tmp("edge.wav");
    match p.synthetiser_wav(TEXTE, &f) {
        Ok(()) => {
            let (freq, duree, pic) = verifier_wav(&f);
            assert_eq!(freq, 24000);
            assert!((2.5..8.0).contains(&duree), "duree {duree}");
            assert!(pic > 2000, "pic {pic}");
        }
        Err(e) => eprintln!("EDGE IGNORE (pas d'Internet ?) : {e}"),
    }
}

#[test]
fn repli_hors_ligne_quand_edge_echoue() {
    // Une voix Edge impossible : le service refuse ; la phrase doit etre dite par Piper.
    if !init_ort() || !jarvis().join("modeles/piper/fr_FR-siwis-medium.onnx").is_file() {
        return;
    }
    let p = Parole::demarrer(cfg("edge", "xx-XX-InexistanteNeural"), |_| {}).unwrap();
    let f = tmp("repli.wav");
    p.synthetiser_wav("Ceci est une phrase de secours.", &f).unwrap();
    let (freq, duree, _) = verifier_wav(&f);
    assert!(freq == 22050 || freq == 24000);
    assert!(duree > 1.0);
}

#[test]
fn stop_coupe_net_et_vide_la_file() {
    if !init_ort() || !jarvis().join("modeles/piper/fr_FR-siwis-medium.onnx").is_file() {
        eprintln!("STOP IGNORE : Piper absent");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let p = Parole::demarrer(cfg("piper", "siwis"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    assert!(!p.parle());
    p.dire("Ceci est une tres longue phrase pour verifier que la parole peut etre coupee net. Et en voici une seconde, puis une troisieme encore plus longue que les deux autres reunies.");
    p.dire("Et un deuxieme texte qui ne doit jamais etre dit.");
    assert!(p.parle());
    // on attend le debut (ou une erreur de sortie audio sur une machine sans haut-parleur)
    let t0 = Instant::now();
    let mut debut = false;
    while t0.elapsed() < Duration::from_secs(20) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(EvenementParole::Debut) => {
                debut = true;
                break;
            }
            Ok(EvenementParole::Erreur(e)) => eprintln!("erreur : {e}"),
            _ => {}
        }
    }
    if !debut {
        eprintln!("STOP IGNORE : pas de sortie audio");
        p.stop();
        return;
    }
    let t = Instant::now();
    p.stop();
    assert!(t.elapsed() < Duration::from_millis(50), "stop() trop lent : {:?}", t.elapsed());
    assert!(!p.parle());
    let mut interrompu = false;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(2) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(EvenementParole::Interrompu) => interrompu = true,
            Ok(EvenementParole::Fin) => panic!("Fin recu apres stop()"),
            Ok(EvenementParole::Debut) => panic!("la file n'a pas ete videe"),
            _ => {}
        }
    }
    assert!(interrompu, "pas d'evenement Interrompu");
    assert!(!p.parle());
}

#[test]
fn voix_et_sorties() {
    let p = Parole::demarrer(cfg("edge", "denise"), |_| {}).unwrap();
    let v = p.voix_disponibles();
    assert!(v.iter().any(|(m, n)| m == "edge" && n == "denise"));
    let _ = Parole::liste_sorties();
    p.reconfigurer(cfg("piper", "siwis"));
}
