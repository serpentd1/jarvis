//! Mesure du temps de demarrage : ecoute (mot-cle + VAD + STT) et voix locale, prets.
//! `cargo run --release --features reels --example demarrage [voix]`   (JARVIS_CHARGEMENT_SEQUENTIEL=1 : l'ancien ordre)
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let voix = std::env::args().nth(1).unwrap_or_else(|| "siwis_hd".into());
    let jarvis = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let dll = jarvis.join("runtime").join("onnxruntime.dll");
    ort::init_from(dll.to_string_lossy().to_string()).commit().expect("ONNX Runtime");
    let sequentiel = std::env::var("JARVIS_CHARGEMENT_SEQUENTIEL").is_ok_and(|v| v == "1");

    let mut ce = voix_ecoute::ConfigEcoute::default();
    ce.dossier_modeles = jarvis.join("modeles");
    ce.sans_micro = true;
    let mut cp = voix_parole::ConfigParole::default();
    cp.dossier_modeles = jarvis.join("modeles");
    cp.voix = voix.clone();

    let t0 = Instant::now();
    let ouvrir_o = || {
        let e = voix_ecoute::Ecoute::demarrer(ce.clone(), |ev| {
            if let voix_ecoute::EvenementEcoute::Erreur(m) = ev {
                eprintln!("ERREUR ecoute : {m}");
            }
        })
        .expect("ecoute");
        println!("  mot-cle + VAD prets apres {} ms", t0.elapsed().as_millis());
        e
    };
    let ouvrir_b = || {
        voix_parole::Parole::demarrer(cp.clone(), |ev| {
            if let voix_parole::EvenementParole::Erreur(m) = ev {
                eprintln!("ERREUR voix : {m}");
            }
        })
        .expect("voix")
    };
    let (ecoute, parole) = if sequentiel {
        (ouvrir_o(), ouvrir_b())
    } else {
        std::thread::scope(|s| {
            let h = s.spawn(ouvrir_b);
            (ouvrir_o(), h.join().unwrap())
        })
    };
    let voix_prete = parole.precharger();
    // « pret » = le STT est charge (charger_stt attend le chargement en cours, ou le fait s'il n'a pas commence)
    ecoute.charger_stt().expect("stt");
    println!("  STT pret apres {} ms", t0.elapsed().as_millis());
    if let Some(h) = voix_prete {
        h.join().unwrap();
    }
    println!("{} : TOUT PRET en {} ms ({voix})", if sequentiel { "sequentiel" } else { "parallele  " }, t0.elapsed().as_millis());
}
