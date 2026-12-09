//! Le mode 🧩 Bots : galerie, éditeur (Créer / Configurer + aperçu), flux « Pour toi », journal des décisions, conseil des bots,
//! et la logique d'application qui va avec (délégation « @Bot », réponses aux cartes, planning relié aux Automatisations).

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke};

use crate::activite::{EvenementActivite, Ligne, Statut};
use crate::agents;
use crate::app::{App, abreger, segments};
use crate::automatisations::{self, Automatisation};
use crate::autorisations::{ModePermission, Niveau};
use crate::bots::{self, Autonomie, Bot, Carte, EntreeDecision, EtatCarte, Flux, Reponse, StatutDecision, Vote};
use crate::bots_run::{self, BotEvt, Contexte, MajSousAgent};
use crate::reglages_pages;
use crate::stockage::{self, Conversation, Message, SousAgent, maintenant_ms};
use crate::themes::Theme;

pub const INFO_CLE_API: &str = "Disponible avec une clé API";

#[derive(PartialEq, Clone, Copy, Default)]
pub enum VueBots {
    #[default]
    Galerie,
    PourToi,
    Journal,
    Editeur,
}

#[derive(Default)]
pub struct Edition {
    pub brouillon: Bot,
    /// 0 = Créer, 1 = Configurer.
    pub onglet: u8,
    pub nouveau: bool,
    pub description: String,
    pub generation: Option<u64>,
    pub message: String,
    pub sans_modele: bool,
    pub apercu: Vec<(String, String)>,
    pub apercu_saisie: String,
    pub apercu_id: Option<u64>,
    pub chemin_connaissance: String,
    pub confirmer_suppression: bool,
    pub frequence_ouverte: bool,
}

#[derive(Default)]
pub struct Conseil {
    pub id: u64,
    pub question: String,
    pub avis: [Option<(String, Option<Vote>)>; 3],
    pub ouvert: bool,
}

#[derive(Default)]
pub struct EtatBots {
    pub bots: Vec<Bot>,
    pub vue: VueBots,
    pub recherche: String,
    pub flux: Flux,
    pub decisions: Vec<EntreeDecision>,
    pub edition: Option<Edition>,
    pub conseil: Option<Conseil>,
    pub catalogue_outils: Vec<(String, String, Niveau)>,
    /// Fils de bot en cours (sous-agents, tours de flux, actions) : en mode Local, un seul à la fois.
    pub actifs: usize,
    pub file_sous_agents: VecDeque<(u64, u64)>,
    pub stops: Vec<(u64, Arc<AtomicBool>)>,
    pub relance_apres: Option<u64>,
    pub pourquoi: HashSet<u64>,
    pub deplies: HashSet<u64>,
    pub traites_ouverts: bool,
    pub info: String,
}

pub fn c32(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Pastille ronde colorée avec l'emoji du bot.
pub fn avatar_bot(ui: &mut egui::Ui, emoji: &str, couleur: [u8; 3], taille: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(taille, taille), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), taille / 2.0, c32(couleur));
    ui.painter().circle_stroke(r.center(), taille / 2.0, Stroke::new(1.0, Color32::from_white_alpha(60)));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, emoji, egui::FontId::proportional(taille * 0.52), Color32::WHITE);
}

fn pastille(ui: &mut egui::Ui, th: &Theme, texte: &str, col: Color32) {
    egui::Frame::new().fill(col.gamma_multiply(0.18)).corner_radius(th.r(7)).inner_margin(egui::Margin::symmetric(7, 1)).show(ui, |ui| {
        ui.label(RichText::new(texte).size(11.5).strong().color(col));
    });
}

fn categorie_outil(n: &str) -> Option<(&'static str, &'static str)> {
    if n.starts_with("web_") {
        Some(("🌐", "Web"))
    } else if n.starts_with("fichiers_") {
        Some(("📁", "Fichiers"))
    } else if n == "powershell" || n == "ouvrir" {
        Some(("🖥", "PC"))
    } else if n.starts_with("jarvis_") {
        Some(("✨", "Jarvis"))
    } else {
        None
    }
}

fn badges_outils(b: &Bot) -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&str, &str)> = Vec::new();
    for o in &b.outils {
        if let Some(c) = categorie_outil(o) {
            if !v.contains(&c) {
                v.push(c);
            }
        }
    }
    v
}

fn couleur_autonomie(th: &Theme, a: Autonomie) -> Color32 {
    match a {
        Autonomie::Propose => th.accent_txt,
        Autonomie::Petites => th.avert,
        Autonomie::Tout => th.danger,
    }
}

pub fn il_y_a(ms: u64) -> String {
    let s = maintenant_ms().saturating_sub(ms) / 1000;
    if s < 60 {
        "à l'instant".into()
    } else if s < 3600 {
        format!("il y a {} min", s / 60)
    } else if s < 86_400 {
        format!("il y a {} h", s / 3600)
    } else {
        format!("il y a {} j", s / 86_400)
    }
}

fn carte_cadre<R>(ui: &mut egui::Ui, th: &Theme, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(14)).shadow(if th.ombres_fortes { th.ombre_douce(14) } else { egui::Shadow::NONE }).inner_margin(egui::Margin::same(14)).show(ui, |ui| ui.vertical(f).inner).inner
}

fn bouton_accent(ui: &mut egui::Ui, th: &Theme, t: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(t).strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10)).min_size(egui::vec2(0.0, 30.0)))
}

/// La carte « sous-agent » repliable dans le fil de discussion : avatar, nom, tâche, statut, durée, activité en direct, résultat.
pub fn carte_sous_agent(ui: &mut egui::Ui, th: &Theme, m: &Message, deplies: &mut HashSet<u64>, largeur: f32) {
    let Some(sa) = &m.sous_agent else { return };
    let en_cours = sa.statut == "en_cours" || sa.statut == "attente";
    let ouvert = if deplies.contains(&m.id) { !en_cours } else { en_cours }; // en cours : ouvert ; terminé : replié (clic = inverse)
    let (icone, couleur, texte) = match sa.statut.as_str() {
        "ok" => ("✅", th.succes, "terminé"),
        "echec" => ("❌", th.danger, "en échec"),
        "attente" => ("⏳", th.faible, "en attente"),
        _ => ("⏳", th.avert, "en cours"),
    };
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, c32(sa.couleur).gamma_multiply(0.7))).corner_radius(th.r(14)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width((largeur * 0.94 - 30.0).max(200.0));
        let r = ui.horizontal(|ui| {
            avatar_bot(ui, &sa.emoji, sa.couleur, 28.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("Sous-agent {} {}", sa.emoji, sa.nom)).strong().size(14.0));
                ui.add(egui::Label::new(RichText::new(abreger(&sa.tache, 90)).size(12.5).color(th.faible)));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(if ouvert { "▾" } else { "▸" }).size(14.0).color(th.faible));
                if sa.duree_s > 0 || !en_cours {
                    ui.label(RichText::new(format!("{} s", sa.duree_s)).size(12.0).color(th.faible));
                }
                ui.label(RichText::new(format!("{icone} {texte}")).size(12.5).color(couleur));
            });
        });
        if ui.interact(r.response.rect, ui.id().with(("sa_clic", m.id)), egui::Sense::click()).clicked() {
            if !deplies.remove(&m.id) {
                deplies.insert(m.id);
            }
        }
        if ouvert {
            ui.add_space(6.0);
            for a in sa.activite.iter().rev().take(6).collect::<Vec<_>>().into_iter().rev() {
                ui.add(egui::Label::new(RichText::new(abreger(a, 110)).size(12.0).color(th.faible)));
            }
            if !m.contenu.trim().is_empty() {
                ui.add_space(4.0);
                crate::markdown::afficher(ui, &m.contenu, th, en_cours, 0.0);
            }
        }
    });
}

// ================================================================= logique d'application

impl App {
    /// Aucune clé d'API cloud (ou interrupteur sur « Local ») : un seul bot à la fois, flux limité à 1 exécution par heure.
    pub fn mode_local(&self) -> bool {
        !bots_run::est_complet(&self.reglages, &self.coffre)
    }

    pub fn contexte_bots(&self, ctx: &egui::Context) -> Contexte {
        Contexte { reglages: self.reglages.clone(), coffre: self.coffre.clone(), pont: self.pont.clone(), tx: self.tx.clone(), ctx: ctx.clone(), mode: self.autor.mode() }
    }

    pub fn bot_par_id(&self, id: &str) -> Option<&Bot> {
        self.bots.bots.iter().find(|b| b.id == id)
    }

    /// Le compteur du segment « Bots ».
    pub fn nouveautes_bots(&self) -> usize {
        self.bots.flux.nouveaux(maintenant_ms())
    }

