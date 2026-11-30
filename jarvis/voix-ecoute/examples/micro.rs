//! Ecoute le micro et affiche les evenements. Dire « Hey Jarvis » puis une phrase. Ctrl+C pour quitter.
//! Option : `micro <morceau du nom du micro>` ; `micro --liste` affiche les micros.
#[path = "commun/mod.rs"]
mod commun;
use voix_ecoute::{Ecoute, EvenementEcoute};

fn main() {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--liste") {
        for m in Ecoute::liste_micros() {
            println!("{m}");
        }
        return;
    }
    commun::init_ort();
    let mut cfg = commun::config();
    cfg.micro = arg;
    let ecoute = Ecoute::demarrer(cfg, |ev| match ev {
        EvenementEcoute::Transcription { texte, audio_ms, calcul_ms } => println!("TRANSCRIPTION : « {texte} » ({audio_ms} ms d'audio, {calcul_ms} ms de calcul)"),
        autre => println!("{autre:?}"),
    })
    .expect("demarrage");
    println!("Micros : {:?}", Ecoute::liste_micros());
    println!("A l'ecoute (RAM privee {:.0} Mo). Dis « Hey Jarvis ».", commun::ram_mo());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(10));
        println!("[RAM privee {:.0} Mo, STT charge : {}]", commun::ram_mo(), ecoute.stt_charge());
    }
}
