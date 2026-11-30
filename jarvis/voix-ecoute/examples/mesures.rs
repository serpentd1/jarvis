//! Mesures : RAM au repos, avec STT charge, apres dechargement ; temps de chargement et de transcription.
//! `mesures fichier.wav`
#[path = "commun/mod.rs"]
mod commun;
use std::time::Instant;
use voix_ecoute::Ecoute;

fn main() {
    let chemin = std::env::args().nth(1).expect("usage : mesures <fichier.wav>");
    commun::init_ort();
    println!("RAM avant demarrage : {:.0} Mo", commun::ram_mo());
    let mut cfg = commun::config();
    cfg.sans_micro = true;
    let e = Ecoute::demarrer(cfg, |_| {}).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));
    println!("RAM repos (mot-cle + VAD) : {:.0} Mo", commun::ram_mo());
    let ms = e.charger_stt().unwrap();
    println!("Chargement STT : {ms} ms ; RAM STT charge : {:.0} Mo", commun::ram_mo());
    let p = std::path::Path::new(&chemin);
    for n in 1..=3 {
        let t = Instant::now();
        let texte = e.transcrire_wav(p).unwrap();
        println!("Transcription {n} : {} ms ; RAM {:.0} Mo ; « {texte} »", t.elapsed().as_millis(), commun::ram_mo());
    }
    e.decharger_stt();
    std::thread::sleep(std::time::Duration::from_secs(1));
    println!("RAM apres dechargement : {:.0} Mo", commun::ram_mo());
}
