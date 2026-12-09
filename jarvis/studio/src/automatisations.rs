//! Automatisations : des consignes lancées toutes seules, à heure fixe, tant que Studio est ouvert.
//!
//! Le moteur (dans `app.rs`) regarde toutes les 30 s ce qui est dû, lance la consigne dans la conversation dédiée
//! « Automatisations » et rattrape au démarrage un lancement manqué. Sauvegarde : automatisations.json (%APPDATA%\Jarvis\studio\).

use serde::{Deserialize, Serialize};

use crate::stockage::{self, date_locale, jour_texte, maintenant_ms};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "type")]
pub enum Frequence {
    /// Chaque jour à HH:MM.
    Quotidien { h: u8, m: u8 },
    /// Toutes les N heures.
    Heures { n: u32 },
    /// Chaque semaine (jour 0 = dimanche) à HH:MM.
    Hebdo { jour: u8, h: u8, m: u8 },
    /// Une fois à chaque démarrage de Studio.
    Demarrage,
}

impl Frequence {
    pub fn texte(&self) -> String {
        const JOURS: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];
        match self {
            Frequence::Quotidien { h, m } => format!("Tous les jours à {h:02}:{m:02}"),
            Frequence::Heures { n } => format!("Toutes les {n} h"),
            Frequence::Hebdo { jour, h, m } => format!("Chaque {} à {h:02}:{m:02}", JOURS[(*jour as usize) % 7]),
            Frequence::Demarrage => "Au démarrage".to_string(),
        }
    }
    pub fn heure(&self) -> String {
        match self {
            Frequence::Quotidien { h, m } | Frequence::Hebdo { h, m, .. } => format!("{h:02}:{m:02}"),
            Frequence::Heures { n } => format!("{n} h"),
            Frequence::Demarrage => "—".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Execution {
    pub debut_ms: u64,
    pub jour: String,
    pub heure: String,
    pub duree_s: u32,
    pub ok: bool,
    pub conversation: u64,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Automatisation {
    pub id: u64,
    pub nom: String,
    pub consigne: String,
    pub frequence: Frequence,
    /// « chat » ou « agent ».
    pub mode: String,
    /// « auto » ou l'identifiant d'un fournisseur.
    pub modele: String,
    pub reflexion: String,
    pub actif: bool,
    pub cree_ms: u64,
    pub dernier_jour: String,
    pub dernier_ms: u64,
    /// Ajoute à la consigne les conversations du jour (pour « Rêve de mémoire »).
    pub avec_conversations_du_jour: bool,
    pub executions: Vec<Execution>,
    /// Identifiant du bot relié (planning d'un bot) : le moteur lance alors un tour du flux « Pour toi » au lieu d'un chat.
    pub bot: String,
}

impl Default for Automatisation {
    fn default() -> Self {
        Automatisation {
            id: maintenant_ms(),
            nom: "Nouvelle automatisation".into(),
            consigne: String::new(),
            frequence: Frequence::Quotidien { h: 8, m: 0 },
            mode: "chat".into(),
            modele: "auto".into(),
            reflexion: "auto".into(),
            actif: true,
            cree_ms: maintenant_ms(),
            dernier_jour: String::new(),
            dernier_ms: 0,
            avec_conversations_du_jour: false,
            executions: Vec::new(),
            bot: String::new(),
        }
    }
}

impl Automatisation {
    pub fn initiale(&self) -> String {
        self.nom.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
    }

    /// Cette automatisation est-elle due maintenant ? `demarrage` : premier passage depuis l'ouverture de Studio.
    pub fn due(&self, demarrage: bool) -> bool {
        if !self.actif {
            return false;
        }
        let (_, _, _, jsem, h, m) = date_locale();
        let minutes = h as u32 * 60 + m as u32;
        let aujourdhui = jour_texte();
        let maintenant = maintenant_ms();
        match &self.frequence {
            // « rattrape » : si l'heure est passée et que le lancement du jour n'a pas eu lieu (Studio était fermé), on lance
            Frequence::Quotidien { h, m } => self.dernier_jour != aujourdhui && minutes >= *h as u32 * 60 + *m as u32 && self.cree_apres_ou_avant(minutes, *h, *m),
            Frequence::Hebdo { jour, h, m } => self.dernier_jour != aujourdhui && jsem as u8 == *jour && minutes >= *h as u32 * 60 + *m as u32,
            Frequence::Heures { n } => maintenant.saturating_sub(self.dernier_ms.max(self.cree_ms)) >= *n as u64 * 3_600_000,
            Frequence::Demarrage => demarrage && self.dernier_jour != format!("{aujourdhui}#{}", std::process::id()),
        }
    }

    /// Une automatisation créée après l'heure du jour ne se lance pas tout de suite : elle attend la prochaine occurrence.
    fn cree_apres_ou_avant(&self, minutes: u32, h: u8, m: u8) -> bool {
        // créée aujourd'hui après l'heure prévue : on attend la prochaine occurrence
        let passe_ms = (minutes.saturating_sub(h as u32 * 60 + m as u32)) as u64 * 60_000;
        self.dernier_ms > 0 || self.cree_ms <= maintenant_ms().saturating_sub(passe_ms)
    }

    pub fn marquer_lancee(&mut self) {
        self.dernier_ms = maintenant_ms();
        self.dernier_jour = if self.frequence == Frequence::Demarrage { format!("{}#{}", jour_texte(), std::process::id()) } else { jour_texte() };
    }

    /// « Demain 03:00 », « Aujourd'hui 14:30 » ou « dans 2 h » : la prochaine exécution (None si inactive ou au démarrage).
    pub fn prochaine(&self) -> Option<String> {
        if !self.actif {
            return None;
        }
        let (_, _, _, jsem, h, m) = date_locale();
        let minutes = h as u32 * 60 + m as u32;
        let aujourdhui = jour_texte();
        match &self.frequence {
            Frequence::Quotidien { h: ch, m: cm } => {
                let cible = *ch as u32 * 60 + *cm as u32;
                let deja = self.dernier_jour == aujourdhui;
                Some(if minutes < cible && !deja { format!("Aujourd'hui {ch:02}:{cm:02}") } else { format!("Demain {ch:02}:{cm:02}") })
            }
            Frequence::Hebdo { jour, h: ch, m: cm } => {
                let delta = (*jour as i32 - jsem as i32).rem_euclid(7);
                Some(if delta == 0 && minutes < *ch as u32 * 60 + *cm as u32 { format!("Aujourd'hui {ch:02}:{cm:02}") } else { format!("Dans {} j, {ch:02}:{cm:02}", if delta == 0 { 7 } else { delta }) })
            }
            Frequence::Heures { n } => {
                let ecoule = maintenant_ms().saturating_sub(self.dernier_ms.max(self.cree_ms)) / 60_000;
                let reste = (*n as u64 * 60).saturating_sub(ecoule);
                Some(format!("Dans {} min", reste))
            }
            Frequence::Demarrage => Some("Au prochain démarrage".into()),
        }
    }

    pub fn dernier_lancement(&self) -> String {
        match self.executions.last() {
            Some(e) => format!("{} {}", e.jour, e.heure),
            None => "Jamais".into(),
        }
    }
}

const FICHIER: &str = "automatisations.json";

pub fn charger() -> Vec<Automatisation> {
    match stockage::charger_json::<Vec<Automatisation>>(FICHIER) {
        Some(v) => v,
        None => {
            let reve = Automatisation {
                id: maintenant_ms(),
                nom: "Rêve de mémoire".into(),
                consigne: "Relis les conversations du jour (ci-dessous) et propose ce qu'il faudrait retenir dans la mémoire à long terme de Jarvis : \
préférences, faits sur l'utilisateur, projets en cours, décisions prises. Réponds par une courte liste de souvenirs à retenir (une ligne chacun), \
puis une ligne « À oublier » si certaines infos sont obsolètes. N'invente rien."
                    .into(),
                frequence: Frequence::Quotidien { h: 3, m: 0 },
                mode: "chat".into(),
                actif: false, // désactivée par défaut
                avec_conversations_du_jour: true,
                ..Default::default()
            };
            let v = vec![reve];
            enregistrer(&v);
            v
        }
    }
}

pub fn enregistrer(v: &[Automatisation]) {
    stockage::enregistrer_json(FICHIER, &v);
}
