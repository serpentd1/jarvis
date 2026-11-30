//! Injecte un WAV dans le pipeline (sans micro) et affiche les evenements :
//! `injecter fichier.wav [secondes_d_attente]`. Mesure aussi la RAM aux differentes etapes.
#[path = "commun/mod.rs"]
mod commun;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use voix_ecoute::{Ecoute, EvenementEcoute};

fn main() {
    let chemin = std::env::args().nth(1).expect("usage : injecter <fichier.wav>");
    commun::init_ort();
    let mut cfg = commun::config();
    cfg.sans_micro = true;
    let (tx, rx) = channel();
    let debut = Instant::now();
    let tx2 = tx.clone();
    let ecoute = Ecoute::demarrer(cfg, move |ev| {
        println!("[{:>6} ms] {ev:?}", debut.elapsed().as_millis());
        let _ = tx2.send(ev);
    })
    .unwrap();
    println!("RAM au repos (mot-cle + VAD) : {:.0} Mo", commun::ram_mo());
    ecoute.injecter_wav(std::path::Path::new(&chemin)).unwrap();
    let fin = Instant::now() + Duration::from_secs(60);
    while Instant::now() < fin {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(EvenementEcoute::Transcription { .. }) | Ok(EvenementEcoute::RienEntendu) | Ok(EvenementEcoute::Erreur(_)) => break,
            _ => {}
        }
    }
    println!("RAM apres transcription : {:.0} Mo (STT charge : {})", commun::ram_mo(), ecoute.stt_charge());
}