    /// Initialisation : bots, flux, journal, catalogue d'outils.
    pub fn initialiser_bots(&mut self) {
        self.bots.bots = bots::charger_bots();
        self.bots.flux = Flux::charger();
        self.bots.decisions = bots::charger_decisions();
        let (tx, _rx) = std::sync::mpsc::channel();
        let em = crate::activite::Emetteur::new(tx, egui::Context::default(), 0, 0);
        let cfg = crate::outils::ConfigOutils::construire(&self.reglages, &self.coffre, ModePermission::Demander, em, Arc::new(AtomicBool::new(false)));
        self.bots.catalogue_outils = crate::outils::Registre::standard(&self.pont, cfg).liste();
        let ids: Vec<Bot> = self.bots.bots.clone();
        for b in ids {
            self.synchroniser_planning(&b);
        }
    }

    fn noter_decision(&mut self, e: EntreeDecision) {
        self.bots.decisions.push(e);
        bots::enregistrer_decisions(&self.bots.decisions);
    }

    /// Relie le planning d'un bot aux Automatisations (une automatisation par bot planifié, supprimée sinon).
    pub fn synchroniser_planning(&mut self, b: &Bot) {
        let pos = self.autos.iter().position(|a| a.bot == b.id);
        match (&b.planning, pos) {
            (Some(p), Some(i)) => {
                self.autos[i].nom = format!("Bot {} {}", b.emoji, b.nom);
                self.autos[i].frequence = p.frequence.clone();
                self.autos[i].actif = p.actif;
            }
            (Some(p), None) => {
                let mut a = Automatisation::default();
                a.id = self.id_unique();
                a.nom = format!("Bot {} {}", b.emoji, b.nom);
                a.consigne = format!("Fais ton tour de veille ({}) : observe, réfléchis, puis propose une chose utile.", b.description.trim());
                a.frequence = p.frequence.clone();
                a.actif = p.actif;
                a.bot = b.id.clone();
                self.autos.insert(0, a);
            }
            (None, Some(i)) => {
                self.autos.remove(i);
            }
            (None, None) => {}
        }
        self.sauver_autos();
    }

    pub fn enregistrer_bot_edite(&mut self) {
        let Some(e) = self.bots.edition.as_mut() else { return };
        let mut b = e.brouillon.clone();
        if e.nouveau {
            b.id = String::new();
        }
        b.normaliser();
        if e.nouveau && self.bots.bots.iter().any(|x| x.id == b.id) {
            b.id = format!("{}-{}", b.id, maintenant_ms() % 10_000);
        }
        for k in &mut b.connaissances {
            k.contenu = k.contenu.chars().take(bots::LIMITE_FICHIER).collect();
        }
        bots::enregistrer_bot(&b);
        match self.bots.bots.iter_mut().find(|x| x.id == b.id) {
            Some(x) => *x = b.clone(),
            None => self.bots.bots.push(b.clone()),
        }
        self.synchroniser_planning(&b);
        self.notifier(format!("Bot « {} » enregistré", b.nom));
        self.bots.edition = None;
        self.bots.vue = VueBots::Galerie;
    }

    pub fn supprimer_bot_id(&mut self, id: &str) {
        bots::supprimer_bot(id);
        self.bots.bots.retain(|b| b.id != id);
        if let Some(i) = self.autos.iter().position(|a| a.bot == id) {
            self.autos.remove(i);
            self.sauver_autos();
        }
        self.bots.edition = None;
        self.bots.vue = VueBots::Galerie;
    }

    /// Clic sur un bot : ouvre une conversation avec lui (en réutilise une vide).
    pub fn ouvrir_bot(&mut self, id: &str) {
        let agent = agents::agent_bot(id);
        let existante = self.convs.iter().find(|c| c.agent == agent && c.messages.is_empty()).map(|c| c.id);
        let cid = match existante {
            Some(c) => c,
            None => {
                let nom = self.bot_par_id(id).map(|b| b.nom.clone()).unwrap_or_else(|| "Bot".into());
                let mut c = Conversation::nouvelle();
                c.id = self.id_unique();
                c.agent = agent;
                c.titre = format!("Nouvelle conversation · {nom}");
                let cid = c.id;
                self.convs.insert(0, c);
                cid
            }
        };
        self.actuelle = cid;
        self.reglages.mode_app = "agent".into();
        self.vue = crate::app::Vue::Chat;
        self.focus_saisie = true;
        self.sauver_conversations();
        self.sauver_reglages();
    }

    // ------------------------------------------------------------ délégation « @Chercheur trouve … »

    /// Découpe le message en sous-tâches ; renvoie faux si aucune mention de bot.
    pub fn deleguer(&mut self, ctx: &egui::Context, texte: &str) -> bool {
        let taches = bots::mentions(texte, &self.bots.bots);
        if taches.is_empty() {
            return false;
        }
        let Some(i) = self.index_conv(self.actuelle) else { return false };
        let heure = stockage::heure()[..5].to_string();
        let uid = self.id_unique();
        let conv = &mut self.convs[i];
        if conv.messages.is_empty() || conv.titre.starts_with("Nouvelle conversation") {
            conv.titre = texte.lines().next().unwrap_or("").chars().take(40).collect();
        }
        conv.messages.push(Message { id: uid, role: "user".into(), contenu: texte.to_string(), heure: heure.clone(), ..Default::default() });
        let conv_id = conv.id;
        let mut ids = Vec::new();
        for (k, tache) in taches {
            let b = self.bots.bots[k].clone();
            let id = self.id_unique();
            ids.push(id);
            if let Some(i) = self.index_conv(conv_id) {
                self.convs[i].messages.push(Message {
                    id,
                    role: "assistant".into(),
                    heure: heure.clone(),
                    fournisseur: "Sous-agent".into(),
                    sous_agent: Some(SousAgent { bot_id: b.id.clone(), nom: b.nom.clone(), emoji: b.emoji.clone(), couleur: b.couleur, tache, statut: "attente".into(), ..Default::default() }),
                    ..Default::default()
                });
            }
            self.bots.file_sous_agents.push_back((conv_id, id));
        }
        self.sauver_conversations();
        self.demarrer_sous_agents(ctx);
        true
    }

    /// Lance les sous-agents en attente : tous en parallèle avec une clé API, un seul à la fois en mode Local.
    pub fn demarrer_sous_agents(&mut self, ctx: &egui::Context) {
        let local = self.mode_local();
        while let Some(&(conv, msg)) = self.bots.file_sous_agents.front() {
            if local && (self.bots.actifs > 0 || self.generation.is_some()) {
                break;
            }
            self.bots.file_sous_agents.pop_front();
            let Some(i) = self.index_conv(conv) else { continue };
            let Some(m) = self.convs[i].messages.iter_mut().find(|m| m.id == msg) else { continue };
            let Some(sa) = m.sous_agent.as_mut() else { continue };
            sa.statut = "en_cours".into();
            let (bot_id, tache) = (sa.bot_id.clone(), sa.tache.clone());
            let Some(bot) = self.bot_par_id(&bot_id).cloned() else { continue };
            self.activite.push(Ligne { id: msg, heure: stockage::heure(), statut: Statut::EnCours, duree_ms: 0, debut: Instant::now(), evt: EvenementActivite::SousAgent { nom: bot.nom.clone(), tache: abreger(&tache, 100) } });
            let stop = Arc::new(AtomicBool::new(false));
            self.bots.stops.push((msg, stop.clone()));
            self.bots.actifs += 1;
            let c = self.contexte_bots(ctx);
            bots_run::lancer_sous_agent(c, conv, msg, bot, tache, stop);
        }
    }

    fn fin_sous_agent(&mut self, ctx: &egui::Context, conv: u64, msg: u64, ok: bool, duree_ms: u64) {
        self.bots.actifs = self.bots.actifs.saturating_sub(1);
        self.bots.stops.retain(|(m, _)| *m != msg);
        if let Some(i) = self.index_conv(conv) {
            if let Some(m) = self.convs[i].messages.iter_mut().find(|m| m.id == msg) {
                if let Some(sa) = m.sous_agent.as_mut() {
                    sa.statut = if ok { "ok".into() } else { "echec".into() };
                    sa.duree_s = (duree_ms / 1000) as u32;
                }
                if m.contenu.trim().is_empty() {
                    m.contenu = "*(le sous-agent n'a rien rapporté)*".into();
                }
            }
        }
        if let Some(l) = self.activite.iter_mut().rev().find(|l| l.id == msg) {
            l.statut = if ok { Statut::Ok } else { Statut::Echec };
            l.duree_ms = duree_ms;
        }
        self.sauver_conversations();
        self.demarrer_sous_agents(ctx);
        // le résultat revient à l'agent principal quand tous les sous-agents de la conversation ont fini
        let encore = self.bots.file_sous_agents.iter().any(|(c, _)| *c == conv)
            || self.convs.iter().find(|c| c.id == conv).is_some_and(|c| c.messages.iter().any(|m| m.sous_agent.as_ref().is_some_and(|s| s.statut == "en_cours" || s.statut == "attente")));
        if !encore {
            if self.generation.is_some() {
                self.bots.relance_apres = Some(conv);
            } else {
                self.relancer_agent_principal(ctx, conv);
            }
        }
    }

