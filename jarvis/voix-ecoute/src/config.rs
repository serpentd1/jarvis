use std::path::PathBuf;

/// Reglages de l'ecoute. Les durees sont en millisecondes, les seuils entre 0 et 1.
#[derive(Clone, Debug)]
pub struct ConfigEcoute {
    /// Dossier contenant `openwakeword\`, `vad\` et `parakeet\`.
    pub dossier_modeles: PathBuf,
    /// Micro : morceau du nom du peripherique (None = micro par defaut de Windows).
    pub micro: Option<String>,
    /// Seuil du mot-cle « Hey Jarvis ».
    pub seuil_mot_cle: f32,
    /// Seuil de voix (Silero) pour le debut d'une phrase.
    pub seuil_vad: f32,
    /// Silence qui termine une phrase.
    pub silence_fin_ms: u32,
    /// Duree maximale de parole d'une phrase.
    pub duree_max_ms: u32,
    /// Delai d'attente du debut de la parole apres « Hey Jarvis » (ou ecouter_maintenant).
    pub attente_parole_ms: u32,
    /// Decharge le modele STT apres ce nombre de secondes d'inactivite (0 = jamais).
    pub stt_decharger_apres_s: u32,
    /// Fils de calcul du modele STT (mot-cle et VAD : 1 fil).
    pub threads: usize,
    // --- champs ajoutes ---
    /// Seuil du mot-cle pendant que Jarvis parle (au moins ce seuil, jamais en dessous de `seuil_mot_cle`).
    pub seuil_mot_cle_parole: f32,
    /// Niveau (RMS int16) minimal d'une voix hors conversation.
    pub volume_min: f32,
    /// Niveau (RMS int16) minimal d'une voix en suite de conversation (`ecouter_maintenant`).
    pub volume_min_conversation: f32,
    /// N'ouvre jamais le micro (tests : on injecte des fichiers WAV).
    pub sans_micro: bool,
    /// Ecoute ta voix PAR-DESSUS celle de Jarvis (casque ou enceintes) : debut de parole, transcriptions partielles
    /// et phrase complete, sans « Hey Jarvis ». Faux = seul le mot-cle declenche pendant qu'il parle.
    pub ecoute_pendant_parole: bool,
    /// Seuil de voix (Silero) pour entendre quelqu'un par-dessus Jarvis (plus haut qu'au repos : l'echo de ses
    /// propres enceintes ressemble a de la voix).
    pub seuil_voix_pendant: f32,
    /// Niveau (RMS int16) minimal de ta voix par-dessus celle de Jarvis.
    pub volume_min_parole: f32,
}

impl Default for ConfigEcoute {
    fn default() -> Self {
        ConfigEcoute {
            dossier_modeles: PathBuf::from("modeles"),
            micro: None,
            seuil_mot_cle: 0.5,
            seuil_vad: 0.5,
            silence_fin_ms: 600,
            duree_max_ms: 20_000,
            attente_parole_ms: 6_000,
            stt_decharger_apres_s: 300,
            threads: 4,
            seuil_mot_cle_parole: 0.7,
            volume_min: 150.0,
            volume_min_conversation: 350.0,
            sans_micro: false,
            ecoute_pendant_parole: false,
            seuil_voix_pendant: 0.85,
            volume_min_parole: 350.0,
        }
    }
}

/// Evenements envoyes au rappel (depuis un fil interne : ne pas bloquer longtemps).
#[derive(Clone, Debug)]
pub enum EvenementEcoute {
    MotCle { score: f32 },
    DebutParole,
    FinParole,
    Transcription { texte: String, audio_ms: u32, calcul_ms: u32 },
    /// Transcription provisoire de ce que tu dis par-dessus Jarvis (depuis le premier mot, toutes les ~300 ms).
    Partiel { texte: String },
    RienEntendu,
    Erreur(String),
}
