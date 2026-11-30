//! Test reel sans micro : voix de synthese Windows (System.Speech) injectee dans le pipeline.
//! Ignore si PowerShell, les modeles ou la DLL manquent.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::channel;
use std::sync::Once;
use std::time::Duration;
use voix_ecoute::{ConfigEcoute, Ecoute, EvenementEcoute};

fn racine() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn pret() -> bool {
    racine().join("runtime/onnxruntime.dll").is_file() && racine().join("modeles/parakeet/encoder-model.int8.onnx").is_file()
}

fn init() {
    static UNE_FOIS: Once = Once::new();
    UNE_FOIS.call_once(|| {
        let dll = racine().join("runtime").join("onnxruntime.dll");
        ort::init_from(dll.to_string_lossy().to_string()).commit().unwrap();
    });
}

fn config() -> ConfigEcoute {
    let mut c = ConfigEcoute::default();
    c.dossier_modeles = racine().join("modeles");
    c.sans_micro = true;
    c
}

/// Fabrique un WAV avec la synthese Windows ; `segments` = (voix, texte).
fn synthese(nom: &str, segments: &[(&str, &str)]) -> Option<PathBuf> {
    let dossier = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let fichier = dossier.join(nom);
    let mut script = String::from("Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $pb = New-Object System.Speech.Synthesis.PromptBuilder;");
    for (voix, texte) in segments {
        script += &format!("try {{ $pb.StartVoice('{voix}'); $pb.AppendText('{texte}'); $pb.EndVoice() }} catch {{ exit 3 }};");
    }
    script += &format!("$s.SetOutputToWaveFile('{}'); $s.Speak($pb); $s.SetOutputToNull()", fichier.display());
    let ok = Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script]).status().ok()?.success();
    (ok && fichier.is_file()).then_some(fichier)
}

#[test]
fn transcrit_une_phrase_francaise() {
    if !pret() {
        return;
    }
    let Some(wav) = synthese("phrase.wav", &[("Microsoft Hortense Desktop", "Bonjour, peux-tu me dire quelle heure il est et ouvrir le navigateur.")]) else { return };
    init();
    let e = Ecoute::demarrer(config(), |_| {}).unwrap();
    let t = e.transcrire_wav(&wav).unwrap().to_lowercase();
    println!("{t}");
    assert!(t.contains("bonjour") && t.contains("heure") && t.contains("navigateur"), "{t}");
}

#[test]
fn mot_cle_puis_transcription() {
    if !pret() {
        return;
    }
    let Some(wav) = synthese("hey.wav", &[("Microsoft David Desktop", "Hey Jarvis,"), ("Microsoft Hortense Desktop", "quelle heure est-il")]) else { return };
    init();
    let (tx, rx) = channel();
    let e = Ecoute::demarrer(config(), move |ev| {
        let _ = tx.send(ev);
    })
    .unwrap();
    e.injecter_wav(&wav).unwrap();
    let mut evenements = Vec::new();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(30)) {
        let fini = matches!(ev, EvenementEcoute::Transcription { .. } | EvenementEcoute::RienEntendu | EvenementEcoute::Erreur(_));
        evenements.push(ev);
        if fini {
            break;
        }
    }
    println!("{evenements:?}");
    assert!(matches!(evenements.first(), Some(EvenementEcoute::MotCle { .. })), "{evenements:?}");
    match evenements.last() {
        Some(EvenementEcoute::Transcription { texte, .. }) => {
            let t = texte.to_lowercase();
            assert!(t.contains("jarvis") && t.contains("heure"), "{texte}");
        }
        autre => panic!("pas de transcription : {autre:?}"),
    }
}

#[test]
fn micros_listables() {
    let _ = Ecoute::liste_micros();
    let _ = Path::new("");
}