    pub fn relancer_agent_principal(&mut self, ctx: &egui::Context, conv: u64) {
        self.bots.relance_apres = None;
        if self.index_conv(conv).is_none() {
            return;
        }
        self.actuelle = conv;
        self.demarrer(ctx, None, None);
    }

    pub fn arreter_bots(&mut self) {
        for (_, s) in &self.bots.stops {
            s.store(true, Ordering::Relaxed);
        }
    }

    // ------------------------------------------------------------ flux « Pour toi »

    /// Lance un tour de flux pour un bot (planning, ou bouton). Respecte les limites du mode Local.
    pub fn lancer_flux_bot(&mut self, ctx: &egui::Context, bot_id: &str, consigne: &str) -> bool {
        let Some(bot) = self.bot_par_id(bot_id).cloned() else { return false };
        let local = self.mode_local();
        if local && (self.bots.actifs > 0 || self.generation.is_some()) {
            self.notifier(format!("Un seul bot à la fois en mode Local : {INFO_CLE_API}"));
            return false;
        }
        if !bots::flux_autorise(local, self.bots.flux.derniere_exec_ms, maintenant_ms()) {
            self.notifier("Mode Local : le flux est limité à 1 exécution par heure.");
            return false;
        }
        self.bots.flux.derniere_exec_ms = maintenant_ms();
        self.bots.actifs += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.bots.stops.push((0, stop.clone()));
        let c = self.contexte_bots(ctx);
        bots_run::lancer_flux(c, bot, consigne.to_string(), stop);
        true
    }

    /// « Oui, fais-le » / « Plus tard » / « Non » : met à jour la carte, APPREND (fichier de préférences) et agit si besoin.
    pub fn repondre_carte(&mut self, ctx: &egui::Context, id: u64, r: Reponse) {
        let maintenant = maintenant_ms();
        let Some(i) = self.bots.flux.cartes.iter().position(|c| c.id == id) else { return };
        let doit_agir = self.bots.flux.cartes[i].repondre(r, maintenant);
        let carte = self.bots.flux.cartes[i].clone();
        match r {
            Reponse::Oui => bots::enregistrer_pref(&carte.bot_id, &carte.titre, true),
            Reponse::Non => bots::enregistrer_pref(&carte.bot_id, &carte.titre, false),
            Reponse::PlusTard => {}
        }
        if r != Reponse::PlusTard {
            if let Some(bot) = self.bot_par_id(&carte.bot_id).cloned() {
                if r == Reponse::Non || !doit_agir {
                    let statut = if r == Reponse::Non { StatutDecision::Refuse } else { StatutDecision::Accepte };
                    let e = EntreeDecision {
                        id: bots_run::nouvel_id(),
                        quand_ms: maintenant,
                        heure: stockage::heure()[..5].to_string(),
                        bot_id: bot.id.clone(),
                        bot: bot.nom.clone(),
                        emoji: bot.emoji.clone(),
                        quoi: carte.titre.clone(),
                        pourquoi: carte.pourquoi.clone(),
                        resultat: if r == Reponse::Non { "tu as dit non : le bot s'en souviendra".into() } else { "tu as dit oui (rien à exécuter)".into() },
                        statut,
                        annulation: None,
                    };
                    self.noter_decision(e);
                }
                if doit_agir {
                    self.bots.actifs += 1;
                    let stop = Arc::new(AtomicBool::new(false));
                    self.bots.stops.push((0, stop.clone()));
                    let c = self.contexte_bots(ctx);
                    bots_run::executer_carte(c, bot, carte, stop);
                }
            }
        }
        self.bots.flux.enregistrer();
    }

    pub fn annuler_decision(&mut self, id: u64) {
        let Some(e) = self.bots.decisions.iter_mut().find(|e| e.id == id) else { return };
        let Some(a) = e.annulation.clone() else { return };
        match bots::annuler(&a) {
            Ok(t) => {
                e.statut = StatutDecision::Annule;
                e.resultat = t;
                e.annulation = None;
            }
            Err(er) => e.resultat = format!("annulation impossible : {er}"),
        }
        bots::enregistrer_decisions(&self.bots.decisions);
    }

    // ------------------------------------------------------------ conseil des bots

    /// Réunit le conseil (3 membres) sur une question. Parallèle avec une clé API, séquentiel et court en mode Local.
    pub fn convoquer_conseil(&mut self, ctx: &egui::Context, question: &str) {
        let id = bots_run::nouvel_id();
        self.bots.conseil = Some(Conseil { id, question: question.to_string(), avis: Default::default(), ouvert: true });
        let c = self.contexte_bots(ctx);
        bots_run::lancer_conseil(c, id, question.to_string(), Arc::new(AtomicBool::new(false)));
    }

    // ------------------------------------------------------------ événements des fils de bots

    pub fn traiter_bot(&mut self, ctx: &egui::Context, e: BotEvt) {
        match e {
            BotEvt::SousAgent { conv, msg, maj } => match maj {
                MajSousAgent::Activite(a) => {
                    if let Some(i) = self.index_conv(conv) {
                        if let Some(sa) = self.convs[i].messages.iter_mut().find(|m| m.id == msg).and_then(|m| m.sous_agent.as_mut()) {
                            sa.activite.push(a);
                        }
                    }
                }
                MajSousAgent::Texte(t) => {
                    if let Some(i) = self.index_conv(conv) {
                        if let Some(m) = self.convs[i].messages.iter_mut().find(|m| m.id == msg) {
                            m.contenu.push_str(&t);
                        }
                    }
                }
                MajSousAgent::Fin { ok, duree_ms } => self.fin_sous_agent(ctx, conv, msg, ok, duree_ms),
            },
            BotEvt::Flux { bot_id, carte, decision, fini, note } => {
                if let Some(c) = carte {
                    self.bots.flux.ajouter(c);
                    self.bots.flux.enregistrer();
                }
                if let Some(d) = decision {
                    self.noter_decision(d);
                }
                if fini {
                    self.bots.actifs = self.bots.actifs.saturating_sub(1);
                    let nom = self.bot_par_id(&bot_id).map(|b| b.nom.clone()).unwrap_or_default();
                    let ok = note == "proposition" || note == "action faite";
                    if let Some(a) = self.autos.iter_mut().find(|a| a.bot == bot_id) {
                        a.executions.push(automatisations::Execution { debut_ms: maintenant_ms(), jour: stockage::jour_texte(), heure: stockage::heure()[..5].to_string(), duree_s: 0, ok, conversation: 0 });
                        if a.executions.len() > 50 {
                            a.executions.remove(0);
                        }
                    }
                    self.sauver_autos();
                    self.notifier(format!("{nom} : {note}"));
                }
            }
            BotEvt::ActionFaite { carte, resultat, decision } => {
                self.bots.actifs = self.bots.actifs.saturating_sub(1);
                if let Some(c) = self.bots.flux.cartes.iter_mut().find(|c| c.id == carte) {
                    c.resultat = match &resultat {
                        Ok(t) => t.chars().take(400).collect(),
                        Err(e) => format!("échec : {e}"),
                    };
                }
                self.bots.flux.enregistrer();
                self.noter_decision(decision);
            }
            BotEvt::Apercu { id, texte, fin, secours } => {
                if let Some(e) = self.bots.edition.as_mut() {
                    if e.apercu_id == Some(id) {
                        if let Some(dernier) = e.apercu.last_mut() {
                            dernier.1 = if secours { format!("{texte}\n\n*(aucun modèle disponible : réponse de secours)*") } else { texte };
                        }
                        if fin {
                            e.apercu_id = None;
                        }
                    }
                }
            }
            BotEvt::Conseil { id, idx, avis, vote, .. } => {
                if let Some(c) = self.bots.conseil.as_mut() {
                    if c.id == id && idx < 3 {
                        c.avis[idx] = Some((avis, vote));
                    }
                }
            }
            BotEvt::Generation { id, resultat } => {
                if let Some(e) = self.bots.edition.as_mut() {
                    if e.generation == Some(id) {
                        e.generation = None;
                        match resultat {
                            Ok(mut b) => {
                                let (garde_id, garde_fourni) = (e.brouillon.id.clone(), e.brouillon.fourni);
                                b.id = garde_id;
                                b.fourni = garde_fourni;
                                e.brouillon = b;
                                e.onglet = 1;
                                e.sans_modele = false;
                                e.message = "Configuration générée : relis-la et ajuste-la ici.".into();
                            }
                            Err(er) => {
                                e.sans_modele = true;
                                e.message = format!("Génération impossible ({er}).");
                            }
                        }
                    }
                }
            }
        }
    }

    /// Le moteur d'automatisations a trouvé un bot planifié : un tour de flux.
    pub fn lancer_auto_bot(&mut self, ctx: &egui::Context, auto_id: u64) {
        let Some(a) = self.autos.iter().find(|a| a.id == auto_id).cloned() else { return };
        if let Some(x) = self.autos.iter_mut().find(|x| x.id == auto_id) {
            x.marquer_lancee();
        }
        self.sauver_autos();
        self.lancer_flux_bot(ctx, &a.bot, &a.consigne);
    }

    // ------------------------------------------------------------ affichage du mode Bots

