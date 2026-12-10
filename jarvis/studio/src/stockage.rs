//! Conversations et réglages, en JSON dans %APPDATA%\Jarvis\studio\ (les clés sont dans cles.bin, chiffré).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub fn dossier() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let d = base.join("Jarvis").join("studio");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn maintenant_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Heure locale « 14:32:05 ».
pub fn heure() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Message {
    pub id: u64,
    /// « user » ou « assistant ».
    pub role: String,
    pub contenu: String,
    pub fournisseur: String,
    pub modele: String,
    /// Vrai si la réponse vient d'un serveur local.
    pub local: bool,
    /// Heure d envoi « 14:32 ».
    pub heure: String,
    /// Texte de réflexion (« 💭 Réflexion »), affiché dans un bloc repliable.
    pub reflexion: String,
    pub reflexion_s: u32,
    /// Réponse qui propose un plan à valider (mode Plan).
    pub plan: bool,
    /// Message reçu pendant que l agent travaillait.
    pub injecte: bool,
    /// Réponse du répondeur de secours (sans IA).
    pub secours: bool,
    pub erreur: bool,
    /// Recherches web faites pour cette réponse.
    pub recherches: Vec<String>,
    /// Sources web (numérotées pour les citations [1] [2]).
    pub sources: Vec<SourceWeb>,
    /// Liste d'étapes de l'agent (outil plan_maj).
    pub plan_liste: Vec<EtapePlan>,
    /// Carte « sous-agent » (délégation « @Chercheur … ») : `contenu` en est le résultat.
    pub sous_agent: Option<SousAgent>,
    /// Pyramide de sous-agents (outil `deleguer`) de cette réponse.
    pub pyramide: Vec<crate::pyramide::NoeudPyr>,
    /// Pourquoi l agent s est arrêté (limite d étapes, relances épuisées…) : affiché avec un bouton « Continuer ».
    pub arret: String,
}

