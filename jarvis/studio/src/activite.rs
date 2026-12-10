//! Flux d'événements d'activité : ce que l'agent fait et regarde, en direct.
//!
//! Les outils (web, fichiers, PC…) passent par l'`Emetteur` : un événement commence en « ⏳ en cours », puis passe à « ✅ » ou « ❌ »
//! avec sa durée. L'interface les range dans l'onglet « Activité » du panneau de droite. L'`Emetteur` tient aussi la liste
//! numérotée des sources web (pour les citations [1] [2] de la réponse).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::routeur::Evt;
use crate::stockage::{EtapePlan, SourceWeb};

#[derive(Clone, Debug)]
#[allow(dead_code)] // SousAgent : réservé aux bots
pub enum EvenementActivite {
    RechercheWeb { requete: String, detail: String },
    PageOuverte { url: String, titre: String },
    PageLue { url: String, extrait: String },
    OutilAppele { nom: String, args: String, resultat: String, ok: bool },
    SousAgent { nom: String, tache: String },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Statut {
    EnCours,
    Ok,
    Echec,
}

impl Statut {
    pub fn icone(self) -> &'static str {
        match self {
            Statut::EnCours => "⏳",
            Statut::Ok => "✅",
            Statut::Echec => "❌",
        }
    }
}

/// Une ligne de l'onglet « Activité ».
#[derive(Clone, Debug)]
pub struct Ligne {
    pub id: u64,
    pub heure: String,
    pub statut: Statut,
    pub duree_ms: u64,
    pub debut: Instant,
    pub evt: EvenementActivite,
}

impl EvenementActivite {
    /// (icône, titre, détail) pour l'affichage.
    pub fn resume(&self) -> (&'static str, String, String) {
        match self {
            EvenementActivite::RechercheWeb { requete, detail } => ("🔎", format!("Recherche : {requete}"), detail.clone()),
            EvenementActivite::PageOuverte { url, titre } => {
                ("🌐", if titre.is_empty() { format!("Page : {}", domaine(url)) } else { format!("{titre} · {}", domaine(url)) }, url.clone())
            }
            EvenementActivite::PageLue { url, extrait } => ("📄", format!("Extrait lu ({})", domaine(url)), extrait.clone()),
            EvenementActivite::OutilAppele { nom, args, resultat, .. } => ("🛠️", format!("Outil {nom} {args}"), resultat.chars().take(300).collect()),
            EvenementActivite::SousAgent { nom, tache } => ("🧩", format!("Sous-agent {nom}"), tache.clone()),
        }
    }
}

/// « https://www.exemple.fr/page?x=1 » → « exemple.fr ».
pub fn domaine(url: &str) -> String {
    let s = url.split("://").nth(1).unwrap_or(url);
    let h = s.split(['/', '?', '#']).next().unwrap_or(s);
    let h = h.rsplit('@').next().unwrap_or(h);
    let h = h.split(':').next().unwrap_or(h);
    h.trim_start_matches("www.").to_string()
}

/// Envoie les événements d'un travail vers l'interface et garde la liste numérotée des sources.
#[derive(Clone)]
pub struct Emetteur {
    tx: Sender<Evt>,
    ctx: eframe::egui::Context,
    conv: u64,
    msg: u64,
    compteur: Arc<AtomicU64>,
    debuts: Arc<Mutex<Vec<(u64, Instant)>>>,
    sources: Arc<Mutex<Vec<SourceWeb>>>,
    plan_cour: Arc<Mutex<Vec<EtapePlan>>>,
}

impl Emetteur {
    pub fn new(tx: Sender<Evt>, ctx: eframe::egui::Context, conv: u64, msg: u64) -> Emetteur {
        Emetteur { tx, ctx, conv, msg, compteur: Arc::new(AtomicU64::new(1)), debuts: Default::default(), sources: Default::default(), plan_cour: Default::default() }
    }

    fn envoyer(&self, e: Evt) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }

    /// Un événement commence (⏳).
    pub fn debut(&self, evt: EvenementActivite) -> u64 {
        let id = self.compteur.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut d) = self.debuts.lock() {
            d.push((id, Instant::now()));
        }
        self.envoyer(Evt::ActiviteDebut { id, evt });
        id
    }

    /// Il se termine : ✅ ou ❌, avec éventuellement un contenu mis à jour.
    pub fn fin(&self, id: u64, ok: bool, evt: Option<EvenementActivite>) {
        let duree_ms = self
            .debuts
            .lock()
            .ok()
            .and_then(|mut d| d.iter().position(|x| x.0 == id).map(|p| d.remove(p).1.elapsed().as_millis() as u64))
            .unwrap_or(0);
        self.envoyer(Evt::ActiviteFin { id, statut: if ok { Statut::Ok } else { Statut::Echec }, evt, duree_ms });
    }

    /// Un événement instantané (déjà terminé).
    pub fn instant(&self, evt: EvenementActivite) {
        let id = self.debut(evt);
        self.fin(id, true, None);
    }

    pub fn recherche(&self, requete: &str) {
        self.envoyer(Evt::Web { conv: self.conv, msg: self.msg, requete: Some(requete.to_string()), source: None });
    }

    /// Enregistre (ou retrouve) une source et renvoie son numéro [n]. `lu` : la page a vraiment été lue.
    pub fn source(&self, url: &str, titre: &str, lu: bool) -> usize {
        let s = {
            let Ok(mut l) = self.sources.lock() else { return 0 };
            if let Some(x) = l.iter_mut().find(|x| x.url == url) {
                x.lu |= lu;
                if x.titre.is_empty() && !titre.is_empty() {
                    x.titre = titre.to_string();
                }
                x.clone()
            } else {
                let n = l.len() + 1;
                let s = SourceWeb { n, url: url.to_string(), titre: titre.to_string(), lu };
                l.push(s.clone());
                s
            }
        };
        let n = s.n;
        self.envoyer(Evt::Web { conv: self.conv, msg: self.msg, requete: None, source: Some(s) });
        n
    }

    /// La dernière liste d'étapes envoyée (vide : pas de plan).
    pub fn plan_actuel(&self) -> Vec<EtapePlan> {
        self.plan_cour.lock().map(|p| p.clone()).unwrap_or_default()
    }

    pub fn plan(&self, etapes: Vec<EtapePlan>) {
        if let Ok(mut p) = self.plan_cour.lock() {
            *p = etapes.clone();
        }
        self.envoyer(Evt::Plan { conv: self.conv, msg: self.msg, etapes });
    }
}