    pub fn vue_bots(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        // fichiers déposés sur la fenêtre : connaissances du bot en cours d'édition
        let deposes: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf())).collect());
        if let Some(e) = self.bots.edition.as_mut() {
            for p in deposes {
                match bots::lire_connaissance(&p) {
                    Ok(k) => e.brouillon.connaissances.push(k),
                    Err(er) => e.message = er,
                }
            }
        }
        if self.bots.vue == VueBots::Editeur {
            self.editeur(ui, ctx);
            return;
        }
        ui.add_space(14.0);
        let nouveaux = self.nouveautes_bots();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Bots").size(26.0).strong());
            ui.add_space(12.0);
            let items = [
                ("🧩 Galerie".to_string(), "galerie", None),
                (if nouveaux > 0 { format!("✨ Pour toi · {nouveaux}") } else { "✨ Pour toi".to_string() }, "pourtoi", None),
                ("📜 Journal des décisions".to_string(), "journal", None),
            ];
            let courant = match self.bots.vue {
                VueBots::Galerie => "galerie",
                VueBots::PourToi => "pourtoi",
                _ => "journal",
            };
            if let Some(v) = segments(ui, &th, &items, courant) {
                self.bots.vue = match v.as_str() {
                    "pourtoi" => VueBots::PourToi,
                    "journal" => VueBots::Journal,
                    _ => VueBots::Galerie,
                };
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if bouton_accent(ui, &th, "+  Créer un bot").clicked() {
                    self.bots.edition = Some(Edition { brouillon: Bot { couleur: [99, 102, 241], ..Default::default() }, nouveau: true, apercu: vec![], ..Default::default() });
                    self.bots.vue = VueBots::Editeur;
                }
                if ui.button("⬆ Importer").on_hover_text("Importer un bot depuis un fichier .json").clicked() {
                    if let Some(p) = crate::dialogues::ouvrir("Importer un bot", "Bot Jarvis (*.json)|*.json|Tous les fichiers|*.*") {
                        let existants: Vec<String> = self.bots.bots.iter().map(|b| b.id.clone()).collect();
                        match bots::importer(&p, &existants) {
                            Ok(b) => {
                                bots::enregistrer_bot(&b);
                                self.synchroniser_planning(&b);
                                self.notifier(format!("Bot « {} » importé", b.nom));
                                self.bots.bots.push(b);
                            }
                            Err(e) => self.notifier(format!("Import impossible : {e}")),
                        }
                    }
                }
            });
        });
        if self.mode_local() {
            ui.add_space(4.0);
            ui.label(RichText::new("Mode Local : un seul bot actif à la fois, flux « Pour toi » limité à 1 exécution par heure. Les autres fonctions ont besoin d'une clé API.").size(12.5).color(th.avert));
        }
        ui.add_space(8.0);
        match self.bots.vue {
            VueBots::PourToi => self.pour_toi(ui, ctx),
            VueBots::Journal => self.journal_decisions(ui),
            _ => self.galerie(ui, ctx),
        }
    }

    fn galerie(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.bots.recherche).hint_text("🔍 Rechercher un bot…").desired_width(320.0).margin(egui::Margin::symmetric(10, 6)));
            ui.label(RichText::new(format!("{} bots", self.bots.bots.len())).color(th.faible).size(12.5));
        });
        ui.add_space(8.0);
        let q = crate::pont_jarvis::sans_accents(&self.bots.recherche.to_lowercase());
        let filtres: Vec<Bot> = self
            .bots
            .bots
            .iter()
            .filter(|b| q.is_empty() || crate::pont_jarvis::sans_accents(&format!("{} {} {}", b.nom, b.description, b.outils.join(" ")).to_lowercase()).contains(&q))
            .cloned()
            .collect();
        let local = self.mode_local();
        let occupe = self.bots.actifs > 0 || self.generation.is_some();
        let limite = !bots::flux_autorise(local, self.bots.flux.derniere_exec_ms, maintenant_ms());
        let mut ouvrir: Option<String> = None;
        let mut editer: Option<String> = None;
        let mut tour: Option<String> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if filtres.is_empty() {
                ui.add_space(30.0);
                ui.label(RichText::new("Aucun bot ne correspond. Crée le tien avec « + Créer un bot ».").color(th.faible));
            }
            let largeur_carte = 280.0;
            let colonnes = (((ui.available_width() + 12.0) / (largeur_carte + 12.0)).floor() as usize).max(1);
            for ligne in filtres.chunks(colonnes) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for b in ligne {
                        carte_cadre(ui, &th, |ui| {
                            ui.set_width(largeur_carte - 28.0);
                            ui.set_min_height(176.0);
                            ui.horizontal(|ui| {
                                avatar_bot(ui, &b.emoji, b.couleur, 44.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&b.nom).strong().size(16.5));
                                    ui.horizontal(|ui| {
                                        pastille(ui, &th, &format!("{} {}", b.autonomie.icone(), b.autonomie.court()), couleur_autonomie(&th, b.autonomie));
                                        if b.planifie() {
                                            pastille(ui, &th, "⏰ planifié", th.succes);
                                        }
                                    });
                                });
                            });
                            ui.add_space(4.0);
                            ui.add(egui::Label::new(RichText::new(abreger(&b.description, 110)).size(13.0).color(th.faible)).wrap());
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for (ic, nom) in badges_outils(b) {
                                    pastille(ui, &th, &format!("{ic} {nom}"), th.secondaire);
                                }
                                if b.outils.is_empty() {
                                    pastille(ui, &th, "💬 Discussion", th.secondaire);
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if bouton_accent(ui, &th, "💬 Discuter").clicked() {
                                    ouvrir = Some(b.id.clone());
                                }
                                if ui.add(egui::Button::new("✏").min_size(egui::vec2(30.0, 30.0)).corner_radius(th.r(10))).on_hover_text("Modifier").clicked() {
                                    editer = Some(b.id.clone());
                                }
                                let bloque = local && (occupe || limite);
                                let r = ui.add_enabled(!bloque, egui::Button::new("▶").min_size(egui::vec2(30.0, 30.0)).corner_radius(th.r(10)));
                                let r = if bloque { r.on_disabled_hover_text(INFO_CLE_API) } else { r.on_hover_text("Faire un tour de veille maintenant (résultat dans « Pour toi »)") };
                                if r.clicked() {
                                    tour = Some(b.id.clone());
                                }
                            });
                        });
                    }
                });
                ui.add_space(12.0);
            }
        });
        if let Some(id) = ouvrir {
            self.ouvrir_bot(&id);
        }
        if let Some(id) = editer {
            if let Some(b) = self.bot_par_id(&id).cloned() {
                self.bots.edition = Some(Edition { brouillon: b, onglet: 1, nouveau: false, ..Default::default() });
                self.bots.vue = VueBots::Editeur;
            }
        }
        if let Some(id) = tour {
            let consigne = self.autos.iter().find(|a| a.bot == id).map(|a| a.consigne.clone()).unwrap_or_default();
            if self.lancer_flux_bot(ctx, &id, &consigne) {
                self.notifier("Tour de veille lancé : la proposition arrivera dans « Pour toi ».");
            }
        }
    }

    fn pour_toi(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        let now = maintenant_ms();
        ui.label(RichText::new("Ce que tes bots ont préparé pour toi. Les bots planifiés tournent tout seuls ; tu gardes le dernier mot.").color(th.faible));
        ui.add_space(6.0);
        let local = self.mode_local();
        ui.horizontal(|ui| {
            let planifies: Vec<String> = self.bots.bots.iter().filter(|b| b.planifie()).map(|b| b.id.clone()).collect();
            let bloque = local && (self.bots.actifs > 0 || !bots::flux_autorise(true, self.bots.flux.derniere_exec_ms, now));
            let r = ui.add_enabled(!bloque && !planifies.is_empty(), egui::Button::new("↻ Lancer un tour maintenant").corner_radius(th.r(10)));
            let r = if bloque { r.on_disabled_hover_text(INFO_CLE_API) } else if planifies.is_empty() { r.on_disabled_hover_text("Planifie un bot (éditeur, onglet Configurer) pour qu'il tourne tout seul") } else { r };
            if r.clicked() {
                for id in planifies {
                    let consigne = self.autos.iter().find(|a| a.bot == id).map(|a| a.consigne.clone()).unwrap_or_default();
                    self.lancer_flux_bot(ctx, &id, &consigne);
                    if local {
                        break;
                    }
                }
            }
            if self.bots.actifs > 0 {
                ui.label(RichText::new("⏳ un bot réfléchit…").color(th.avert).size(12.5));
            }
            let (l, d) = (self.bots.flux.derniere_exec_ms, self.bots.flux.derniere_exec_ms);
            if l > 0 && d > 0 {
                ui.label(RichText::new(format!("Dernier tour : {}", il_y_a(l))).color(th.faible).size(12.5));
            }
        });
        ui.add_space(8.0);
        let mut reponse: Option<(u64, Reponse)> = None;
        let mut bascule: Option<u64> = None;
        let nouvelles: Vec<Carte> = self.bots.flux.cartes.iter().filter(|c| c.est_nouvelle(now)).cloned().collect();
        let autres: Vec<Carte> = self.bots.flux.cartes.iter().filter(|c| !c.est_nouvelle(now)).cloned().collect();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(760.0);
            if nouvelles.is_empty() {
                carte_cadre(ui, &th, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Rien de nouveau pour l'instant").strong().size(16.0));
                    ui.label(RichText::new("Planifie un bot (✏ puis « Planifier ») ou lance un tour avec ▶ dans la galerie : ses propositions apparaîtront ici.").color(th.faible));
                });
            }
            for c in &nouvelles {
                self.carte_flux(ui, c, true, &mut reponse, &mut bascule);
                ui.add_space(10.0);
            }
            if !autres.is_empty() {
                let ouvert = self.bots.traites_ouverts;
                if ui.add(egui::Button::new(RichText::new(format!("{} Déjà traité ({})", if ouvert { "▾" } else { "▸" }, autres.len())).color(th.faible)).frame(false)).clicked() {
                    self.bots.traites_ouverts = !ouvert;
                }
                if self.bots.traites_ouverts {
                    for c in &autres {
                        self.carte_flux(ui, c, false, &mut reponse, &mut bascule);
                        ui.add_space(8.0);
                    }
                }
            }
        });
        if let Some(id) = bascule {
            if !self.bots.pourquoi.remove(&id) {
                self.bots.pourquoi.insert(id);
            }
        }
        if let Some((id, r)) = reponse {
            self.repondre_carte(ctx, id, r);
        }
    }

    fn carte_flux(&self, ui: &mut egui::Ui, c: &Carte, actif: bool, reponse: &mut Option<(u64, Reponse)>, bascule: &mut Option<u64>) {
        let th = self.theme;
        egui::Frame::new()
            .fill(th.carte)
            .stroke(Stroke::new(1.0, if actif { c32(c.couleur).gamma_multiply(0.8) } else { th.bordure }))
            .corner_radius(th.r(16))
            .shadow(if th.ombres_fortes { th.ombre_douce(14) } else { egui::Shadow::NONE })
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    avatar_bot(ui, &c.emoji, c.couleur, 34.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&c.bot_nom).strong().size(13.5));
                        ui.label(RichText::new(il_y_a(c.cree_ms)).size(11.5).color(th.faible));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if c.action.is_some() {
                            let col = match c.niveau.as_str() {
                                "Dangereux" => th.danger,
                                "Modifier" => th.avert,
                                _ => th.succes,
                            };
                            pastille(ui, &th, &format!("Risque : {}", c.niveau), col);
                        }
                        match c.etat {
                            EtatCarte::Accepte => pastille(ui, &th, "✅ Accepté", th.succes),
                            EtatCarte::PlusTard => pastille(ui, &th, "⏳ Plus tard", th.avert),
                            EtatCarte::Refuse => pastille(ui, &th, "❌ Refusé", th.danger),
                            EtatCarte::AgiSeul => pastille(ui, &th, "🤖 Fait par le bot", th.accent_txt),
                            EtatCarte::Nouveau => {}
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(RichText::new(&c.titre).strong().size(17.0));
                if !c.contenu.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&c.contenu).size(14.0)).wrap());
                }
                if let Some(a) = &c.action {
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(format!("Action prévue : {} {}", a.outil, abreger(&a.args.to_string(), 120))).monospace().size(11.5).color(th.faible)).wrap());
                }
                if !c.resultat.is_empty() {
                    ui.add(egui::Label::new(RichText::new(format!("Résultat : {}", abreger(&c.resultat, 200))).size(12.5).color(th.succes)).wrap());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if actif {
                        if bouton_accent(ui, &th, "Oui, fais-le").clicked() {
                            *reponse = Some((c.id, Reponse::Oui));
                        }
                        if ui.add(egui::Button::new("Plus tard").min_size(egui::vec2(0.0, 30.0)).corner_radius(th.r(10))).clicked() {
                            *reponse = Some((c.id, Reponse::PlusTard));
                        }
                        if ui.add(egui::Button::new("Non").min_size(egui::vec2(0.0, 30.0)).corner_radius(th.r(10))).clicked() {
                            *reponse = Some((c.id, Reponse::Non));
                        }
                    }
                    let ouvert = self.bots.pourquoi.contains(&c.id);
                    if ui.add(egui::Button::new(RichText::new(if ouvert { "Pourquoi ? ▾" } else { "Pourquoi ? ▸" }).color(th.accent_txt)).frame(false)).clicked() {
                        *bascule = Some(c.id);
                    }
                });
                if self.bots.pourquoi.contains(&c.id) {
                    egui::Frame::new().fill(th.fond.gamma_multiply(0.5)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(if c.pourquoi.is_empty() { "Le bot n'a pas détaillé son raisonnement." } else { &c.pourquoi }).size(13.0).color(th.faible)).wrap());
                    });
                }
            });
    }

    fn journal_decisions(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        ui.label(RichText::new("Chaque décision d'un bot : quoi, pourquoi, quel bot, résultat. ↩ annule quand c'est possible.").color(th.faible));
        ui.add_space(8.0);
        let mut annuler: Option<u64> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(900.0);
            if self.bots.decisions.is_empty() {
                ui.label(RichText::new("Aucune décision pour l'instant.").color(th.faible));
            }
            for e in self.bots.decisions.iter().rev() {
                carte_cadre(ui, &th, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&e.heure).monospace().size(12.0).color(th.accent_txt));
                        ui.label(RichText::new(format!("{} {}", e.emoji, e.bot)).strong());
                        let col = match e.statut {
                            StatutDecision::Fait | StatutDecision::Accepte => th.succes,
                            StatutDecision::Propose => th.accent_txt,
                            StatutDecision::Refuse | StatutDecision::Echec => th.danger,
                            StatutDecision::Annule => th.faible,
                        };
                        pastille(ui, &th, e.statut.libelle(), col);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if e.annulation.is_some() && ui.button("↩ Annuler").on_hover_text("Défaire cette action").clicked() {
                                annuler = Some(e.id);
                            }
                        });
                    });
                    ui.add(egui::Label::new(RichText::new(format!("Quoi : {}", abreger(&e.quoi, 220))).size(13.5)).wrap());
                    if !e.pourquoi.is_empty() {
                        ui.add(egui::Label::new(RichText::new(format!("Pourquoi : {}", abreger(&e.pourquoi, 260))).size(12.5).color(th.faible)).wrap());
                    }
                    if !e.resultat.is_empty() {
                        ui.add(egui::Label::new(RichText::new(format!("Résultat : {}", abreger(&e.resultat, 260))).size(12.5).color(th.faible)).wrap());
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(id) = annuler {
            self.annuler_decision(id);
        }
    }

    // ------------------------------------------------------------ l'éditeur

    fn editeur(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        let Some(mut e) = self.bots.edition.take() else {
            self.bots.vue = VueBots::Galerie;
            return;
        };
        let mut fermer = false;
        let mut enregistrer = false;
        let mut supprimer = false;
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(RichText::new("←  Galerie").color(th.secondaire)).frame(false)).clicked() {
                fermer = true;
            }
            ui.label(RichText::new(if e.nouveau { "Créer un bot".to_string() } else { format!("Modifier {} {}", e.brouillon.emoji, e.brouillon.nom) }).size(22.0).strong());
            let items = [("Créer".to_string(), "0", None), ("Configurer".to_string(), "1", None)];
            if let Some(o) = segments(ui, &th, &items, &e.onglet.to_string()) {
                e.onglet = o.parse().unwrap_or(0);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if bouton_accent(ui, &th, "💾 Enregistrer").clicked() {
                    enregistrer = true;
                }
                if ui.button("Annuler").clicked() {
                    fermer = true;
                }
                if !e.nouveau && ui.button("⬇ Exporter").on_hover_text("Exporter ce bot en .json").clicked() {
                    if let Some(p) = crate::dialogues::enregistrer("Exporter le bot", "Bot Jarvis (*.json)|*.json", &format!("{}.json", e.brouillon.id), "json") {
                        match bots::exporter(&e.brouillon, &p) {
                            Ok(()) => e.message = format!("Bot exporté dans {}", p.display()),
                            Err(er) => e.message = er,
                        }
                    }
                }
            });
        });
        ui.add_space(8.0);
        let total = ui.available_width();
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let gauche = (total * 0.58).max(380.0);
            ui.allocate_ui_with_layout(egui::vec2(gauche, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(gauche);
                egui::ScrollArea::vertical().id_salt("editeur_gauche").auto_shrink([false, false]).show(ui, |ui| {
                    if e.onglet == 0 {
                        self.onglet_creer(ui, ctx, &mut e);
                    } else {
                        self.onglet_configurer(ui, &mut e, &mut supprimer);
                    }
                    if !e.message.is_empty() {
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(RichText::new(&e.message).color(th.avert).size(13.0)).wrap());
                    }
                    ui.add_space(30.0);
                });
            });
            let droite = (total - gauche - 16.0).max(260.0);
            ui.allocate_ui_with_layout(egui::vec2(droite, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(droite);
                self.apercu(ui, ctx, &mut e);
            });
        });
        if enregistrer {
            self.bots.edition = Some(e);
            self.enregistrer_bot_edite();
        } else if supprimer {
            let id = e.brouillon.id.clone();
            self.supprimer_bot_id(&id);
        } else if fermer {
            self.bots.edition = None;
            self.bots.vue = VueBots::Galerie;
        } else {
            self.bots.edition = Some(e);
        }
    }

    fn onglet_creer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, e: &mut Edition) {
        let th = self.theme;
        ui.label(RichText::new("Décris ton bot en langage naturel").strong().size(17.0));
        ui.label(RichText::new("Dis ce qu'il doit faire, pour qui, avec quel ton. Le modèle remplit toute la configuration (nom, instructions, outils, autonomie…), que tu pourras ajuster dans « Configurer ».").color(th.faible).size(13.0));
        ui.add_space(8.0);
        ui.add(egui::TextEdit::multiline(&mut e.description).hint_text("Ex. : un bot qui surveille chaque matin les nouveautés Rust et me propose un résumé de 3 lignes…").desired_rows(7).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)));
        ui.add_space(8.0);
        let occupe = e.generation.is_some();
        ui.horizontal(|ui| {
            let vide = e.description.trim().is_empty();
            if ui.add_enabled(!vide && !occupe, egui::Button::new(RichText::new(if occupe { "⏳ Génération…" } else { "✨ Générer la configuration" }).strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10)).min_size(egui::vec2(0.0, 32.0))).clicked() {
                let id = bots_run::nouvel_id();
                e.generation = Some(id);
                e.message.clear();
                let c = self.contexte_bots(ctx);
                bots_run::lancer_generation(c, id, e.description.clone(), self.bots.catalogue_outils.clone());
            }
            if ui.button("Passer à « Configurer »").clicked() {
                e.onglet = 1;
            }
        });
        if e.sans_modele {
            ui.add_space(8.0);
            egui::Frame::new().fill(th.avert.gamma_multiply(0.15)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                ui.label(RichText::new("Aucun modèle n'est disponible pour générer la configuration (pas de clé API, serveur local éteint ?).").color(th.avert));
                ui.label(RichText::new("Remplis le bot toi-même dans l'onglet « Configurer », ou ajoute une clé dans Réglages.").color(th.faible).size(12.5));
                if ui.button("Aller à « Configurer »").clicked() {
                    e.onglet = 1;
                    e.sans_modele = false;
                }
            });
        }
        if e.generation.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn onglet_configurer(&mut self, ui: &mut egui::Ui, e: &mut Edition, supprimer: &mut bool) {
        let th = self.theme;
        let b = &mut e.brouillon;
        let titre = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(10.0);
            ui.label(RichText::new(t).strong().size(15.5));
        };
        ui.label(RichText::new("Identité").strong().size(15.5));
        ui.horizontal(|ui| {
            avatar_bot(ui, &b.emoji, b.couleur, 40.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut b.nom).hint_text("Nom du bot").desired_width(200.0));
                    ui.add(egui::TextEdit::singleline(&mut b.emoji).hint_text("😀").desired_width(46.0));
                    ui.color_edit_button_srgb(&mut b.couleur).on_hover_text("Couleur de l'avatar");
                });
            });
        });
        ui.add(egui::TextEdit::multiline(&mut b.description).hint_text("Description courte (affichée dans la galerie)").desired_rows(2).desired_width(f32::INFINITY));
        titre(ui, "Comportement");
        ui.label(RichText::new("Instructions (prompt système)").size(12.5).color(th.faible));
        ui.add(egui::TextEdit::multiline(&mut b.instructions).hint_text("Tu es… Tu dois… Tu ne dois jamais…").desired_rows(7).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 6)));
        ui.add_space(4.0);
        let fs = crate::fournisseurs::construire(&self.reglages, &self.coffre);
        ui.horizontal(|ui| {
            ui.label("Fournisseur");
            egui::ComboBox::from_id_salt("bot_fournisseur")
                .selected_text(if b.fournisseur == "auto" { "Auto".to_string() } else { fs.iter().find(|f| f.id() == b.fournisseur).map(|f| f.nom().to_string()).unwrap_or_else(|| b.fournisseur.clone()) })
                .width(170.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(b.fournisseur == "auto", "Auto").clicked() {
                        b.fournisseur = "auto".into();
                        b.modele.clear();
                    }
                    for f in &fs {
                        if ui.selectable_label(b.fournisseur == f.id(), f.nom()).clicked() {
                            b.fournisseur = f.id().to_string();
                            b.modele.clear();
                        }
                    }
                });
            ui.label("Modèle");
            let liste: Vec<String> = if b.fournisseur == "auto" { Vec::new() } else { self.modeles.lock().ok().and_then(|m| m.get(&b.fournisseur).cloned()).filter(|l| !l.is_empty()).unwrap_or_else(|| crate::modeles::liste_ou_secours(&b.fournisseur)) };
            egui::ComboBox::from_id_salt("bot_modele").selected_text(if b.modele.is_empty() { "(par défaut)".to_string() } else { abreger(&b.modele, 30) }).width(220.0).show_ui(ui, |ui| {
                if ui.selectable_label(b.modele.is_empty(), "(par défaut)").clicked() {
                    b.modele.clear();
                }
                for m in &liste {
                    if ui.selectable_label(*m == b.modele, m).clicked() {
                        b.modele = m.clone();
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Réflexion");
            let items: Vec<(String, &str, Option<String>)> = crate::reflexion::TOUS.iter().map(|n| (n.libelle().to_string(), n.id(), None)).collect();
            if let Some(n) = segments(ui, &th, &items, &b.reflexion) {
                b.reflexion = n;
            }
        });
        titre(ui, "Outils autorisés");
        ui.label(RichText::new("Un sous-ensemble du registre d'outils. Sans outil, le bot ne fait que discuter.").size(12.5).color(th.faible));
        for (nom, desc, niveau) in &self.bots.catalogue_outils {
            let mut coche = b.outils.contains(nom);
            let col = match niveau {
                Niveau::Lire => th.succes,
                Niveau::Modifier => th.avert,
                Niveau::Dangereux => th.danger,
            };
            ui.horizontal(|ui| {
                if ui.checkbox(&mut coche, RichText::new(nom).monospace().size(12.5)).changed() {
                    if coche {
                        b.outils.push(nom.clone());
                    } else {
                        b.outils.retain(|o| o != nom);
                    }
                }
                ui.label(RichText::new(niveau.libelle()).size(11.5).color(col));
                ui.add(egui::Label::new(RichText::new(abreger(desc, 70)).size(11.5).color(th.faible)));
            });
        }
        titre(ui, "Fichiers de connaissance");
        ui.label(RichText::new(format!("Texte, Markdown ou code. Injectés dans le contexte, {} caractères au plus par fichier ({} au total). Tu peux aussi déposer des fichiers sur la fenêtre.", bots::LIMITE_FICHIER, bots::LIMITE_TOTAL)).size(12.5).color(th.faible));
        let mut retirer: Option<usize> = None;
        for (i, k) in b.connaissances.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("📄 {}", k.nom)).size(13.0));
                ui.label(RichText::new(format!("{} car.{}", k.contenu.chars().count(), if k.tronque { " (tronqué)" } else { "" })).size(11.5).color(th.faible));
                if ui.small_button("✕").clicked() {
                    retirer = Some(i);
                }
            });
        }
        if let Some(i) = retirer {
            b.connaissances.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button("📂 Ajouter un fichier…").clicked() {
                if let Some(p) = crate::dialogues::ouvrir("Ajouter un fichier de connaissance", "Texte et code|*.txt;*.md;*.rs;*.py;*.js;*.ts;*.json;*.toml;*.yaml;*.yml;*.csv;*.html;*.css;*.c;*.h;*.cpp;*.java;*.cs;*.go;*.sh;*.ps1;*.xml;*.log|Tous les fichiers|*.*") {
                    match bots::lire_connaissance(&p) {
                        Ok(k) => b.connaissances.push(k),
                        Err(er) => e.message = er,
                    }
                }
            }
            ui.add(egui::TextEdit::singleline(&mut e.chemin_connaissance).hint_text("ou colle un chemin").desired_width(180.0));
            if ui.button("Ajouter").clicked() && !e.chemin_connaissance.trim().is_empty() {
                match bots::lire_connaissance(std::path::Path::new(e.chemin_connaissance.trim().trim_matches('"'))) {
                    Ok(k) => {
                        b.connaissances.push(k);
                        e.chemin_connaissance.clear();
                    }
                    Err(er) => e.message = er,
                }
            }
        });
        titre(ui, "Phrases d'amorce");
        for (i, a) in b.amorces.iter_mut().enumerate() {
            ui.add(egui::TextEdit::singleline(a).hint_text(format!("Amorce {}", i + 1)).desired_width(f32::INFINITY));
        }
        while b.amorces.len() < 4 {
            b.amorces.push(String::new());
        }
        titre(ui, "Autonomie");
        for a in bots::AUTONOMIES {
            ui.horizontal(|ui| {
                if ui.radio_value(&mut b.autonomie, a, RichText::new(a.libelle()).strong()).clicked() {}
                ui.label(
                    RichText::new(match a {
                        Autonomie::Propose => "toujours une carte « Pour toi »",
                        Autonomie::Petites => "agit seul pour lire et modifier, propose le dangereux",
                        Autonomie::Tout => "agit, mais reste soumis au mode d'autorisation global",
                    })
                    .size(12.0)
                    .color(th.faible),
                );
            });
        }
        titre(ui, "Planning (optionnel, relié aux Automatisations)");
        let mut planifie = b.planning.is_some();
        if ui.checkbox(&mut planifie, "Ce bot tourne tout seul et alimente « Pour toi »").changed() {
            b.planning = if planifie { Some(bots::Planning::default()) } else { None };
        }
        if let Some(p) = b.planning.as_mut() {
            ui.checkbox(&mut p.actif, "Actif");
            reglages_pages::frequence_form(ui, &mut p.frequence);
            ui.label(RichText::new("Le moteur d'automatisations vérifie toutes les 30 s ; une entrée « Bot … » apparaît dans Réglages > Automatisations.").size(12.0).color(th.faible));
        }
        if !e.nouveau && !b.fourni {
            ui.add_space(14.0);
            if e.confirmer_suppression {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Supprimer ce bot définitivement ?").color(th.danger));
                    if ui.button("Oui, supprimer").clicked() {
                        *supprimer = true;
                    }
                    if ui.button("Non").clicked() {
                        e.confirmer_suppression = false;
                    }
                });
            } else if ui.button(RichText::new("🗑 Supprimer ce bot").color(th.danger)).clicked() {
                e.confirmer_suppression = true;
            }
        } else if !e.nouveau {
            ui.add_space(14.0);
            if ui.button(RichText::new("🗑 Supprimer ce bot fourni").color(th.danger)).clicked() {
                *supprimer = true;
            }
        }
    }

    /// À droite : discuter en direct avec le bot en cours d'édition (outils en lecture seule).
    fn apercu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, e: &mut Edition) {
        let th = self.theme;
        egui::Frame::new().fill(th.panneau).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(14)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height((ui.available_height() - 30.0).max(300.0));
            ui.horizontal(|ui| {
                avatar_bot(ui, &e.brouillon.emoji, e.brouillon.couleur, 30.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("Aperçu · {}", e.brouillon.nom)).strong());
                    ui.label(RichText::new("Discute avec le bot en cours d'édition (outils en lecture seule)").size(11.5).color(th.faible));
                });
            });
            ui.separator();
            let reste = (ui.available_height() - 110.0).max(140.0);
            egui::ScrollArea::vertical().id_salt("apercu_fil").max_height(reste).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if e.apercu.is_empty() {
                    ui.label(RichText::new("Écris un message pour essayer le bot, ou clique une amorce :").color(th.faible).size(13.0));
                    for a in e.brouillon.amorces_utiles().into_iter().map(String::from).collect::<Vec<_>>() {
                        if ui.add(egui::Button::new(RichText::new(abreger(&a, 46)).size(12.5)).corner_radius(th.r(12))).clicked() {
                            e.apercu_saisie = a;
                        }
                    }
                }
                for (role, texte) in &e.apercu {
                    if role == "user" {
                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                            egui::Frame::new().fill(th.bulle_user).corner_radius(th.r(12)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.set_max_width(ui.available_width() * 0.85);
                                ui.add(egui::Label::new(RichText::new(texte).color(th.texte_user).size(13.5)).wrap());
                            });
                        });
                    } else {
                        egui::Frame::new().fill(th.bulle_ia).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(12)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if texte.is_empty() {
                                ui.label(RichText::new("réfléchit…").color(th.faible).size(13.0));
                            } else {
                                crate::markdown::afficher(ui, texte, &th, e.apercu_id.is_some(), 0.0);
                            }
                        });
                    }
                    ui.add_space(4.0);
                }
            });
            ui.separator();
            let occupe = e.apercu_id.is_some();
            let r = ui.add(egui::TextEdit::multiline(&mut e.apercu_saisie).desired_rows(2).desired_width(f32::INFINITY).hint_text("Écris au bot…"));
            let entree = r.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
            if entree {
                ctx.input_mut(|i| i.events.retain(|ev| !matches!(ev, egui::Event::Key { key: egui::Key::Enter, .. })));
            }
            ui.horizontal(|ui| {
                let vide = e.apercu_saisie.trim().is_empty();
                if (ui.add_enabled(!vide && !occupe, egui::Button::new("Envoyer ➤").corner_radius(th.r(10))).clicked() || (entree && !vide && !occupe)) && !vide && !occupe {
                    let texte = e.apercu_saisie.trim().to_string();
                    e.apercu_saisie.clear();
                    e.apercu.push(("user".into(), texte));
                    let messages = e.apercu.clone();
                    e.apercu.push(("assistant".into(), String::new()));
                    let id = bots_run::nouvel_id();
                    e.apercu_id = Some(id);
                    let mut bot = e.brouillon.clone();
                    bot.normaliser();
                    let c = self.contexte_bots(ctx);
                    bots_run::lancer_apercu(c, id, bot, messages, Arc::new(AtomicBool::new(false)));
                }
                if ui.button("Effacer").clicked() {
                    e.apercu.clear();
                }
                if occupe {
                    ui.label(RichText::new("⏳").color(th.avert));
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                }
            });
        });
    }

    // ------------------------------------------------------------ fenêtre du conseil

    pub fn fenetre_conseil(&mut self, ctx: &egui::Context) {
        let Some(c) = self.bots.conseil.as_ref() else { return };
        if !c.ouvert {
            return;
        }
        let th = self.theme;
        let local = self.mode_local();
        let mut ouvert = true;
        let question = c.question.clone();
        let avis: Vec<Option<(String, Option<Vote>)>> = c.avis.to_vec();
        egui::Window::new("🏛 Conseil des bots").open(&mut ouvert).collapsible(false).resizable(true).default_width(860.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_min_width(780.0);
            ui.add(egui::Label::new(RichText::new(format!("Question : {}", abreger(&question, 300))).strong().size(14.5)).wrap());
            ui.label(RichText::new(if local { "Mode Local : les membres donnent leur avis l'un après l'autre, en version courte." } else { "Les trois membres réfléchissent en parallèle." }).size(12.0).color(th.faible));
            ui.add_space(8.0);
            ui.columns(3, |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    let (nom, emoji, _) = bots::MEMBRES[i];
                    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(14)).inner_margin(egui::Margin::same(12)).show(col, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(170.0);
                        ui.horizontal(|ui| {
                            let couleur = [[59, 130, 246], [236, 72, 153], [245, 158, 11]][i];
                            avatar_bot(ui, emoji, couleur, 32.0);
                            ui.label(RichText::new(nom).strong().size(16.0));
                        });
                        ui.add_space(4.0);
                        match &avis[i] {
                            None => {
                                ui.label(RichText::new("⏳ réfléchit…").color(th.faible));
                            }
                            Some((texte, vote)) => {
                                match vote {
                                    Some(Vote::Pour) => pastille(ui, &th, "👍 Pour", th.succes),
                                    Some(Vote::Contre) => pastille(ui, &th, "👎 Contre", th.danger),
                                    Some(Vote::Abstention) => pastille(ui, &th, "⚖ Abstention", th.avert),
                                    None => pastille(ui, &th, "— pas de vote", th.faible),
                                }
                                ui.add_space(4.0);
                                ui.add(egui::Label::new(RichText::new(texte).size(13.0)).wrap());
                            }
                        }
                    });
                }
            });
            ui.add_space(10.0);
            let votes: Vec<Option<Vote>> = avis.iter().map(|a| a.as_ref().and_then(|x| x.1)).collect();
            if avis.iter().all(|a| a.is_some()) {
                let (texte, v) = bots::verdict(&votes);
                let col = match v {
                    Some(Vote::Pour) => th.succes,
                    Some(Vote::Contre) => th.danger,
                    _ => th.avert,
                };
                egui::Frame::new().fill(col.gamma_multiply(0.16)).stroke(Stroke::new(1.0, col)).corner_radius(th.r(12)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(texte).strong().size(15.5).color(col));
                    ui.label(RichText::new("Le conseil donne un avis, la décision reste la tienne.").size(12.0).color(th.faible));
                });
            } else {
                ui.label(RichText::new("Le verdict arrive quand les trois ont voté…").color(th.faible));
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
        });
        if !ouvert {
            if let Some(c) = self.bots.conseil.as_mut() {
                c.ouvert = false;
            }
        }
    }
}

