//! Transcrit un fichier WAV : `cargo run --release --example transcrire -- fichier.wav`
#[path = "commun/mod.rs"]
mod commun;
use std::time::Instant;
use voix_ecoute::Ecoute;

fn main() {
    let Some(chemin) = std::env::args().nth(1) else {
        eprintln!("usage : transcrire <fichier.wav>");
        std::process::exit(2);
    };
    commun::init_ort();
    let mut cfg = commun::config();
    cfg.sans_micro = true;
    let ecoute = Ecoute::demarrer(cfg, |_| {}).expect("demarrage");
    let t = Instant::now();
    match ecoute.transcrire_wav(std::path::Path::new(&chemin)) {
        Ok(texte) => println!("{texte}\n({} ms, RAM privee {:.0} Mo)", t.elapsed().as_millis(), commun::ram_mo()),
        Err(e) => {
            eprintln!("erreur : {e}");
            std::process::exit(1);
        }
    }
}
