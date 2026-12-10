//! Transcription locale : réutilise le moteur Rust de Jarvis (crate `voix-ecoute`, Parakeet TDT v3 via ONNX Runtime)
//! avec les modèles DÉJÀ installés dans le dossier de Jarvis. Rien n'est jamais téléchargé ici.
//!
//! Parakeet v3 est multilingue et détecte la langue tout seul : le français de la configuration de Jarvis marche sans réglage.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use voix_ecoute::{ConfigEcoute, Ecoute};

const MODELE: &str = "modeles/parakeet/encoder-model.int8.onnx";
const DLL: &str = "runtime/onnxruntime.dll";

fn contient_moteur(d: &Path) -> bool {
    d.join(MODELE).is_file() && d.join(DLL).is_file()
}

/// Le dossier de Jarvis qui contient `modeles\parakeet` et `runtime\onnxruntime.dll` : à côté de l'exe (installation),
/// ou plus haut (dépôt de développement), ou l'installation par défaut.
pub fn racine() -> Option<PathBuf> {
    let mut candidats: Vec<PathBuf> = Vec::new();
    if let Some(v) = std::env::var_os("JARVIS_DOSSIER") {
        candidats.push(PathBuf::from(v));
    }
    if let Ok(exe) = std::env::current_exe() {
        candidats.extend(exe.ancestors().skip(1).take(6).map(Path::to_path_buf));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        candidats.push(PathBuf::from(l).join("Programs").join("Jarvis"));
    }
    candidats.into_iter().find(|d| contient_moteur(d))
}

/// Vérifie, sans rien charger, que le moteur est là. Le message est prêt à afficher.
pub fn disponible() -> Result<PathBuf, String> {
    racine().ok_or_else(|| "Le moteur de transcription de Jarvis n'est pas installé (modèle Parakeet ou ONNX Runtime introuvable). Installe ou répare Jarvis, puis réessaie.".to_string())
}

static MOTEUR: Mutex<Option<Ecoute>> = Mutex::new(None);
static ORT: OnceLock<Result<(), String>> = OnceLock::new();

fn init_ort(racine: &Path) -> Result<(), String> {
    ORT.get_or_init(|| {
        let dll = racine.join(DLL);
        ort::init_from(dll.to_string_lossy().to_string()).commit().map(|_| ()).map_err(|e| format!("ONNX Runtime ({}) : {e}", dll.display()))
    })
    .clone()
}

/// Transcrit du PCM 16 kHz mono. Charge le moteur au premier appel (quelques secondes), le décharge après 2 minutes d'inactivité.
pub fn transcrire(pcm: &[i16]) -> Result<String, String> {
    let racine = disponible()?;
    init_ort(&racine)?;
    let mut g = MOTEUR.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let cfg = ConfigEcoute { dossier_modeles: racine.join("modeles"), sans_micro: true, stt_decharger_apres_s: 120, ..ConfigEcoute::default() };
        *g = Some(Ecoute::demarrer(cfg, |_| {}).map_err(|e| format!("moteur de transcription : {e}"))?);
    }
    let dossier = std::env::temp_dir().join(format!("jarvis-studio-dictee-{}", std::process::id()));
    std::fs::create_dir_all(&dossier).map_err(|e| e.to_string())?;
    let fichier = dossier.join(format!("{}.wav", crate::stockage::maintenant_ms()));
    std::fs::write(&fichier, crate::capture::octets_wav(pcm)).map_err(|e| e.to_string())?;
    let r = g.as_ref().map(|e| e.transcrire_wav(&fichier)).unwrap_or_else(|| Err("moteur absent".into()));
    let _ = std::fs::remove_file(&fichier); // l'audio ne reste jamais sur le disque
    r.map(|t| t.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Voix française de Windows (System.Speech) : « Bonjour Jarvis, ouvre le navigateur ». Ignoré si absente.
    fn synthese(texte: &str) -> Option<Vec<i16>> {
        let wav = std::env::temp_dir().join(format!("studio-synthese-{}.wav", std::process::id()));
        let script = format!(
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $v = $s.GetInstalledVoices() | Where-Object {{ $_.VoiceInfo.Culture.Name -like 'fr*' }} | Select-Object -First 1; \
             if (-not $v) {{ exit 3 }}; $s.SelectVoice($v.VoiceInfo.Name); $s.SetOutputToWaveFile('{}'); $s.Speak('{texte}'); $s.SetOutputToNull()",
            wav.display()
        );
        let ok = Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &script]).status().ok()?.success();
        let octets = std::fs::read(&wav).ok()?;
        let _ = std::fs::remove_file(&wav);
        if !ok {
            return None;
        }
        crate::capture::lire_wav_16k(&octets).ok()
    }

    #[test]
    fn transcription_reelle_si_le_moteur_est_installe() {
        if racine().is_none() {
            eprintln!("moteur absent : test ignoré");
            return;
        }
        let Some(pcm) = synthese("Bonjour Jarvis, ouvre le navigateur") else {
            eprintln!("pas de voix française Windows : test ignoré");
            return;
        };
        let t = transcrire(&pcm).expect("transcription").to_lowercase();
        eprintln!("transcrit : {t}");
        assert!(t.contains("bonjour"), "texte entendu : {t}");
    }
}