// ================================================================= démonstration (captures d'écran)

/// Données de démonstration, uniquement en mémoire : `JarvisStudio.exe --demo-bots galerie|editeur|flux|journal|conseil|chat|sousagent`.
pub fn demo(app: &mut App, ctx: &egui::Context, vue: &str) {
    use crate::bots::{ActionBot, Annulation};
    app.reglages.assistant_fait = true;
    let now = maintenant_ms();
    let fournis = bots::bots_fournis();
    let carte = |i: usize, id: u64, titre: &str, contenu: &str, pourquoi: &str, outil: Option<(&str, &str)>, niveau: &str, etat: EtatCarte, il_y_a_min: u64| {
        let b = &fournis[i];
        Carte {
            id,
            bot_id: b.id.clone(),
            bot_nom: b.nom.clone(),
            emoji: b.emoji.clone(),
            couleur: b.couleur,
            titre: titre.into(),
            contenu: contenu.into(),
            pourquoi: pourquoi.into(),
            action: outil.map(|(o, a)| ActionBot { outil: o.into(), args: serde_json::from_str(a).unwrap_or_default() }),
            niveau: niveau.into(),
            etat,
            cree_ms: now.saturating_sub(il_y_a_min * 60_000),
            ..Default::default()
        }
    };
    app.bots.flux.cartes = vec![
        carte(0, 1, "Rust 1.94 vient de sortir", "La version stable apporte de nouvelles API de la bibliothèque standard et des diagnostics plus clairs. Je peux résumer les notes de version en 5 lignes.", "Tu suis Rust de près : tu as accepté 3 veilles sur ce sujet. La source officielle (releases) a changé ce matin.", Some(("web_lire", "{\"url\":\"https://doc.rust-lang.org/stable/releases.html\"}")), "Lire", EtatCarte::Nouveau, 12),
        carte(1, 2, "Ranger tes Téléchargements", "42 fichiers PDF et images traînent depuis plus de 30 jours. Je propose de les déplacer dans Documents\\Archives.", "Le dossier dépasse 2 Go. Tu as refusé la suppression automatique : je ne propose donc qu'un rangement, réversible.", Some(("fichiers_deplacer", "{\"source\":\"Téléchargements\\\\factures.pdf\",\"destination\":\"Archives\\\\factures.pdf\"}")), "Modifier", EtatCarte::Nouveau, 95),
        carte(5, 3, "Ta journée de demain", "3 tâches en retard et 2 rappels demain matin. Je te propose un planning : rappels à 9 h, tâches longues l'après-midi.", "Tes habitudes montrent que tu avances mieux le matin sur les tâches courtes.", None, "Lire", EtatCarte::Nouveau, 180),
        carte(4, 4, "Retenir : ta préférence pour les réponses courtes", "Tu as demandé trois fois des réponses courtes cette semaine.", "Trois occurrences en 7 jours.", None, "Lire", EtatCarte::Accepte, 1500),
        carte(2, 5, "Vider le dossier Temp", "Suppression des fichiers temporaires de plus de 7 jours.", "Libère 1,2 Go.", Some(("powershell", "{\"commande\":\"Remove-Item $env:TEMP\\\\* -Recurse\"}")), "Dangereux", EtatCarte::Refuse, 2000),
    ];
    let dec = |i: usize, quoi: &str, pourquoi: &str, resultat: &str, statut: StatutDecision, annul: bool, min: u64| EntreeDecision {
        id: now + min,
        quand_ms: now - min * 60_000,
        heure: format!("{:02}:{:02}", (9 + min / 60) % 24, min % 60),
        bot_id: fournis[i].id.clone(),
        bot: fournis[i].nom.clone(),
        emoji: fournis[i].emoji.clone(),
        quoi: quoi.into(),
        pourquoi: pourquoi.into(),
        resultat: resultat.into(),
        statut,
        annulation: annul.then(|| Annulation::RestaurerFichier { chemin: "C:\\demo\\notes.txt".into(), ancien: Some("ancien".into()) }),
    };
    app.bots.decisions = vec![
        dec(0, "Lire les notes de version de Rust", "Petite chose (Lire) : le bot agit seul", "Page lue, 3 sources", StatutDecision::Fait, false, 50),
        dec(1, "Écrire notes.txt (résumé de la veille)", "Petite chose (Modifier) : le bot agit seul", "Fichier écrit (412 caractères)", StatutDecision::Fait, true, 35),
        dec(2, "Vider le dossier Temp", "Dangereux : le bot propose, tu décides", "tu as dit non : le bot s'en souviendra", StatutDecision::Refuse, false, 20),
        dec(5, "Ta journée de demain", "Propose seulement : carte « Pour toi »", "en attente de ta réponse (carte « Pour toi »)", StatutDecision::Propose, false, 5),
    ];
    let avis = |t: &str, v: Vote| Some((t.to_string(), Some(v)));
    app.bots.conseil = Some(Conseil {
        id: 1,
        question: "Un agent veut exécuter l'action dangereuse « fichiers_supprimer » : {\"chemin\":\"C:\\\\Projets\\\\anciens\"}. Faut-il l'autoriser ?".into(),
        avis: [
            avis("La suppression envoie à la corbeille, mais le dossier contient 14 projets dont certains récents. Je demande une sauvegarde avant.", Vote::Contre),
            avis("Plutôt que supprimer, on pourrait archiver en .zip : même gain de place, zéro risque.", Vote::Abstention),
            avis("Le dossier n'a pas été touché depuis 2 ans : le gain est réel (3,4 Go) et la corbeille permet de revenir en arrière.", Vote::Pour),
        ],
        ouvert: vue == "conseil",
    });
    app.reglages.mode_app = "bots".into();
    match vue {
        "editeur" => {
            let mut b = fournis[0].clone();
            b.planning = Some(bots::Planning::default());
            b.connaissances = vec![bots::Connaissance { nom: "sources-fiables.md".into(), contenu: "x".repeat(1800), tronque: false }];
            app.bots.vue = VueBots::Editeur;
            app.bots.edition = Some(Edition {
                brouillon: b,
                onglet: 1,
                apercu: vec![
                    ("user".into(), "Trouve la dernière version stable de Rust".into()),
                    ("assistant".into(), "La dernière version stable est **Rust 1.94** [1]. Elle apporte de nouvelles API de la bibliothèque standard.\n\n- Source : notes de version officielles".into()),
                ],
                ..Default::default()
            });
        }
        "creer" => {
            app.bots.vue = VueBots::Editeur;
            app.bots.edition = Some(Edition { brouillon: Bot::default(), nouveau: true, onglet: 0, description: "Un bot qui surveille chaque matin les nouveautés Rust et me propose un résumé de 3 lignes, sans jamais rien modifier.".into(), sans_modele: true, ..Default::default() });
        }
        "flux" => app.bots.vue = VueBots::PourToi,
        "journal" => app.bots.vue = VueBots::Journal,
        "chat" | "sousagent" => {
            app.reglages.mode_app = "agent".into();
            let b = fournis[0].clone();
            app.ouvrir_bot(&b.id);
            let heure = "10:42".to_string();
            if vue == "chat" {
                let i = app.index_conv(app.actuelle).unwrap_or(0);
                app.convs[i].messages = vec![
                    Message { id: 1, role: "user".into(), contenu: "Trouve la dernière version stable de Rust".into(), heure: heure.clone(), ..Default::default() },
                    Message { id: 2, role: "assistant".into(), contenu: "La dernière version stable est **Rust 1.94** [1].".into(), heure, fournisseur: "Démo".into(), modele: "sans IA".into(), local: true, ..Default::default() },
                ];
            } else {
                app.reglages.mode_app = "agent".into();
                let mut c = Conversation::nouvelle();
                c.id = 7;
                c.titre = "Délégation".into();
                c.messages = vec![
                    Message { id: 1, role: "user".into(), contenu: "@Chercheur trouve la dernière version stable de Rust puis @Fichiers liste mon dossier de travail".into(), heure: heure.clone(), ..Default::default() },
                    Message {
                        id: 2,
                        role: "assistant".into(),
                        contenu: "La dernière version stable est **Rust 1.94**, publiée récemment [1].".into(),
                        sous_agent: Some(SousAgent { bot_id: "chercheur".into(), nom: "Chercheur".into(), emoji: "🔎".into(), couleur: fournis[0].couleur, tache: "trouve la dernière version stable de Rust".into(), statut: "ok".into(), duree_s: 14, activite: vec!["🔎 Recherche : dernière version stable de Rust".into(), "🌐 Page : doc.rust-lang.org".into()] }),
                        ..Default::default()
                    },
                    Message {
                        id: 3,
                        role: "assistant".into(),
                        sous_agent: Some(SousAgent { bot_id: "fichiers".into(), nom: "Fichiers".into(), emoji: "📁".into(), couleur: fournis[1].couleur, tache: "liste mon dossier de travail".into(), statut: "en_cours".into(), duree_s: 0, activite: vec!["🛠️ Outil fichiers_lister".into()] }),
                        ..Default::default()
                    },
                ];
                app.bots.deplies.clear();
                app.convs.insert(0, c);
                app.actuelle = 7;
            }
        }
        _ => app.bots.vue = VueBots::Galerie,
    }
    let _ = ctx;
}