/// Une sous-tâche confiée à un bot, affichée dans le fil comme une carte repliable.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct SousAgent {
    pub bot_id: String,
    pub nom: String,
    pub emoji: String,
    pub couleur: [u8; 3],
    pub tache: String,
    /// « attente », « en_cours », « ok » ou « echec ».
    pub statut: String,
    pub duree_s: u32,
    /// Activité en direct (recherches, pages, outils).
    pub activite: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct SourceWeb {
    pub n: usize,
    pub url: String,
    pub titre: String,
    /// La page a vraiment été lue (sinon : simple résultat de recherche).
    pub lu: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct EtapePlan {
    pub texte: String,
    pub fait: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Entree {
    pub heure: String,
    pub texte: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Conversation {
    pub id: u64,
    pub titre: String,
    pub agent: String,
    pub messages: Vec<Message>,
    pub journal: Vec<Entree>,
}

impl Conversation {
    pub fn nouvelle() -> Conversation {
        Conversation { id: maintenant_ms(), titre: "Nouvelle conversation".into(), agent: "jarvis".into(), ..Default::default() }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Perso {
    pub nom: String,
    pub url: String,
    pub modele: String,
}

impl Default for Perso {
    fn default() -> Self {
        Perso { nom: "Ma passerelle".into(), url: String::new(), modele: String::new() }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Reglages {
    /// « jarvis » (suit le thème de Jarvis en direct) ou « propre » (thème choisi dans Studio).
    pub theme_mode: String,
    pub theme_propre: usize,
    pub decors: bool,
    /// « chat », « agent » ou « bots ».
    pub mode_app: String,
    /// « auto », « bas », « moyen », « haut », « max ».
    pub reflexion: String,
    pub rapide: bool,
    /// « api », « local » ou « auto » (l interrupteur ☁️ / 💻 / ✨).
    pub provenance: String,
    pub assistant_fait: bool,
    /// Dossiers auxquels l agent a droit (bac à sable).
    pub sandbox: Vec<String>,
    /// « demander », « modifs », « plan » (« tout » = interrupteur TOUT AUTORISER).
    pub permission: String,
    pub prompt_systeme: String,
    /// « auto » ou l'identifiant d'un fournisseur.
    pub mode: String,
    /// Modèle choisi par fournisseur (vide = modèle par défaut).
    pub modeles: HashMap<String, String>,
    /// Adresses modifiées par l'utilisateur (Ollama, LM Studio, Bonsai…).
    pub urls: HashMap<String, String>,
    pub perso: Perso,
    pub panneau_droit: bool,
    pub tout_autoriser: bool,
    /// Outils « Toujours autoriser » (squelette des autorisations).
    pub toujours: Vec<String>,
    pub derniere_conversation: u64,
    /// Nombre maximal d'étapes (appels d'outils) par tour de l'agent.
    pub max_etapes: usize,
    /// Modèles favoris, « fournisseur|modèle ».
    pub favoris: Vec<String>,
    /// Largeur (px) de la liste des conversations à gauche et du panneau de droite (bordures redimensionnables).
    pub larg_gauche: f32,
    pub larg_droite: f32,
    /// Sous-agents (outil `deleguer`) : interrupteur, profondeur max (1 à 5), total par demande, parallélisme (API / local), étapes max.
    pub sous_agents: bool,
    pub sa_profondeur: usize,
    pub sa_total: usize,
    pub sa_parallele_api: usize,
    pub sa_parallele_local: usize,
    pub sa_etapes: usize,
    /// Autonomie de l'agent : « normale » (30 étapes), « longue » (100), « maximale » (300).
    pub autonomie: String,
    /// Délégation aux sous-agents : « auto » (consigne forte), « rarement », « jamais ».
    pub delegation: String,
}

impl Reglages {
    /// Nombre maximal d'étapes (appels d'outils) par tour selon l'autonomie.
    pub fn etapes(&self) -> usize {
        match self.autonomie.as_str() {
            "normale" => 30,
            "maximale" => 300,
            _ => 100,
        }
    }
}

pub const PROMPT_DEFAUT: &str = "Tu es Jarvis, un assistant personnel intelligent, chaleureux et précis. \
Tu réponds en français, de façon claire et concise, avec du Markdown simple (gras, listes, blocs de code) quand cela aide. \
Si tu ne sais pas, dis-le franchement.";

impl Default for Reglages {
    fn default() -> Self {
        Reglages {
            theme_mode: "jarvis".into(),
            theme_propre: crate::themes::DEFAUT_STUDIO,
            decors: true,
            mode_app: "agent".into(),
            reflexion: "auto".into(),
            rapide: false,
            provenance: "auto".into(),
            assistant_fait: false,
            sandbox: Vec::new(),
            permission: "demander".into(),
            prompt_systeme: PROMPT_DEFAUT.into(),
            mode: "auto".into(),
            modeles: HashMap::new(),
            urls: HashMap::new(),
            perso: Perso::default(),
            panneau_droit: true,
            tout_autoriser: false,
            toujours: Vec::new(),
            derniere_conversation: 0,
            max_etapes: 25,
            favoris: Vec::new(),
            larg_gauche: crate::app::LARG_GAUCHE_DEFAUT,
            larg_droite: crate::app::LARG_DROITE_DEFAUT,
            sous_agents: true,
            sa_profondeur: 3,
            sa_total: 12,
            sa_parallele_api: 3,
            sa_parallele_local: 1,
            sa_etapes: 30,
            autonomie: "longue".into(),
            delegation: "auto".into(),
        }
    }
}

fn lire<T: for<'a> Deserialize<'a>>(nom: &str) -> Option<T> {
    let t = std::fs::read_to_string(dossier().join(nom)).ok()?;
    serde_json::from_str(&t).ok()
}

fn ecrire<T: Serialize>(nom: &str, v: &T) {
    let Ok(t) = serde_json::to_string_pretty(v) else { return };
    let chemin = dossier().join(nom);
    let tmp = dossier().join(format!("{nom}.tmp"));
    if std::fs::write(&tmp, t).is_ok() {
        let _ = std::fs::rename(&tmp, &chemin);
    }
}

pub fn charger_reglages() -> Reglages {
    lire("reglages.json").unwrap_or_default()
}

pub fn enregistrer_reglages(r: &Reglages) {
    ecrire("reglages.json", r);
}

pub fn charger_conversations() -> Vec<Conversation> {
    lire("conversations.json").unwrap_or_default()
}

pub fn enregistrer_conversations(c: &[Conversation]) {
    ecrire("conversations.json", &c);
}

/// JARVIS.md : instructions persistantes, ajoutées au prompt système.
pub fn lire_instructions() -> String {
    std::fs::read_to_string(dossier().join("JARVIS.md")).unwrap_or_default()
}

pub fn ecrire_instructions(t: &str) {
    let _ = std::fs::write(dossier().join("JARVIS.md"), t);
}

/// (année, mois, jour, jour de la semaine 0 = dimanche, heure, minute) en heure locale.
pub fn date_locale() -> (u16, u16, u16, u16, u16, u16) {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        (t.wYear, t.wMonth, t.wDay, t.wDayOfWeek, t.wHour, t.wMinute)
    }
}

pub fn jour_texte() -> String {
    let (a, m, j, ..) = date_locale();
    format!("{a:04}-{m:02}-{j:02}")
}

/// Une ligne de consommation (estimée : 1 token ≈ 4 caractères).
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Usage {
    pub jour: String,
    pub fournisseur: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

pub fn charger_usage() -> Vec<Usage> {
    lire("usage.json").unwrap_or_default()
}

pub fn enregistrer_usage(u: &[Usage]) {
    ecrire("usage.json", &u);
}

pub fn charger_json<T: for<'a> Deserialize<'a>>(nom: &str) -> Option<T> {
    lire(nom)
}

pub fn enregistrer_json<T: Serialize>(nom: &str, v: &T) {
    ecrire(nom, v);
}

/// Écriture atomique : on écrit dans « fichier.tmp » puis on renomme, pour ne jamais laisser un fichier tronqué
/// (arrêt brutal, deux écritures simultanées).
pub fn ecrire_atomique(chemin: &std::path::Path, contenu: impl AsRef<[u8]>) -> std::io::Result<()> {
    let mut tmp = chemin.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, contenu)?;
    std::fs::rename(&tmp, chemin).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests_ecriture {
    use super::*;

    #[test]
    fn ecriture_atomique_remplace_sans_laisser_de_tmp() {
        let d = std::env::temp_dir().join(format!("studio-atomique-{}", maintenant_ms()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.json");
        ecrire_atomique(&f, "un").unwrap();
        ecrire_atomique(&f, "deux").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "deux");
        assert!(!d.join("a.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
