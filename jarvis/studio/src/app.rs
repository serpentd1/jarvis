//! La fenêtre principale : 3 colonnes (conversations / chat / contexte), logique d'envoi, de file d'attente et de réception.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, Stroke, TextFormat, text::LayoutJob};

use crate::activite::{Emetteur, EvenementActivite, Ligne, Statut};
use crate::agents;
use crate::automatisations::{self, Automatisation};
use crate::autorisations::{self, Demande, Gestion, ModePermission};
use crate::cles::Coffre;
use crate::contexte;
use crate::fournisseurs::{self, Fournisseur};
use crate::markdown;
use crate::outils::{ConfigOutils, Registre};
use crate::pont_jarvis::Pont;
use crate::reflexion::{self, Niveau as Reflexion};
use crate::reglages_pages::{self, EtatReglages};
use crate::routeur::{self, Evt, Travail};
use crate::stockage::{self, Conversation, Entree, Message, Reglages, Usage};
use crate::theme_jarvis::Suivi;
use crate::themes::{self, Theme};

#[derive(PartialEq, Clone, Copy)]
pub enum Vue {
    Chat,
    Reglages,
}

pub struct Generation {
    pub conv: u64,
    pub msg: u64,
    pub stop: Arc<AtomicBool>,
    pub debut: Instant,
    pub chars_entree: usize,
}

#[derive(Clone)]
pub enum TestEtat {
    EnCours,
    Ok(String),
    Ko(String),
}

pub type Tests = Arc<Mutex<HashMap<String, TestEtat>>>;
pub type Modeles = Arc<Mutex<HashMap<String, Vec<String>>>>;

/// Les commandes « / » de la zone de saisie.
pub const COMMANDES: [(&str, &str); 9] = [
    ("/conseil", "Réunir le conseil des bots sur une question : /conseil <question>"),
    ("/aide", "Liste des commandes"),
    ("/clear", "Vider la conversation"),
    ("/compact", "Résumer l'ancien historique"),
    ("/model", "Choisir le fournisseur et le modèle"),
    ("/reflexion", "Niveau de réflexion : auto, bas, moyen, haut, max"),
    ("/mode", "Mode : chat, agent ou bots"),
    ("/plan", "Passer en mode Plan (lecture seule)"),
    ("/bots", "Ouvrir la galerie de bots"),
];

/// Ce qu'un clic dans le fil demande à l'application (traité après l'affichage).
enum Action {
    Suggestion(String),
    Copier(String),
    Reessayer(usize),
    /// (id du message, texte) : texte vide = annuler l'édition.
    Modifier(u64, String),
    DebutEdition(u64, String),
    ValiderPlan,
    ModifierPlan,
    /// « ▶ Continuer » après un arrêt de l'agent.
    Continuer,
}

pub struct App {
    pub reglages: Reglages,
    pub coffre: Coffre,
    pub convs: Vec<Conversation>,
    pub actuelle: u64,
    pub vue: Vue,
    pub saisie: String,
    pub tx: Sender<Evt>,
    rx: Receiver<Evt>,
    pub generation: Option<Generation>,
    pub autor: Gestion,
    pub pont: Pont,
    pub theme: Theme,
    suivi: Suivi,
    dernier_controle_theme: Instant,
    dwm_essais: u8,
    dwm_indice: usize,
    pub modeles: Modeles,
    pub tests: Tests,
    pub saisie_cle: HashMap<String, String>,
    renommage: Option<(u64, String)>,
    anim: HashMap<u64, Instant>,
    pub confirmer_libre: bool,
    pub tests_auto_faits: bool,
    sale: bool,
    dernier_enregistrement: Instant,
    dernier_id: u64,
    pub(crate) focus_saisie: bool,
    // file d'attente (écrire pendant que Jarvis travaille)
    pub file_attente: Vec<String>,
    boite: Arc<Mutex<VecDeque<String>>>,
    envoi_apres_stop: Option<String>,
    edition: Option<(u64, String)>,
    reflexion_ouverte: HashMap<u64, bool>,
    pub activite: Vec<Ligne>,
    pub onglet_droit: u8,
    pub autos: Vec<Automatisation>,
    auto_en_cours: Option<(u64, u64, u64, Instant)>, // (auto, conv, msg, début)
    derniere_verif_auto: Instant,
    premier_passage_auto: bool,
    notifs: Vec<(String, Instant)>,
    pub usage: Vec<Usage>,
    pub etat_reglages: EtatReglages,
    pub assistant_etape: u8,
    pub compactage: bool,
    /// Le mode Bots : bots, flux « Pour toi », journal des décisions, éditeur, conseil.
    pub bots: crate::bots_ui::EtatBots,
    pub nav: crate::navmodeles_ui::EtatNav,
    pub pc: crate::materiel_ui::EtatPc,
    pub tuto: crate::tuto_nvidia::EtatTuto,
    /// Pont avec le serveur « API Studio » (bouton « Agent » de la barre).
    pub(crate) api: crate::api_app::EtatApi,
    /// La dictée vocale du bouton micro.
    pub(crate) dictee: crate::dictee::Dictee,
}

impl App {
    pub fn new(ctx: &egui::Context) -> App {
        let mut reglages = stockage::charger_reglages();
        let mut convs = stockage::charger_conversations();
        if convs.is_empty() {
            convs.push(Conversation::nouvelle());
        }
        let actuelle = if convs.iter().any(|c| c.id == reglages.derniere_conversation) { reglages.derniere_conversation } else { convs[0].id };
        let mut suivi = Suivi::default();
        suivi.verifier();
        let indice = if reglages.theme_mode == "jarvis" { suivi.indice() } else { reglages.theme_propre };
        let theme = Theme::depuis(indice);
        theme.appliquer(ctx);
        let (tx, rx) = channel();
        let c2 = ctx.clone();
        let pont = Pont::demarrer(move || c2.request_repaint());
        let mut autor = Gestion { tout_autoriser: reglages.tout_autoriser, ..Default::default() };
        autor.toujours = reglages.toujours.iter().cloned().collect();
        autor.base = Some(ModePermission::depuis(&reglages.permission));
        if reglages.mode_app == "bots" {
            reglages.mode_app = "agent".into(); // on ne démarre pas sur la galerie
        }
        let modeles: Modeles = Default::default();
        if let Ok(mut m) = modeles.lock() {
            for d in fournisseurs::catalogue() {
                if d.retire {
                    continue;
                }
                let l = crate::modeles::liste_ou_secours(d.id);
                if !l.is_empty() {
                    m.insert(d.id.to_string(), l);
                }
            }
        }
        let mut app = App {
            reglages,
            coffre: Coffre::charger(),
            convs,
            actuelle,
            vue: Vue::Chat,
            saisie: String::new(),
            tx,
            rx,
            generation: None,
            autor,
            pont,
            theme,
            suivi,
            dernier_controle_theme: Instant::now(),
            dwm_essais: 0,
            dwm_indice: usize::MAX,
            modeles,
            tests: Default::default(),
            saisie_cle: HashMap::new(),
            renommage: None,
            anim: HashMap::new(),
            confirmer_libre: false,
            tests_auto_faits: false,
            sale: false,
            dernier_enregistrement: Instant::now(),
            dernier_id: 0,
            focus_saisie: true,
            file_attente: Vec::new(),
            boite: Default::default(),
            envoi_apres_stop: None,
            edition: None,
            reflexion_ouverte: HashMap::new(),
            activite: Vec::new(),
            onglet_droit: 0,
            autos: automatisations::charger(),
            auto_en_cours: None,
            derniere_verif_auto: Instant::now() - Duration::from_secs(60),
            premier_passage_auto: true,
            notifs: Vec::new(),
            usage: stockage::charger_usage(),
            etat_reglages: EtatReglages::default(),
            assistant_etape: 0,
            compactage: false,
            bots: Default::default(),
            nav: Default::default(),
            pc: Default::default(),
            tuto: Default::default(),
            api: Default::default(),
            dictee: Default::default(),
        };
        app.initialiser_bots();
        app.pc_scanner(ctx);
        // captures d'écran : JARVIS_STUDIO_CAPTURE=pc | modeles
        if let Ok(c) = std::env::var("JARVIS_STUDIO_CAPTURE") {
            app.vue = Vue::Reglages;
            app.etat_reglages.rubrique = if c == "modeles" { reglages_pages::Rubrique::Modeles } else { reglages_pages::Rubrique::IaLocale };
        }
        app
    }

    /// `--demo-bots galerie|editeur|flux|journal|conseil|chat|sousagent` : données de démonstration pour les captures d'écran.
    pub fn demo_bots(&mut self, ctx: &egui::Context, vue: &str) {
        crate::bots_ui::demo(self, ctx, vue);
    }

    /// `--demo-activite` : exécute VRAIMENT une recherche web et la lecture d'une page par les outils (sans IA) pour vérifier l'affichage
    /// (onglet Activité, bloc de recherche, sources). Le texte de la réponse est un texte de démonstration.
    pub fn demo_activite(&mut self, ctx: &egui::Context) {
        self.reglages.assistant_fait = true;
        self.onglet_droit = 1;
        let (id_u, id_a) = (self.id_unique(), self.id_unique());
        let conv_id = self.actuelle;
        let heure = stockage::heure()[..5].to_string();
        if let Some(i) = self.index_conv(conv_id) {
            let c = &mut self.convs[i];
            c.messages.clear();
            c.messages.push(Message { id: id_u, role: "user".into(), contenu: "Cherche sur le web la dernière version stable de Rust et donne la source".into(), heure: heure.clone(), ..Default::default() });
            c.messages.push(Message {
                id: id_a,
                role: "assistant".into(),
                contenu: "(Démonstration sans IA : les outils ci-dessous ont vraiment tourné.) La dernière version stable de Rust est indiquée dans les notes de version officielles [2].".into(),
                heure,
                fournisseur: "Démo".into(),
                modele: "sans IA".into(),
                local: true,
                ..Default::default()
            });
        }
        let em = Emetteur::new(self.tx.clone(), ctx.clone(), conv_id, id_a);
        let cfg = ConfigOutils::construire(&self.reglages, &self.coffre, ModePermission::Demander, em, Arc::new(AtomicBool::new(false)));
        let reg = Registre::standard(&self.pont, cfg);
        std::thread::spawn(move || {
            let lance = |nom: &str, args: serde_json::Value| {
                if let Some(o) = reg.trouver(nom) {
                    let _ = o.executer(&args);
                }
            };
            lance("plan_maj", serde_json::json!({"etapes": [{"texte": "Chercher la dernière version de Rust", "fait": true}, {"texte": "Lire les notes de version officielles", "fait": true}, {"texte": "Rédiger la réponse avec la source", "fait": false}]}));
            lance("web_recherche", serde_json::json!({"requete": "dernière version stable de Rust"}));
            lance("web_lire", serde_json::json!({"url": "https://doc.rust-lang.org/stable/releases.html"}));
            lance("jarvis_etat", serde_json::json!({}));
        });
    }

    // ------------------------------------------------------------ outils internes

    pub(crate) fn id_unique(&mut self) -> u64 {
        let mut id = stockage::maintenant_ms();
        if id <= self.dernier_id {
            id = self.dernier_id + 1;
        }
        self.dernier_id = id;
        id
    }

    pub fn fournisseurs(&self) -> Vec<Box<dyn Fournisseur>> {
        fournisseurs::construire(&self.reglages, &self.coffre)
    }

    pub fn sauver_reglages(&mut self) {
        self.reglages.tout_autoriser = self.autor.tout_autoriser;
        self.reglages.toujours = self.autor.toujours.iter().cloned().collect();
        self.reglages.derniere_conversation = self.actuelle;
        if let Some(m) = self.autor.base {
            self.reglages.permission = m.id().to_string();
        }
        stockage::enregistrer_reglages(&self.reglages);
    }

    pub fn sauver_conversations(&mut self) {
        stockage::enregistrer_conversations(&self.convs);
        self.sale = false;
        self.dernier_enregistrement = Instant::now();
    }

    pub fn sauver_autos(&self) {
        automatisations::enregistrer(&self.autos);
    }

    pub fn index_conv(&self, id: u64) -> Option<usize> {
        self.convs.iter().position(|c| c.id == id)
    }

    pub fn notifier(&mut self, t: impl Into<String>) {
        self.notifs.push((t.into(), Instant::now()));
    }

    pub fn nouvelle_conversation(&mut self) {
        if let Some(c) = self.convs.iter().find(|c| c.messages.is_empty() && c.agent == "jarvis") {
            self.actuelle = c.id;
        } else {
            let mut c = Conversation::nouvelle();
            c.id = self.id_unique();
            self.actuelle = c.id;
            self.convs.insert(0, c);
        }
        self.vue = Vue::Chat;
        self.focus_saisie = true;
        self.sauver_conversations();
    }

    /// `--envoyer "<texte>"` (lancé par la barre) : nouvelle conversation, puis le message part tout de suite.
    pub fn envoyer_au_demarrage(&mut self, ctx: &egui::Context, texte: &str) {
        let texte = texte.trim();
        if texte.is_empty() {
            return;
        }
        self.nouvelle_conversation();
        self.demarrer(ctx, Some(texte.to_string()), None);
    }

    pub fn supprimer_conversation(&mut self, id: u64) {
        if self.generation.as_ref().is_some_and(|g| g.conv == id) {
            self.arreter();
        }
        self.convs.retain(|c| c.id != id);
        if self.convs.is_empty() {
            self.convs.push(Conversation::nouvelle());
        }
        if self.actuelle == id {
            self.actuelle = self.convs[0].id;
        }
        self.sauver_conversations();
    }

    pub fn arreter(&mut self) {
        if let Some(g) = &self.generation {
            g.stop.store(true, Ordering::Relaxed);
        }
        self.autor.tout_refuser();
        self.arreter_bots();
    }

    /// Récupère la liste des modèles chez le fournisseur (mise en cache JSON) ; en cas d'échec, la liste statique de secours reste affichée.
    pub fn lancer_modeles(&self, ctx: &egui::Context, id: &str) {
        let Some(f) = self.fournisseurs().into_iter().find(|f| f.id() == id) else { return };
        let (cache, ctx, id) = (self.modeles.clone(), ctx.clone(), id.to_string());
        std::thread::spawn(move || {
            if let Ok(m) = f.modeles() {
                if let Ok(mut c) = cache.lock() {
                    c.insert(id, m);
                }
            }
            ctx.request_repaint();
        });
    }

    /// Bouton « Actualiser » : tous les fournisseurs configurés (clé présente, ou serveur local joignable).
    pub fn actualiser_tous_les_modeles(&self, ctx: &egui::Context) {
        for f in self.fournisseurs() {
            if f.configure() {
                self.lancer_modeles(ctx, f.id());
            }
        }
    }

    pub fn lancer_test(&self, ctx: &egui::Context, id: &str) {
        let Some(f) = self.fournisseurs().into_iter().find(|f| f.id() == id) else { return };
        let (tests, cache, ctx, id) = (self.tests.clone(), self.modeles.clone(), ctx.clone(), id.to_string());
        if let Ok(mut t) = tests.lock() {
            t.insert(id.clone(), TestEtat::EnCours);
        }
        std::thread::spawn(move || {
            let r = if !f.configure() {
                TestEtat::Ko(if f.local() { "adresse manquante".into() } else { "pas de clé".into() })
            } else if f.local() && !f.joignable() {
                TestEtat::Ko("le serveur ne répond pas (est-il lancé ?)".into())
            } else {
                match f.modeles() {
                    Ok(m) => {
                        let n = m.len();
                        if let Ok(mut c) = cache.lock() {
                            c.insert(id.clone(), m);
                        }
                        TestEtat::Ok(format!("OK, {n} modèle(s) disponibles"))
                    }
                    Err(e) => TestEtat::Ko(e),
                }
            };
            if let Ok(mut t) = tests.lock() {
                t.insert(id, r);
            }
            ctx.request_repaint();
        });
    }

    fn journal(&mut self, conv: u64, texte: String) {
        if let Some(i) = self.index_conv(conv) {
            let j = &mut self.convs[i].journal;
            j.push(Entree { heure: stockage::heure(), texte });
            if j.len() > 300 {
                j.drain(..50);
            }
        }
    }

    pub(crate) fn reflexion_choisie(&self) -> Reflexion {
        Reflexion::depuis(&self.reglages.reflexion)
    }

    /// Le prompt système, JARVIS.md et la consigne de l'agent, assemblés.
    fn prompt_complet(&self, agent: &str) -> String {
        prompt_complet(&self.reglages, agent)
    }
}

/// Le prompt système (réglages + JARVIS.md + consigne de l'agent) : utilisé aussi par le mode test sans interface.
pub fn prompt_complet(reglages: &Reglages, agent: &str) -> String {
    {
        let mut s = reglages.prompt_systeme.clone();
        let md = stockage::lire_instructions();
        if !md.trim().is_empty() {
            s.push_str("\n\n# Instructions persistantes (JARVIS.md)\n");
            s.push_str(md.trim());
        }
        let consigne = agents::par_id(agent).consigne;
        if !consigne.is_empty() {
            s.push_str("\n\n");
            s.push_str(consigne);
        }
        s
    }
}

impl App {
    /// (tokens utilisés, fenêtre de contexte).
    pub fn jauge(&self) -> (u32, u32) {
        let Some(i) = self.index_conv(self.actuelle) else { return (0, 8192) };
        let c = &self.convs[i];
        let chars: usize = c.messages.iter().map(|m| m.contenu.chars().count()).sum::<usize>() + self.reglages.prompt_systeme.chars().count();
        let (modele, local) = c
            .messages
            .iter()
            .rev()
            .find(|m| !m.modele.is_empty() && !m.secours)
            .map(|m| (m.modele.clone(), m.local))
            .unwrap_or_else(|| (String::new(), self.reglages.provenance == "local"));
        ((chars / 4) as u32, fournisseurs::fenetre_contexte(&modele, local))
    }

    // ------------------------------------------------------------ envoi et réception

    /// Envoie la saisie (ou la met en file d'attente si Jarvis travaille).
    fn envoyer_saisie(&mut self, ctx: &egui::Context) {
        let texte = self.saisie.trim().to_string();
        if texte.is_empty() {
            return;
        }
        self.saisie.clear();
        if texte.starts_with('/') && self.commande(ctx, &texte) {
            return;
        }
        // « @Chercheur trouve… » : délégation à un bot (carte sous-agent dans le fil)
        if !texte.starts_with('/') && texte.contains('@') && self.generation.is_none() && self.deleguer(ctx, &texte) {
            return;
        }
        if self.generation.is_some() {
            self.file_attente.push(texte.clone());
            if self.reglages.mode_app == "agent" {
                if let Ok(mut b) = self.boite.lock() {
                    b.push_back(texte);
                }
            }
            return;
        }
        self.demarrer(ctx, Some(texte), None);
    }

    /// Interrompre et envoyer : arrête la génération (garde ce qui est écrit) puis envoie le nouveau message.
    fn interrompre_et_envoyer(&mut self, ctx: &egui::Context) {
        let texte = self.saisie.trim().to_string();
        if texte.is_empty() {
            self.arreter();
            return;
        }
        self.saisie.clear();
        if self.generation.is_none() {
            self.demarrer(ctx, Some(texte), None);
        } else {
            self.envoi_apres_stop = Some(texte);
            self.arreter();
        }
    }

    /// Lance une réponse. `texte` : nouveau message de l'utilisateur (None = on régénère à partir de l'historique).
    /// `auto` : (modèle, mode, réflexion) imposés par une automatisation.
    pub(crate) fn demarrer(&mut self, ctx: &egui::Context, texte: Option<String>, auto: Option<(String, String, Reflexion)>) {
        let Some(i) = self.index_conv(self.actuelle) else { return };
        let (id_u, id_a) = (self.id_unique(), self.id_unique());
        let heure = stockage::heure()[..5].to_string();
        let conv = &mut self.convs[i];
        if let Some(t) = texte {
            if conv.messages.is_empty() || conv.titre == "Nouvelle conversation" {
                conv.titre = t.lines().next().unwrap_or("").chars().take(40).collect();
            }
            conv.messages.push(Message { id: id_u, role: "user".into(), contenu: t, heure: heure.clone(), ..Default::default() });
            self.anim.insert(id_u, Instant::now());
        }
        conv.messages.push(Message { id: id_a, role: "assistant".into(), heure, ..Default::default() });
        self.anim.insert(id_a, Instant::now());
        let historique: Vec<(String, String)> = conv
            .messages
            .iter()
            .filter(|m| m.id != id_a && !m.contenu.trim().is_empty() && !m.erreur && m.sous_agent.as_ref().is_none_or(|s| s.statut == "ok" || s.statut == "echec"))
            .map(|m| match &m.sous_agent {
                // le résultat d'un sous-agent revient à l'agent principal comme un message d'information
                Some(s) => ("user".to_string(), format!("[Résultat du sous-agent {} pour la tâche « {} »]\n{}", s.nom, s.tache, m.contenu)),
                None => (m.role.clone(), m.contenu.clone()),
            })
            .collect();
        let a_des_sous_agents = conv.messages.iter().any(|m| m.sous_agent.is_some());
        let chars_entree: usize = historique.iter().map(|m| m.1.chars().count()).sum();
        let agent = conv.agent.clone();
        let bot = crate::agents::id_du_bot(&agent).and_then(|id| self.bots.bots.iter().find(|b| b.id == id)).cloned();
        let mut systeme = match &bot {
            Some(b) => b.prompt(&crate::bots::resumer_prefs(&crate::bots::charger_prefs(&b.id))),
            None => self.prompt_complet(&agent),
        };
        if a_des_sous_agents {
            systeme.push_str("\n\nDes sous-agents (bots) ont reçu des sous-tâches : leurs résultats apparaissent dans la conversation sous la forme « [Résultat du sous-agent …] ». Synthétise-les pour l'utilisateur sans refaire leur travail.");
        }
        if let Some(c) = self.api.consigne.take() {
            systeme.push_str("\n\n");
            systeme.push_str(&c);
        }
        let (mode, mode_app, reflexion) = match (auto, &bot) {
            (Some(a), _) => a,
            (None, Some(b)) => (
                if b.fournisseur != "auto" { b.fournisseur.clone() } else { self.reglages.mode.clone() },
                if b.outils.is_empty() { "chat".to_string() } else { "agent".to_string() },
                if b.reflexion != "auto" { Reflexion::depuis(&b.reflexion) } else { self.reflexion_choisie() },
            ),
            (None, None) => (self.reglages.mode.clone(), self.reglages.mode_app.clone(), self.reflexion_choisie()),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let conv_id = self.convs[i].id;
        self.generation = Some(Generation { conv: conv_id, msg: id_a, stop: stop.clone(), debut: Instant::now(), chars_entree });
        self.sale = true;
        if let Ok(mut b) = self.boite.lock() {
            b.clear();
        }
        let em = Emetteur::new(self.tx.clone(), ctx.clone(), conv_id, id_a);
        let cfg = ConfigOutils::construire(&self.reglages, &self.coffre, self.autor.mode(), em.clone(), stop.clone());
        let mut registre = Registre::standard(&self.pont, cfg);
        let (fournisseurs, mode) = match &bot {
            Some(b) => {
                registre.retenir(&b.outils);
                let c = self.contexte_bots(ctx);
                let (fs, m) = crate::bots_run::fournisseurs_du_bot(&c, b);
                (fs, if b.fournisseur != "auto" { m } else { mode })
            }
            None => (self.fournisseurs(), mode),
        };
        // pyramide de sous-agents (outil `deleguer`) : seulement en mode Agent
        let pyr = (mode_app == "agent").then(|| {
            let api = fournisseurs.iter().any(|f| !f.local() && f.a_une_cle()) && self.reglages.provenance != "local";
            let lim = crate::pyramide::Limites::depuis(&self.reglages, api);
            let fab = self.fabrique_pyramide(ctx, bot.clone(), systeme.clone());
            let p = crate::pyramide::Pyr::nouveau(lim, self.reglages.provenance.clone(), fab);
            let nom = bot.as_ref().map(|b| b.nom.clone()).unwrap_or_else(|| "Jarvis".into());
            crate::pyramide::CtxNoeud::racine(p, &nom, self.tx.clone(), ctx.clone(), conv_id, id_a, self.autor.mode(), false, self.pont.clone(), stop.clone())
        });
        // contexte du projet Jarvis (AGENTS.md) : A toujours, B pour une demande de code, rien de plus sur une petite fenêtre
        // (ajouté APRÈS la fabrique de sous-agents : eux reçoivent la partie C, pas A ni B)
        if mode_app == "agent" {
            let (modele, local) = self.convs[i]
                .messages
                .iter()
                .rev()
                .find(|m| !m.modele.is_empty() && !m.secours)
                .map(|m| (m.modele.clone(), m.local))
                .unwrap_or_else(|| (String::new(), self.reglages.provenance == "local"));
            let fenetre = fournisseurs::fenetre_contexte(&modele, local);
            let derniere = historique.iter().rev().find(|m| m.0 == "user").map(|m| m.1.as_str()).unwrap_or("");
            let code = bot.as_ref().is_some_and(|b| b.id == "code") || contexte::demande_de_code(derniere);
            systeme.push_str(&contexte::pour_agent(fenetre, code, &contexte::lire_perso()));
        }
        routeur::lancer(Travail {
            conv: conv_id,
            msg: id_a,
            messages: historique,
            systeme,
            mode,
            mode_app,
            permission: self.autor.mode(),
            reflexion,
            rapide: self.reglages.rapide,
            provenance: self.reglages.provenance.clone(),
            boite: self.boite.clone(),
            compacter: false,
            fournisseurs,
            registre,
            em,
            max_etapes: self.reglages.etapes(),
            refus_auto: false,
            pont: self.pont.clone(),
            tx: self.tx.clone(),
            ctx: ctx.clone(),
            stop,
            tampon_resume: Mutex::new(String::new()),
            pyr,
        });
        self.sauver_conversations();
    }

    /// Comment créer un sous-agent : un agent spécialisé (bot) par son nom, ou « Général » = une copie du parent.
    fn fabrique_pyramide(&self, ctx: &egui::Context, parent: Option<crate::bots::Bot>, systeme_parent: String) -> crate::pyramide::Fabrique {
        let c = Mutex::new(self.contexte_bots(ctx));
        let bots = self.bots.bots.clone();
        Box::new(move |agent, em, stop, perm| {
            let c = c.lock().ok()?;
            let n = agent.trim().to_lowercase();
            let general = n.is_empty() || n == "général" || n == "general";
            let bot = if general { parent.clone() } else { bots.iter().find(|b| b.nom.to_lowercase() == n || b.id.to_lowercase() == n).cloned() };
            match bot {
                Some(b) => {
                    let (fournisseurs, mode) = crate::bots_run::fournisseurs_du_bot(&c, &b);
                    let systeme = b.prompt(&crate::bots::resumer_prefs(&crate::bots::charger_prefs(&b.id)));
                    let registre = crate::bots_run::registre_du_bot(&c, &b, perm, em, stop);
                    Some(crate::pyramide::Profil { fournisseurs, mode, systeme, registre })
                }
                None if general => {
                    let cfg = ConfigOutils::construire(&c.reglages, &c.coffre, perm, em, stop);
                    Some(crate::pyramide::Profil {
                        fournisseurs: fournisseurs::construire(&c.reglages, &c.coffre),
                        mode: c.reglages.mode.clone(),
                        systeme: systeme_parent.clone(),
                        registre: Registre::standard(&c.pont, cfg),
                    })
                }
                None => None,
            }
        })
    }

    /// `--demo-pyramide` : une fausse pyramide à 3 niveaux (onglet Activité et bloc du message), sans IA.
    pub fn demo_pyramide(&mut self) {
        self.reglages.assistant_fait = true;
        self.onglet_droit = 1;
        let (id_u, id_a) = (self.id_unique(), self.id_unique());
        let heure = stockage::heure()[..5].to_string();
        if let Some(i) = self.index_conv(self.actuelle) {
            let c = &mut self.convs[i];
            c.messages.clear();
            c.messages.push(Message { id: id_u, role: "user".into(), contenu: "Compare trois moteurs de recherche locaux et propose un calendrier d'installation".into(), heure: heure.clone(), ..Default::default() });
            c.messages.push(Message {
                id: id_a,
                role: "assistant".into(),
                contenu: "(Démonstration sans IA.) J'ai confié la recherche, la lecture de tes notes et le calendrier à des sous-agents ; deux ont fini, un travaille encore et un a échoué sur une limite de débit.".into(),
                heure,
                fournisseur: "Démo".into(),
                modele: "sans IA".into(),
                local: true,
                pyramide: crate::pyramide::demo(),
                ..Default::default()
            });
        }
    }

    /// Résume l'ancien historique (commande /compact, ou automatique vers 90 % du contexte).
    fn compacter(&mut self, ctx: &egui::Context, auto: bool) {
        if self.generation.is_some() {
            return;
        }
        let Some(i) = self.index_conv(self.actuelle) else { return };
        let conv_id = self.actuelle;
        let msgs = &self.convs[i].messages;
        if msgs.len() <= 5 {
            self.journal(conv_id, "Compactage : rien à résumer (conversation courte).".into());
            return;
        }
        let ancien = &msgs[..msgs.len() - 4];
        let mut transcript = String::new();
        for m in ancien {
            transcript.push_str(&format!("[{}] {}\n", if m.role == "user" { "Utilisateur" } else { "Assistant" }, m.contenu));
        }
        let transcript: String = transcript.chars().take(14_000).collect();
        let prompt = format!(
            "Résume fidèlement cette conversation en français, pour pouvoir la continuer : faits, décisions, préférences, tâches en cours. \
Sois dense et structuré (puces), sans rien inventer.\n\n{transcript}"
        );
        let stop = Arc::new(AtomicBool::new(false));
        self.journal(conv_id, if auto { "Compactage automatique : le contexte approche 90 %.".into() } else { "Compactage demandé (/compact).".into() });
        self.compactage = true;
        self.generation = Some(Generation { conv: conv_id, msg: 0, stop: stop.clone(), debut: Instant::now(), chars_entree: 0 });
        routeur::lancer(Travail {
            conv: conv_id,
            msg: 0,
            messages: vec![("user".into(), prompt)],
            systeme: "Tu résumes des conversations de façon fidèle et dense.".into(),
            mode: self.reglages.mode.clone(),
            mode_app: "chat".into(),
            permission: ModePermission::Plan,
            reflexion: Reflexion::Bas,
            rapide: true,
            provenance: self.reglages.provenance.clone(),
            boite: self.boite.clone(),
            compacter: true,
            fournisseurs: self.fournisseurs(),
            registre: Registre::default(),
            em: Emetteur::new(self.tx.clone(), ctx.clone(), conv_id, 0),
            max_etapes: 1,
            refus_auto: false,
            pont: self.pont.clone(),
            tx: self.tx.clone(),
            ctx: ctx.clone(),
            stop,
            tampon_resume: Mutex::new(String::new()),
            pyr: None,
        });
    }

    /// Exécute une commande « / ». Renvoie vrai si c'était une commande connue.
    fn commande(&mut self, ctx: &egui::Context, texte: &str) -> bool {
        let mut parts = texte.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim().to_string();
        let conv_id = self.actuelle;
        match cmd {
            "/clear" => {
                if let Some(i) = self.index_conv(conv_id) {
                    self.convs[i].messages.clear();
                    self.convs[i].titre = "Nouvelle conversation".into();
                }
                self.sauver_conversations();
            }
            "/compact" => self.compacter(ctx, false),
            "/model" => {
                self.vue = Vue::Reglages;
                self.etat_reglages.rubrique = reglages_pages::Rubrique::Modeles;
            }
            "/reflexion" => {
                if arg.is_empty() {
                    self.reglages.reflexion = self.reflexion_choisie().suivant().id().into();
                } else {
                    self.reglages.reflexion = Reflexion::depuis(&arg).id().into();
                }
                self.sauver_reglages();
                self.notifier(format!("Réflexion : {}", self.reflexion_choisie().libelle()));
            }
            "/mode" => {
                let m = arg.to_lowercase();
                if ["chat", "agent", "bots"].contains(&m.as_str()) {
                    self.reglages.mode_app = m;
                    self.sauver_reglages();
                } else {
                    self.notifier("Usage : /mode chat | agent | bots");
                }
            }
            "/plan" => {
                self.autor.tout_autoriser = false;
                self.autor.base = Some(ModePermission::Plan);
                self.reglages.mode_app = "agent".into();
                self.sauver_reglages();
                self.notifier("Mode Plan : lecture seule");
            }
            "/bots" => self.reglages.mode_app = "bots".into(),
            "/conseil" => {
                if arg.is_empty() {
                    self.notifier("Usage : /conseil <question à soumettre aux bots Prudent, Créatif et Efficace>");
                } else {
                    self.convoquer_conseil(ctx, &arg);
                }
            }
            "/aide" => {
                let aide: String = COMMANDES.iter().map(|(c, d)| format!("- `{c}` : {d}\n")).collect();
                let id = self.id_unique();
                if let Some(i) = self.index_conv(conv_id) {
                    self.convs[i].messages.push(Message {
                        id,
                        role: "assistant".into(),
                        contenu: format!("**Commandes disponibles**\n\n{aide}\nRaccourcis : Entrée = envoyer, Maj+Entrée = nouvelle ligne, Ctrl+Entrée = interrompre et envoyer, Échap = stop, Maj+Tab = changer de mode d'autorisation."),
                        fournisseur: "Studio".into(),
                        modele: "commande".into(),
                        local: true,
                        secours: true,
                        heure: stockage::heure()[..5].to_string(),
                        ..Default::default()
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn traiter_evenements(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Evt::Journal { conv, texte } => {
                    if let Some(c) = crate::tuto_nvidia::code_refus(&texte) {
                        self.tuto.erreur_nvidia(c);
                    }
                    self.journal(conv, texte)
                }
                Evt::Choix { conv, msg, fournisseur, modele, local, secours } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.fournisseur = fournisseur;
                        m.modele = modele;
                        m.local = local;
                        m.secours = secours;
                    }
                }
                Evt::Morceau { conv, msg, texte } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.contenu.push_str(&texte);
                    }
                    self.sale = true;
                }
                Evt::Reflexion { conv, msg, texte } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.reflexion.push_str(&texte);
                    }
                }
                Evt::ReflexionDuree { conv, msg, secondes } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.reflexion_s = secondes;
                    }
                }
                Evt::ActiviteDebut { id, evt } => {
                    self.activite.push(Ligne { id, heure: stockage::heure(), statut: Statut::EnCours, duree_ms: 0, debut: Instant::now(), evt });
                    if self.activite.len() > 200 {
                        self.activite.drain(..50);
                    }
                }
                Evt::ActiviteFin { id, statut, evt, duree_ms } => {
                    if let Some(l) = self.activite.iter_mut().rev().find(|l| l.id == id) {
                        l.statut = statut;
                        l.duree_ms = duree_ms;
                        if let Some(e) = evt {
                            l.evt = e;
                        }
                    }
                }
                Evt::Web { conv, msg, requete, source } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        if let Some(r) = requete {
                            if !m.recherches.contains(&r) {
                                m.recherches.push(r);
                            }
                        }
                        if let Some(s) = source {
                            match m.sources.iter_mut().find(|x| x.url == s.url) {
                                Some(x) => *x = s,
                                None => m.sources.push(s),
                            }
                        }
                    }
                    self.sale = true;
                }
                Evt::Arret { conv, msg, raison } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.arret = raison;
                    }
                    self.sale = true;
                }
                Evt::Plan { conv, msg, etapes } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        m.plan_liste = etapes;
                    }
                    self.sale = true;
                }
                Evt::Injecte { conv, msg, texte } => {
                    if let Some(p) = self.file_attente.iter().position(|t| *t == texte) {
                        self.file_attente.remove(p);
                    }
                    let id = self.id_unique();
                    if let Some(i) = self.index_conv(conv) {
                        if let Some(pos) = self.convs[i].messages.iter().position(|m| m.id == msg) {
                            self.convs[i].messages.insert(
                                pos,
                                Message { id, role: "user".into(), contenu: texte, injecte: true, heure: stockage::heure()[..5].to_string(), ..Default::default() },
                            );
                            self.anim.insert(id, Instant::now());
                        }
                    }
                }
                Evt::Resume { conv, texte } => {
                    self.compactage = false;
                    if let Some(i) = self.index_conv(conv) {
                        let n = self.convs[i].messages.len();
                        if n > 4 && !texte.trim().is_empty() {
                            let garde: Vec<Message> = self.convs[i].messages.split_off(n - 4);
                            let id = self.id_unique();
                            self.convs[i].messages = vec![Message {
                                id,
                                role: "assistant".into(),
                                contenu: format!("**Résumé de la conversation précédente**\n\n{}", texte.trim()),
                                fournisseur: "Compactage".into(),
                                modele: "résumé".into(),
                                heure: stockage::heure()[..5].to_string(),
                                ..Default::default()
                            }];
                            self.convs[i].messages.extend(garde);
                            self.journal(conv, "Compactage terminé : l'ancien historique est résumé.".into());
                        }
                    }
                    self.sauver_conversations();
                }
                Evt::Fin { conv, msg, interrompu, plan } => self.fin(ctx, conv, msg, interrompu, plan),
                Evt::Accord { outil, niveau, detail, reponse } => {
                    // grosse décision (action Dangereux en mode Demander) : le conseil des bots donne son avis pendant que tu réfléchis
                    if niveau == autorisations::Niveau::Dangereux && self.autor.mode() == ModePermission::Demander && self.bots.conseil.as_ref().is_none_or(|c| !c.ouvert || c.avis.iter().all(|a| a.is_some())) {
                        self.convoquer_conseil(ctx, &format!("Un agent veut exécuter l'action dangereuse « {outil} » : {detail}. Faut-il l'autoriser ?"));
                    }
                    let uid = self.id_unique();
                    let (outil_api, detail_api) = (outil.clone(), detail.clone());
                    self.autor.soumettre(Demande { id: uid, outil, niveau, detail, reponse: Some(reponse) });
                    self.api_accord_demande(uid, &outil_api, &detail_api);
                }
                Evt::Bot(b) => self.traiter_bot(ctx, b),
                Evt::Noeud { conv, msg, ev } => {
                    if let Some(m) = self.message_mut(conv, msg) {
                        crate::pyramide::appliquer(&mut m.pyramide, ev);
                    }
                    self.sale = true;
                }
            }
        }
    }

    fn fin(&mut self, ctx: &egui::Context, conv: u64, msg: u64, interrompu: bool, plan: bool) {
        self.api_fin(ctx, conv, msg, interrompu);
        let mut tokens_sortie = 0usize;
        let mut fournisseur = String::new();
        let mut secours = false;
        if let Some(m) = self.message_mut(conv, msg) {
            if m.contenu.trim().is_empty() {
                m.contenu = if interrompu { "*(arrêté)*".into() } else { "*(pas de réponse)*".into() };
            } else if interrompu {
                m.contenu.push_str("\n\n*(arrêté)*");
            }
            m.plan = plan && !interrompu;
            tokens_sortie = m.contenu.chars().count() / 4;
            fournisseur = m.fournisseur.clone();
            secours = m.secours;
        }
        let chars_entree = self.generation.as_ref().map(|g| g.chars_entree).unwrap_or(0);
        let etait_compactage = msg == 0;
        self.generation = None;
        self.compactage = false;
        self.autor.tout_refuser();
        if let Ok(mut b) = self.boite.lock() {
            b.clear();
        }
        // consommation (estimée)
        if !fournisseur.is_empty() && !secours && !etait_compactage {
            let jour = stockage::jour_texte();
            let (ti, to) = ((chars_entree / 4) as u64, tokens_sortie as u64);
            if let Some(u) = self.usage.iter_mut().find(|u| u.jour == jour && u.fournisseur == fournisseur) {
                u.tokens_in += ti;
                u.tokens_out += to;
            } else {
                self.usage.push(Usage { jour, fournisseur, tokens_in: ti, tokens_out: to });
            }
            stockage::enregistrer_usage(&self.usage);
        }
        // fin d'une automatisation
        if let Some((aid, aconv, amsg, adebut)) = self.auto_en_cours {
            if amsg == msg && aconv == conv {
                let ok = !interrompu && self.convs.iter().find(|c| c.id == conv).and_then(|c| c.messages.iter().find(|m| m.id == msg)).is_some_and(|m| !m.secours && m.contenu.len() > 20);
                let nom = self.autos.iter().find(|a| a.id == aid).map(|a| a.nom.clone()).unwrap_or_default();
                if let Some(a) = self.autos.iter_mut().find(|a| a.id == aid) {
                    a.executions.push(automatisations::Execution {
                        debut_ms: stockage::maintenant_ms(),
                        jour: stockage::jour_texte(),
                        heure: stockage::heure()[..5].to_string(),
                        duree_s: adebut.elapsed().as_secs() as u32,
                        ok,
                        conversation: conv,
                    });
                    if a.executions.len() > 50 {
                        a.executions.remove(0);
                    }
                }
                self.sauver_autos();
                self.notifier(format!("Automatisation « {nom} » {}", if ok { "terminée" } else { "en échec" }));
                self.auto_en_cours = None;
            }
        }
        self.sauver_conversations();
        self.sauver_reglages();
        self.focus_saisie = true;

        // la suite : message envoyé avec « interrompre », file d'attente, ou compactage automatique
        self.demarrer_sous_agents(ctx);
        if let Some(t) = self.envoi_apres_stop.take() {
            self.demarrer(ctx, Some(t), None);
        } else if let Some(c) = self.bots.relance_apres.filter(|_| !etait_compactage) {
            self.relancer_agent_principal(ctx, c);
        } else if !self.file_attente.is_empty() && !etait_compactage {
            let t = self.file_attente.remove(0);
            self.demarrer(ctx, Some(t), None);
        } else if !etait_compactage && !interrompu {
            let (u, f) = self.jauge();
            if f > 0 && u as f32 / f as f32 >= 0.9 {
                self.compacter(ctx, true);
            }
        }
    }

    fn message_mut(&mut self, conv: u64, msg: u64) -> Option<&mut Message> {
        let i = self.index_conv(conv)?;
        self.convs[i].messages.iter_mut().find(|m| m.id == msg)
    }

    // ------------------------------------------------------------ automatisations (moteur)

    pub fn lancer_automatisation(&mut self, ctx: &egui::Context, id: u64) {
        if self.generation.is_some() {
            self.notifier("Jarvis travaille déjà : réessaie dans un instant.");
            return;
        }
        let Some(a) = self.autos.iter().find(|a| a.id == id).cloned() else { return };
        if !a.bot.is_empty() {
            // planning d'un bot : un tour du flux « Pour toi » (pas de conversation)
            self.lancer_auto_bot(ctx, id);
            return;
        }
        // la conversation dédiée « Automatisations »
        let cid = match self.convs.iter().find(|c| c.titre == "Automatisations") {
            Some(c) => c.id,
            None => {
                let mut c = Conversation::nouvelle();
                c.id = self.id_unique();
                c.titre = "Automatisations".into();
                let id = c.id;
                self.convs.push(c);
                id
            }
        };
        let mut consigne = a.consigne.clone();
        if a.avec_conversations_du_jour {
            let mut t = String::new();
            for c in self.convs.iter().filter(|c| c.titre != "Automatisations") {
                for m in c.messages.iter().filter(|m| !m.contenu.is_empty() && !m.secours) {
                    t.push_str(&format!("[{}] {}\n", if m.role == "user" { "Moi" } else { "Jarvis" }, m.contenu.chars().take(400).collect::<String>()));
                }
            }
            let t: String = t.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect();
            consigne.push_str(&format!("\n\n--- Conversations ---\n{t}"));
        }
        let precedente = self.actuelle;
        self.actuelle = cid;
        let reflexion = Reflexion::depuis(&a.reflexion);
        self.journal(cid, format!("Automatisation « {} » lancée ({}).", a.nom, a.frequence.texte()));
        self.demarrer(ctx, Some(format!("⏱ {} :\n{}", a.nom, consigne)), Some((a.modele.clone(), a.mode.clone(), reflexion)));
        if let Some(g) = &self.generation {
            self.auto_en_cours = Some((id, cid, g.msg, Instant::now()));
        }
        self.actuelle = precedente;
        if let Some(x) = self.autos.iter_mut().find(|x| x.id == id) {
            x.marquer_lancee();
        }
        self.sauver_autos();
    }

    fn moteur_automatisations(&mut self, ctx: &egui::Context) {
        if self.derniere_verif_auto.elapsed() < Duration::from_secs(30) {
            return;
        }
        self.derniere_verif_auto = Instant::now();
        let demarrage = self.premier_passage_auto;
        if self.generation.is_some() {
            return; // on réessaiera à la prochaine vérification
        }
        self.premier_passage_auto = false;
        if let Some(id) = self.autos.iter().find(|a| a.due(demarrage)).map(|a| a.id) {
            self.lancer_automatisation(ctx, id);
        }
    }

    // ------------------------------------------------------------ thème

    fn suivre_theme(&mut self, ctx: &egui::Context) {
        if self.dernier_controle_theme.elapsed() < Duration::from_millis(1000) {
            return;
        }
        self.dernier_controle_theme = Instant::now();
        if self.reglages.theme_mode == "jarvis" {
            self.suivi.verifier();
        }
        let voulu = if self.reglages.theme_mode == "jarvis" { self.suivi.indice() } else { self.reglages.theme_propre };
        let windows_change = voulu == themes::NEUTRE_AUTO && themes::windows_sombre() != self.theme.sombre;
        if voulu != self.theme.indice || windows_change {
            self.theme = Theme::depuis(voulu);
            self.theme.appliquer(ctx);
        }
    }

    /// Applique tout de suite un thème choisi dans la galerie.
    pub fn appliquer_theme(&mut self, ctx: &egui::Context, indice: usize) {
        self.theme = Theme::depuis(indice);
        self.theme.appliquer(ctx);
    }

    // ------------------------------------------------------------ morceaux d'interface

    fn barre_haut(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            logo_petit(ui, &th);
            ui.label(RichText::new("Jarvis Studio").strong().size(18.0));
            ui.add_space(8.0);
            let etat = self.pont.etat();
            let (couleur, texte) = if etat.connecte { (th.succes, "Jarvis connecté") } else { (th.danger, "Jarvis déconnecté") };
            voyant(ui, couleur);
            let r = ui.label(RichText::new(texte).color(th.faible).size(13.0));
            if etat.connecte {
                r.on_hover_text(format!("État : {}", if etat.etat.is_empty() { "?" } else { &etat.etat }));
            } else {
                r.on_hover_text(format!("{} Reconnexion automatique toutes les 5 s.", etat.raison));
            }
            // les 3 modes
            ui.add_space(14.0);
            let nouveaux = self.nouveautes_bots();
            let items = [
                ("💬 Chat".to_string(), "chat", None),
                ("🤖 Agent".to_string(), "agent", None),
                (if nouveaux > 0 { format!("🧩 Bots · {nouveaux}") } else { "🧩 Bots".to_string() }, "bots", None),
            ];
            if let Some(m) = segments(ui, &th, &items, &self.reglages.mode_app) {
                self.reglages.mode_app = m;
                self.sauver_reglages();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                if ui.selectable_label(self.reglages.panneau_droit, "◧ Contexte").clicked() {
                    self.reglages.panneau_droit = !self.reglages.panneau_droit;
                    self.sauver_reglages();
                }
                if ui.button("⚙ Réglages").clicked() {
                    self.vue = Vue::Reglages;
                }
                ui.add_space(8.0);
                self.selecteur_modele(ui, ctx);
                ui.add_space(8.0);
                let items = [("✨ Auto".to_string(), "auto", None), ("💻 Local".to_string(), "local", None), ("☁️ API".to_string(), "api", None)];
                if let Some(p) = segments(ui, &th, &items, &self.reglages.provenance) {
                    self.reglages.provenance = p;
                    self.sauver_reglages();
                }
            });
        });
    }

    /// Le sélecteur « Auto / fournisseur » et le modèle.
    fn selecteur_modele(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let _ = ctx;
        let th = self.theme;
        crate::navmodeles_ui::bouton_en_tete(self, ui, &th);
        if crate::catalogue_local::local_complet() {
            ui.label(RichText::new("🔓 Local complet").size(12.0).color(th.succes));
        }
    }

    fn colonne_gauche(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        ui.add_space(10.0);
        let r = ui.add_sized(
            [ui.available_width(), 36.0],
            egui::Button::new(RichText::new("+  Nouvelle conversation").strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10)),
        );
        if r.clicked() {
            self.nouvelle_conversation();
        }
        ui.add_space(10.0);
        ui.label(RichText::new("CONVERSATIONS").size(11.0).color(th.faible));
        ui.add_space(2.0);
        let hauteur = (ui.available_height() - 330.0).max(100.0);
        egui::ScrollArea::vertical().max_height(hauteur).auto_shrink([false, false]).show(ui, |ui| {
            let mut ouvrir = None;
            let mut supprimer = None;
            let mut renommer = None;
            let ids: Vec<(u64, String)> = self.convs.iter().map(|c| (c.id, c.titre.clone())).collect();
            for (id, titre) in ids {
                if let Some((rid, texte)) = &mut self.renommage {
                    if *rid == id {
                        let r = ui.add(egui::TextEdit::singleline(texte).desired_width(ui.available_width()));
                        r.request_focus();
                        if r.lost_focus() {
                            renommer = Some((id, texte.trim().to_string()));
                        }
                        continue;
                    }
                }
                let actif = self.actuelle == id;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
                // le curseur sur ✏/🗑 (posés par-dessus) ne doit pas faire perdre le survol de la ligne : sinon ils clignotent
                let survol = ui.rect_contains_pointer(rect);
                ligne_nav_fond(ui, &th, rect, actif, survol);
                let p = ui.painter_at(rect);
                p.text(
                    rect.left_center() + egui::vec2(14.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    abreger(&titre, if survol { 20 } else { 27 }),
                    egui::FontId::proportional(14.0),
                    if actif { th.texte } else { th.secondaire },
                );
                if survol {
                    let b1 = egui::Rect::from_center_size(rect.right_center() - egui::vec2(36.0, 0.0), egui::vec2(24.0, 24.0));
                    let b2 = egui::Rect::from_center_size(rect.right_center() - egui::vec2(12.0, 0.0), egui::vec2(24.0, 24.0));
                    let r1 = ui.interact(b1, ui.id().with(("ren", id)), egui::Sense::click());
                    let r2 = ui.interact(b2, ui.id().with(("sup", id)), egui::Sense::click());
                    p.text(b1.center(), egui::Align2::CENTER_CENTER, "✏", egui::FontId::proportional(13.0), if r1.hovered() { th.accent_txt } else { th.faible });
                    p.text(b2.center(), egui::Align2::CENTER_CENTER, "🗑", egui::FontId::proportional(13.0), if r2.hovered() { th.danger } else { th.faible });
                    if r1.clicked() {
                        renommer = Some((id, "\u{0}".into()));
                    } else if r2.clicked() {
                        supprimer = Some(id);
                    } else if resp.clicked() {
                        ouvrir = Some(id);
                    }
                } else if resp.clicked() {
                    ouvrir = Some(id);
                }
                resp.context_menu(|ui| {
                    if ui.button("✏ Renommer").clicked() {
                        renommer = Some((id, "\u{0}".into()));
                        ui.close();
                    }
                    if ui.button("🗑 Supprimer").clicked() {
                        supprimer = Some(id);
                        ui.close();
                    }
                });
            }
            if let Some(id) = ouvrir {
                self.actuelle = id;
                self.focus_saisie = true;
                self.sauver_reglages();
            }
            if let Some((id, t)) = renommer {
                if t == "\u{0}" {
                    let titre = self.convs.iter().find(|c| c.id == id).map(|c| c.titre.clone()).unwrap_or_default();
                    self.renommage = Some((id, titre));
                } else {
                    if !t.is_empty() {
                        if let Some(c) = self.convs.iter_mut().find(|c| c.id == id) {
                            c.titre = t;
                        }
                        self.sauver_conversations();
                    }
                    self.renommage = None;
                }
            }
            if let Some(id) = supprimer {
                self.supprimer_conversation(id);
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            // Jarvis + les bots : chaque entrée ouvre une conversation avec l'agent
            let courant = self.convs.iter().find(|c| c.id == self.actuelle).map(|c| c.agent.clone()).unwrap_or_default();
            let mut entrees: Vec<(String, String, String, String)> = agents::AGENTS.iter().map(|a| (a.id.to_string(), a.icone.to_string(), a.nom.to_string(), a.description.to_string())).collect();
            for b in &self.bots.bots {
                entrees.push((agents::agent_bot(&b.id), b.emoji.clone(), b.nom.clone(), b.description.clone()));
            }
            let mut ouvrir_agent: Option<String> = None;
            egui::ScrollArea::vertical().id_salt("agents_liste").max_height(232.0).auto_shrink([false, true]).show(ui, |ui| {
              ui.with_layout(Layout::top_down(Align::Min), |ui| {
                for (id, icone, nom, desc) in &entrees {
                    let actif = *id == courant;
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
                    ligne_nav_fond(ui, &th, rect, actif, resp.hovered());
                    let p = ui.painter_at(rect);
                    let col = if actif { th.texte } else { th.secondaire };
                    p.text(rect.left_center() + egui::vec2(12.0, 0.0), egui::Align2::LEFT_CENTER, icone, egui::FontId::proportional(14.0), col);
                    p.text(rect.left_center() + egui::vec2(36.0, 0.0), egui::Align2::LEFT_CENTER, nom, egui::FontId::proportional(14.0), col);
                    if resp.on_hover_text(desc).clicked() {
                        ouvrir_agent = Some(id.clone());
                    }
                }
              });
            });
            if let Some(id) = ouvrir_agent {
                match agents::id_du_bot(&id) {
                    Some(b) => self.ouvrir_bot(b),
                    None => {
                        // Jarvis : une conversation générale vide (ou la dernière)
                        let existante = self.convs.iter().find(|c| c.agent == "jarvis" && c.messages.is_empty()).map(|c| c.id);
                        match existante {
                            Some(c) => self.actuelle = c,
                            None => self.nouvelle_conversation(),
                        }
                        self.vue = Vue::Chat;
                    }
                }
            }
            ui.label(RichText::new("AGENTS").size(11.0).color(th.faible));
            ui.separator();
        });
    }

    fn colonne_droite(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        ui.add_space(10.0);
        let items = [("Contexte".to_string(), "0", None), ("Activité".to_string(), "1", None)];
        let courant = self.onglet_droit.to_string();
        if let Some(c) = segments(ui, &th, &items, &courant) {
            self.onglet_droit = c.parse().unwrap_or(0);
        }
        ui.add_space(8.0);
        if self.onglet_droit == 1 {
            ui.label(RichText::new("Activité").strong().size(16.0));
            ui.add_space(4.0);
            let pyramide = self.index_conv(self.actuelle).and_then(|i| self.convs[i].messages.iter().rev().find(|m| !m.pyramide.is_empty()).map(|m| (m.id, m.pyramide.clone())));
            if self.activite.is_empty() && pyramide.is_none() {
                ui.label(RichText::new("En attente d'activité. Ici apparaissent, en direct, les recherches web, les pages ouvertes, les extraits lus et les outils appelés par l'agent.").color(th.faible).size(13.0));
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if let Some((id, noeuds)) = &pyramide {
                    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("🧩 Pyramide d'agents").strong().size(13.0));
                        ui.add_space(4.0);
                        crate::pyramide::arbre(ui, noeuds, &th, id.wrapping_add(1));
                    });
                    ui.add_space(6.0);
                }
                for l in &self.activite {
                    ligne_activite(ui, l, &th);
                    ui.add_space(4.0);
                }
            });
            return;
        }
        ui.label(RichText::new("Contexte").strong().size(16.0));
        ui.add_space(4.0);
        let Some(i) = self.index_conv(self.actuelle) else { return };
        let (utilises, fenetre) = self.jauge();
        let fs = self.fournisseurs();
        let complet = (fs.iter().any(|f| !f.local() && f.a_une_cle()) && self.reglages.provenance != "local") || crate::catalogue_local::local_complet();
        let refl = self.reflexion_choisie().libelle();
        let jarvis = if self.pont.connecte() { "connecté" } else { "déconnecté" };
        {
            let conv = &self.convs[i];
            let derniere = conv.messages.iter().rev().find(|m| m.role == "assistant" && !m.fournisseur.is_empty());
            egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(12)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ligne(ui, "Fournisseur", derniere.map(|m| m.fournisseur.as_str()).unwrap_or("—"), &th);
                ligne(ui, "Modèle", derniere.map(|m| m.modele.as_str()).unwrap_or("—"), &th);
                ligne(ui, "Tokens (≈)", &format!("{} / {}", utilises, fenetre), &th);
                ligne(ui, "Messages", &format!("{}", conv.messages.len()), &th);
                ligne(ui, "Mode", if complet { "Complet (clé présente)" } else { "Local (contexte court)" }, &th);
                ligne(ui, "Réflexion", refl, &th);
                ligne(ui, "Jarvis", jarvis, &th);
            });
        }
        if let Some(p) = self.convs[i].messages.iter().rev().find(|m| m.role == "assistant" && !m.plan_liste.is_empty()).map(|m| m.plan_liste.clone()) {
            ui.add_space(8.0);
            egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(12)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                liste_plan(ui, &p, &th);
            });
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Journal des décisions").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Effacer").clicked() {
                    self.convs[i].journal.clear();
                }
            });
        });
        let journal = &self.convs[i].journal;
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if journal.is_empty() {
                ui.label(RichText::new("Rien pour l'instant. Ici s'écrit chaque choix du routeur : quel modèle, pourquoi, et les bascules.").color(th.faible).size(12.5));
            }
            for e in journal {
                // heure + texte dans UN SEUL texte qui passe à la ligne ; 3 lignes au plus, le complet en infobulle
                let mut job = LayoutJob::default();
                job.append(&format!("{} ", e.heure), 0.0, TextFormat { font_id: FontId::monospace(11.5), color: th.accent_txt, ..Default::default() });
                job.append(&e.texte, 0.0, TextFormat { font_id: FontId::proportional(12.5), color: th.texte, ..Default::default() });
                texte_abrege(ui, job, &format!("{} {}", e.heure, e.texte), 3);
                ui.add_space(2.0);
            }
        });
    }

    // ------------------------------------------------------------ zone de saisie

    fn zone_saisie(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        let travaille = self.generation.is_some();
        // dictée : le texte transcrit est inséré à la position du curseur (jamais envoyé tout seul)
        if let Some(t) = self.dictee.sondage() {
            crate::dictee::appliquer(ctx, egui::Id::new("saisie_chat"), &mut self.saisie, &t);
            self.focus_saisie = true;
        }
        if self.dictee.etat() != crate::dictee::EtatDictee::Repos {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        ui.add_space(8.0);
        let largeur = ui.available_width().min(th.colonne + 40.0);
        let mut a_envoyer = false;
        let mut a_interrompre = false;
        ui.vertical_centered(|ui| {
            ui.set_max_width(largeur);
            // puces « En attente : … »
            let mut annuler: Option<usize> = None;
            let mut modifier: Option<usize> = None;
            for (k, t) in self.file_attente.iter().enumerate() {
                egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(10)).inner_margin(egui::Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.set_width(largeur - 24.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("En attente :").color(th.faible).size(12.5));
                        ui.label(RichText::new(abreger(t, 90)).size(12.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("✕").on_hover_text("Annuler").clicked() {
                                annuler = Some(k);
                            }
                            if ui.small_button("✎").on_hover_text("Modifier").clicked() {
                                modifier = Some(k);
                            }
                        });
                    });
                });
                ui.add_space(3.0);
            }
            if let Some(k) = annuler.or(modifier) {
                let t = self.file_attente.remove(k);
                if let Ok(mut b) = self.boite.lock() {
                    if let Some(p) = b.iter().position(|x| *x == t) {
                        b.remove(p);
                    }
                }
                if modifier.is_some() {
                    self.saisie = t;
                    self.focus_saisie = true;
                }
            }

            // menu des commandes « / »
            let candidats: Vec<(&str, &str)> = if self.saisie.starts_with('/') && !self.saisie.contains(char::is_whitespace) {
                COMMANDES.iter().filter(|(c, _)| c.starts_with(self.saisie.to_lowercase().as_str())).copied().collect()
            } else {
                Vec::new()
            };
            let id = egui::Id::new("saisie_chat");
            let a_le_focus = ctx.memory(|m| m.has_focus(id));
            let mut completer: Option<&str> = None;
            if !candidats.is_empty() && a_le_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
                completer = Some(candidats[0].0);
            }
            if !candidats.is_empty() {
                egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(12)).shadow(th.ombre_douce(14)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                    ui.set_width(largeur - 24.0);
                    for (c, d) in &candidats {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, th.r(8), th.carte_survol);
                        }
                        ui.painter().text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, *c, egui::FontId::monospace(13.5), if th.plat { th.texte } else { th.accent_txt });
                        ui.painter().text(rect.left_center() + egui::vec2(110.0, 0.0), egui::Align2::LEFT_CENTER, *d, egui::FontId::proportional(13.0), th.faible);
                        if resp.clicked() {
                            completer = Some(c);
                        }
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(c) = completer {
                self.saisie = format!("{c} ");
                self.focus_saisie = true;
            }

            // la carte de saisie flottante
            egui::Frame::new()
                .fill(th.carte)
                .stroke(Stroke::new(1.0, if a_le_focus && th.plat { th.focus } else if a_le_focus && th.effets_lumineux { th.accent } else { th.bordure }))
                .corner_radius(th.r(if th.sans_bulle_ia { 20 } else { 18 }))
                .shadow(if th.ombres_fortes { th.ombre_douce(24) } else if th.plat { egui::Shadow::NONE } else { egui::Shadow { offset: [0, 2], blur: 8, spread: 0, color: th.ombre } })
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(largeur - 28.0);
                    // Entrée = envoyer ; Ctrl+Entrée = interrompre et envoyer ; Maj+Entrée = nouvelle ligne
                    let completion_possible = !candidats.is_empty() && !candidats.iter().any(|(c, _)| *c == self.saisie.trim());
                    if a_le_focus {
                        let (entree, maj, ctrl) = ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift, i.modifiers.command));
                        if entree && !maj {
                            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Enter, .. })));
                            if completion_possible && !ctrl {
                                self.saisie = format!("{} ", candidats[0].0);
                            } else if ctrl && travaille {
                                a_interrompre = true;
                            } else {
                                a_envoyer = true;
                            }
                        }
                    }
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut self.saisie)
                            .id(id)
                            .desired_rows(2)
                            .desired_width(ui.available_width())
                            .hint_text(if travaille { "Jarvis travaille… tu peux continuer à écrire, ton message sera mis en file" } else { "Écris à Jarvis…   ( / pour les commandes )" })
                            .frame(egui::Frame::NONE),
                    );
                    crate::presse::menu_texte(&r, &mut self.saisie, true, false);
                    if self.focus_saisie {
                        r.request_focus();
                        self.focus_saisie = false;
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        self.puces_saisie(ui);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let vide = self.saisie.trim().is_empty();
                            let etiquette = if th.sans_bulle_ia { "↑" } else { "➤" };
                            if bouton_rond(ui, &th, etiquette, th.accent, th.texte_sur_accent, !vide).on_hover_text(if travaille { "Mettre en file d'attente" } else { "Envoyer (Entrée)" }).clicked() && !vide {
                                a_envoyer = true;
                            }
                            let (etat_dictee, niveau_dictee) = (self.dictee.etat(), self.dictee.niveau());
                            let astuce = match etat_dictee {
                                crate::dictee::EtatDictee::Repos => "Dictée : parle, le texte s'écrit",
                                crate::dictee::EtatDictee::Ecoute => "Arrêter la dictée",
                                crate::dictee::EtatDictee::Transcription => "Transcription en cours…",
                            };
                            if bouton_micro(ui, &th, etat_dictee, niveau_dictee).on_hover_text(astuce).clicked() {
                                self.dictee.basculer(ctx);
                            }
                            if travaille {
                                if bouton_rond(ui, &th, "■", th.danger, th.fond, true).on_hover_text("Stop (Échap)").clicked() {
                                    self.arreter();
                                }
                                if !vide && ui.add(egui::Button::new(RichText::new("Interrompre et envoyer").size(12.5)).corner_radius(th.r(10))).on_hover_text("Ctrl+Entrée").clicked() {
                                    a_interrompre = true;
                                }
                            }
                            let (u, f) = self.jauge();
                            jauge(ui, &th, u as f32 / f.max(1) as f32, &format!("Contexte : {u} / {f} tokens (≈)"));
                        });
                    });
                });
            // état de la dictée et erreurs, sous la zone de saisie
            let mut effacer_erreur = false;
            match self.dictee.etat() {
                crate::dictee::EtatDictee::Ecoute => {
                    ui.add_space(4.0);
                    ui.label(RichText::new("J'écoute… clique sur le micro pour terminer").color(th.faible).size(12.5));
                }
                crate::dictee::EtatDictee::Transcription => {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Transcription…").color(th.faible).size(12.5));
                }
                crate::dictee::EtatDictee::Repos => {
                    if let Some(e) = &self.dictee.erreur {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(e).color(th.avert).size(12.5));
                            if ui.small_button("✕").on_hover_text("Fermer").clicked() {
                                effacer_erreur = true;
                            }
                        });
                    }
                }
            }
            if effacer_erreur {
                self.dictee.erreur = None;
            }
        });
        ui.add_space(8.0);
        if a_interrompre {
            self.interrompre_et_envoyer(ctx);
        } else if a_envoyer {
            self.envoyer_saisie(ctx);
            self.focus_saisie = true;
        }
    }

    /// Les puces sous la saisie : niveau de réflexion, mode d'autorisation, mode rapide.
    fn puces_saisie(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        let refl = self.reflexion_choisie();
        ui.menu_button(RichText::new(format!("💭 {}", refl.libelle())).size(12.5), |ui| {
            ui.label(RichText::new("Niveau de réflexion").color(th.faible).size(12.0));
            for n in reflexion::TOUS {
                if ui.selectable_label(n == refl, n.libelle()).clicked() {
                    self.reglages.reflexion = n.id().into();
                    self.sauver_reglages();
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Niveau de réflexion (Auto = selon la question)");
        let mode = self.autor.mode();
        let icone = if mode == ModePermission::ToutAutoriser { "🔓" } else { "🛡" };
        ui.menu_button(RichText::new(format!("{icone} {}", mode.court())).size(12.5).color(th.texte), |ui| {
            ui.label(RichText::new("Autorisations (Maj+Tab)").color(th.faible).size(12.0));
            for m in autorisations::MODES {
                if ui.selectable_label(m == mode, m.libelle()).clicked() {
                    self.choisir_permission(m);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Mode d'autorisation des actions de l'agent");
        let rapide = self.reglages.rapide;
        if ui.selectable_label(rapide, RichText::new("⚡ Rapide").size(12.5)).on_hover_text("Modèle le plus rapide disponible, réflexion au minimum").clicked() {
            self.reglages.rapide = !rapide;
            self.sauver_reglages();
        }
    }

    pub fn choisir_permission(&mut self, m: ModePermission) {
        if m == ModePermission::ToutAutoriser {
            self.confirmer_libre = true;
        } else {
            self.autor.tout_autoriser = false;
            self.autor.base = Some(m);
            self.sauver_reglages();
        }
    }

    // ------------------------------------------------------------ le fil de messages

    fn zone_chat(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        let Some(i) = self.index_conv(self.actuelle) else { return };
        let gen_msg = self.generation.as_ref().map(|g| g.msg);
        let travaille = self.generation.is_some();
        let temps = ctx.input(|i| i.time);
        let mut actions: Vec<Action> = Vec::new();
        let nb = self.convs[i].messages.len();
        let bot = crate::agents::id_du_bot(&self.convs[i].agent).and_then(|id| self.bots.bots.iter().find(|b| b.id == id)).cloned();
        let ident = bot.as_ref().map(|b| (b.nom.clone(), b.emoji.clone(), b.couleur));
        if let Some(b) = &bot {
            // l'en-tête de la conversation : avatar et nom du bot, ses outils, son modèle
            let (modele, autonomie) = (if b.fournisseur == "auto" { "modèle automatique".to_string() } else { format!("{} · {}", b.fournisseur, if b.modele.is_empty() { "modèle par défaut" } else { &b.modele }) }, b.autonomie);
            egui::Frame::new().fill(th.panneau).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(14)).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    crate::bots_ui::avatar_bot(ui, &b.emoji, b.couleur, 38.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&b.nom).strong().size(17.0));
                        ui.label(RichText::new(abreger(&b.description, 90)).size(12.0).color(th.faible));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{} {}", autonomie.icone(), autonomie.court())).size(12.0).color(th.accent_txt));
                        ui.label(RichText::new(format!("🛠 {} outil(s) · {modele}", b.outils.len())).size(12.0).color(th.faible));
                    });
                });
            });
        }
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            let largeur = ui.available_width().min(th.colonne);
            ui.vertical_centered(|ui| {
                ui.set_max_width(largeur);
                ui.add_space(16.0);
                if nb == 0 {
                    match &bot {
                        Some(b) => accueil_bot(ui, &th, b, &mut actions),
                        None => ecran_accueil(ui, &th, temps, &mut actions),
                    }
                }
                for (idx, m) in self.convs[i].messages.iter().enumerate() {
                    if m.sous_agent.is_some() {
                        ui.with_layout(Layout::top_down(Align::Min), |ui| crate::bots_ui::carte_sous_agent(ui, &th, m, &mut self.bots.deplies, largeur));
                        ui.add_space(10.0);
                        continue;
                    }
                    let alpha = self.anim.get(&m.id).map(|t| (t.elapsed().as_secs_f32() / if th.effets_lumineux { 0.30 } else { 0.18 }).min(1.0)).unwrap_or(1.0);
                    let en_cours = gen_msg == Some(m.id);
                    let dernier = idx + 1 == nb;
                    let editer = self.edition.as_ref().is_some_and(|(id, _)| *id == m.id);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.set_opacity(alpha);
                        if editer {
                            if let Some((_, texte)) = self.edition.as_mut() {
                                ui.add(egui::TextEdit::multiline(texte).desired_width(f32::INFINITY).desired_rows(3));
                                ui.horizontal(|ui| {
                                    if ui.add(egui::Button::new(RichText::new("Renvoyer").color(th.texte_sur_accent)).fill(th.accent)).clicked() {
                                        actions.push(Action::Modifier(m.id, texte.clone()));
                                    }
                                    if ui.button("Annuler").clicked() {
                                        actions.push(Action::Modifier(m.id, String::new()));
                                    }
                                });
                            }
                        } else {
                            let rect = message(ui, m, &th, en_cours, temps, largeur, &mut self.reflexion_ouverte, ident.as_ref());
                            // la zone de survol inclut la barre d'actions (sous le message), sinon elle disparaît quand on va la cliquer
                            let zone = egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.max.y + 30.0));
                            let survol = ui.rect_contains_pointer(zone);
                            barre_actions(ui, &th, m, idx, survol || dernier, travaille, &mut actions);
                            if !m.arret.is_empty() && dernier && !travaille {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&m.arret).size(12.5).color(th.avert));
                                    if ui.add(egui::Button::new(RichText::new("▶ Continuer").color(th.texte_sur_accent)).fill(th.accent)).clicked() {
                                        actions.push(Action::Continuer);
                                    }
                                });
                            }
                            if m.plan && dernier && !travaille {
                                ui.horizontal(|ui| {
                                    if ui.add(egui::Button::new(RichText::new("Valider le plan").color(th.texte_sur_accent)).fill(th.accent)).clicked() {
                                        actions.push(Action::ValiderPlan);
                                    }
                                    if ui.button("Modifier").clicked() {
                                        actions.push(Action::ModifierPlan);
                                    }
                                });
                            }
                        }
                    });
                    ui.add_space(if th.sans_bulle_ia { 18.0 } else { 10.0 });
                }
                ui.add_space(10.0);
            });
        });
        for a in actions {
            match a {
                Action::Suggestion(s) => {
                    self.saisie = s;
                    self.envoyer_saisie(ctx);
                }
                Action::Copier(t) => ctx.copy_text(t),
                Action::Reessayer(idx) => {
                    if self.generation.is_none() {
                        if let Some(i) = self.index_conv(self.actuelle) {
                            self.convs[i].messages.truncate(idx);
                            self.demarrer(ctx, None, None);
                        }
                    }
                }
                Action::DebutEdition(id, texte) => self.edition = Some((id, texte)),
                Action::Modifier(id, texte) => {
                    self.edition = None;
                    if !texte.trim().is_empty() && self.generation.is_none() {
                        if let Some(i) = self.index_conv(self.actuelle) {
                            if let Some(pos) = self.convs[i].messages.iter().position(|m| m.id == id) {
                                self.convs[i].messages.truncate(pos);
                            }
                            self.demarrer(ctx, Some(texte), None);
                        }
                    }
                }
                Action::ValiderPlan => {
                    self.autor.base = Some(ModePermission::Demander);
                    self.sauver_reglages();
                    self.saisie = "Le plan est validé : exécute-le maintenant.".into();
                    self.envoyer_saisie(ctx);
                }
                Action::Continuer => {
                    if self.generation.is_none() {
                        self.saisie = "Continue : exécute maintenant la suite de la tâche avec les outils, sans l'annoncer.".into();
                        self.envoyer_saisie(ctx);
                    }
                }
                Action::ModifierPlan => {
                    self.saisie = "Modifie le plan : ".into();
                    self.focus_saisie = true;
                }
            }
        }
        if self.generation.is_some() || self.anim.values().any(|t| t.elapsed() < Duration::from_millis(350)) {
            ctx.request_repaint_after(Duration::from_millis(if th.effets_lumineux { 40 } else { 90 }));
        } else {
            self.anim.clear();
        }
    }

    fn notifications(&mut self, ctx: &egui::Context) {
        self.notifs.retain(|(_, t)| t.elapsed() < Duration::from_secs(6));
        if self.notifs.is_empty() {
            return;
        }
        let th = self.theme;
        egui::Area::new(egui::Id::new("notifs")).anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -18.0]).order(egui::Order::Tooltip).show(ctx, |ui| {
            for (t, _) in &self.notifs {
                egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.accent)).corner_radius(th.r(12)).shadow(th.ombre_douce(18)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.label(RichText::new(format!("🔔 {t}")).color(th.texte));
                });
                ui.add_space(4.0);
            }
        });
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn confirmation_libre(&mut self, ctx: &egui::Context) {
        if !self.confirmer_libre {
            return;
        }
        let th = self.theme;
        egui::Window::new("⚠ TOUT AUTORISER").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new("Tu le sais, c'est risqué. Jarvis obéira à tout.").size(17.0).strong().color(th.danger));
            ui.label("Plus aucun accord ne sera demandé, même pour les actions dangereuses.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Je le sais, activer").color(th.libre_texte)).fill(th.libre_fond)).clicked() {
                    self.autor.tout_autoriser = true;
                    self.confirmer_libre = false;
                    self.sauver_reglages();
                }
                if ui.button("Annuler").clicked() {
                    self.confirmer_libre = false;
                }
            });
        });
    }
}

// ---------------------------------------------------------------- éléments dessinés

pub fn voyant(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 4.5, c);
}

pub fn abreger(s: &str, max: usize) -> String {
    if s.chars().count() > max { s.chars().take(max).collect::<String>() + "…" } else { s.to_string() }
}

fn ligne(ui: &mut egui::Ui, nom: &str, valeur: &str, th: &Theme) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new(nom).color(th.faible).size(13.0));
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            ui.add(egui::Label::new(RichText::new(valeur).strong().size(13.0)).wrap());
        });
    });
}

pub fn ligne_nav_fond(ui: &egui::Ui, th: &Theme, rect: egui::Rect, actif: bool, survol: bool) {
    if actif {
        ui.painter().rect_filled(rect, th.r(9), th.carte);
        if th.effets_lumineux {
            let barre = egui::Rect::from_min_size(rect.left_top() + egui::vec2(0.0, 7.0), egui::vec2(3.0, rect.height() - 14.0));
            ui.painter().rect_filled(barre, 2.0, th.accent);
        }
    } else if survol {
        ui.painter().rect_filled(rect, th.r(9), th.carte.gamma_multiply(0.6));
    }
}

/// Un sélecteur à segments. Renvoie l'identifiant choisi s'il change. Un élément avec une infobulle `Some` est grisé.
pub fn segments(ui: &mut egui::Ui, th: &Theme, items: &[(String, &str, Option<String>)], courant: &str) -> Option<String> {
    let mut choix = None;
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for (texte, id, grise) in items {
                let actif = *id == courant;
                let desactive = grise.is_some();
                let col = if actif { th.texte_sur_accent } else if desactive { th.faible } else { th.texte };
                let r = ui.add_enabled(
                    !desactive,
                    egui::Button::new(RichText::new(texte).size(13.0).color(col)).fill(if actif { th.accent } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(th.r(8)).min_size(egui::vec2(0.0, 24.0)),
                );
                let r = if let Some(tip) = grise { r.on_disabled_hover_text(tip) } else { r };
                if r.clicked() && !actif {
                    choix = Some(id.to_string());
                }
            }
        });
    });
    choix
}

/// Le bouton d'envoi : rond (carré arrondi pour les thèmes sobres).
fn bouton_rond(ui: &mut egui::Ui, th: &Theme, symbole: &str, fond: Color32, texte: Color32, actif: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::click());
    let f = if actif {
        if resp.hovered() {
            if th.sans_bulle_ia { th.accent_survol } else { fond.gamma_multiply(1.15) }
        } else {
            fond
        }
    } else {
        th.carte_survol
    };
    if th.sans_bulle_ia {
        ui.painter().rect_filled(rect, 10.0, f);
    } else {
        ui.painter().circle_filled(rect.center(), 17.0, f);
    }
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, symbole, egui::FontId::proportional(16.0), if actif { texte } else { th.faible });
    resp
}

/// Le bouton micro de la dictée : icône plate aux couleurs du thème ; le survol ne change que des couleurs, la taille est fixe.
fn bouton_micro(ui: &mut egui::Ui, th: &Theme, etat: crate::dictee::EtatDictee, niveau: f32) -> egui::Response {
    use crate::dictee::EtatDictee;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::click());
    let actif = etat == EtatDictee::Ecoute;
    let (fond, icone) = if actif {
        (th.accent, th.texte_sur_accent)
    } else if resp.hovered() && etat == EtatDictee::Repos {
        (th.carte_survol, th.texte)
    } else {
        (Color32::TRANSPARENT, th.faible)
    };
    let p = ui.painter();
    p.rect_filled(rect, 10.0, fond);
    let c = rect.center() + egui::vec2(0.0, -1.5);
    p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(0.0, -3.5), egui::vec2(8.0, 12.0)), 4.0, icone);
    let arc: Vec<egui::Pos2> = (0..=12).map(|k| {
        let a = std::f32::consts::PI * k as f32 / 12.0;
        egui::pos2(c.x + 7.0 * a.cos(), c.y - 1.5 + 7.0 * a.sin())
    }).collect();
    p.add(egui::Shape::line(arc, Stroke::new(1.5, icone)));
    p.line_segment([c + egui::vec2(0.0, 5.5), c + egui::vec2(0.0, 9.0)], Stroke::new(1.5, icone));
    p.line_segment([c + egui::vec2(-4.0, 9.0), c + egui::vec2(4.0, 9.0)], Stroke::new(1.5, icone));
    if actif {
        // niveau du micro : une fine barre sous l'icône
        let l = 22.0 * niveau.clamp(0.0, 1.0);
        let y = rect.bottom() - 3.5;
        p.line_segment([egui::pos2(rect.center().x - l / 2.0, y), egui::pos2(rect.center().x + l / 2.0, y)], Stroke::new(2.0, icone));
    }
    resp
}

/// L'anneau « 34 % du contexte ».
fn jauge(ui: &mut egui::Ui, th: &Theme, ratio: f32, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(48.0, 24.0), egui::Sense::hover());
    let c = egui::pos2(rect.left() + 10.0, rect.center().y);
    let r = ratio.clamp(0.0, 1.0);
    let couleur = if ratio >= 0.9 { th.danger } else if ratio >= 0.7 { th.avert } else { th.accent_txt };
    ui.painter().circle_stroke(c, 8.0, Stroke::new(2.5, th.bordure));
    if r > 0.0 {
        let n = 36;
        let pts: Vec<egui::Pos2> = (0..=n)
            .map(|k| {
                let a = -std::f32::consts::FRAC_PI_2 + (k as f32 / n as f32) * r * std::f32::consts::TAU;
                c + egui::vec2(a.cos(), a.sin()) * 8.0
            })
            .collect();
        ui.painter().add(egui::Shape::line(pts, Stroke::new(2.5, couleur)));
    }
    ui.painter().text(egui::pos2(rect.left() + 22.0, rect.center().y), egui::Align2::LEFT_CENTER, format!("{}%", (ratio * 100.0).round() as u32), egui::FontId::proportional(11.5), th.faible);
    resp.on_hover_text(tip);
}

/// L'avatar de Jarvis : un cercle lumineux dessiné (version sobre : anneau et initiale).
pub fn avatar(ui: &mut egui::Ui, th: &Theme, taille: f32, temps: f64, vivant: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(taille, taille), egui::Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    if th.effets_lumineux {
        let pulse = if vivant { ((temps * 2.0).sin() * 0.5 + 0.5) as f32 } else { 0.4 };
        for (k, a) in [(1.0, 0.10), (0.82, 0.16), (0.66, 0.26)] {
            p.circle_filled(c, taille * 0.5 * k * (1.0 + 0.06 * pulse), th.accent.gamma_multiply(a));
        }
        p.circle_filled(c, taille * 0.30, th.accent);
        p.circle_filled(c - egui::vec2(taille * 0.07, taille * 0.08), taille * 0.10, th.texte_sur_accent.gamma_multiply(0.35));
    } else {
        p.circle_filled(c, taille * 0.5, th.carte);
        p.circle_stroke(c, taille * 0.5, Stroke::new(1.0, th.bordure));
        p.text(c, egui::Align2::CENTER_CENTER, "J", egui::FontId::new(taille * 0.55, if th.serif { egui::FontFamily::Name("serif".into()) } else { egui::FontFamily::Proportional }), if th.plat { th.texte } else { th.accent_txt });
    }
}

pub fn logo_petit(ui: &mut egui::Ui, th: &Theme) {
    avatar(ui, th, 26.0, 0.0, false);
}

/// L'écran d'accueil : gros logo animé et 4 cartes de suggestions.
/// L'accueil d'une conversation avec un bot : avatar, description et ses phrases d'amorce.
fn accueil_bot(ui: &mut egui::Ui, th: &Theme, b: &crate::bots::Bot, actions: &mut Vec<Action>) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        crate::bots_ui::avatar_bot(ui, &b.emoji, b.couleur, 84.0);
        ui.add_space(8.0);
        ui.label(RichText::new(&b.nom).size(26.0).strong());
        ui.label(RichText::new(&b.description).color(th.faible).size(14.5));
        ui.add_space(18.0);
        let l = ((ui.available_width() - 12.0) / 2.0).min(360.0);
        let amorces = b.amorces_utiles();
        for ligne in amorces.chunks(2) {
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - 2.0 * l - 10.0) / 2.0).max(0.0));
                for texte in ligne {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(l, 52.0), egui::Sense::click());
                    let f = if resp.hovered() { th.carte_survol } else { th.carte };
                    ui.painter().rect(rect, th.r(14), f, Stroke::new(1.0, if resp.hovered() { th.accent } else { th.bordure }), egui::StrokeKind::Inside);
                    ui.painter().text(rect.left_center() + egui::vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, abreger(texte, 40), egui::FontId::proportional(14.0), th.texte);
                    if resp.clicked() {
                        actions.push(Action::Suggestion(texte.to_string()));
                    }
                }
            });
        }
    });
}
fn ecran_accueil(ui: &mut egui::Ui, th: &Theme, temps: f64, actions: &mut Vec<Action>) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        let t = if th.effets_lumineux { temps } else { 0.0 };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(110.0, 110.0), egui::Sense::hover());
        let c = rect.center();
        let p = ui.painter();
        if th.effets_lumineux {
            for k in 0..3 {
                let ph = ((t * 0.8 + k as f64 * 0.33) % 1.0) as f32;
                p.circle_stroke(c, 28.0 + ph * 28.0, Stroke::new(1.5, th.accent.gamma_multiply(0.5 * (1.0 - ph))));
            }
            p.circle_filled(c, 40.0, th.accent.gamma_multiply(0.18));
            p.circle_filled(c, 28.0, th.accent);
            p.circle_filled(c - egui::vec2(8.0, 9.0), 10.0, th.texte_sur_accent.gamma_multiply(0.35));
        } else {
            p.circle_filled(c, 34.0, th.carte);
            p.circle_stroke(c, 34.0, Stroke::new(1.0, th.bordure));
            p.text(c, egui::Align2::CENTER_CENTER, "J", egui::FontId::new(36.0, if th.serif { egui::FontFamily::Name("serif".into()) } else { egui::FontFamily::Proportional }), if th.plat { th.texte } else { th.accent_txt });
        }
        ui.add_space(8.0);
        let titre = RichText::new("Bonjour, je suis Jarvis").size(28.0).strong();
        ui.label(if th.serif { titre.family(egui::FontFamily::Name("serif".into())) } else { titre });
        ui.label(RichText::new("Pose-moi une question, ou essaie une de ces idées.").color(th.faible).size(15.0));
        ui.add_space(20.0);
        let cartes = [
            ("🤖", "Où est mon bot ?", "Retrouve l'état de tes bots et de Jarvis"),
            ("📅", "Résume ma journée", "Tâches, rappels et conversations du jour"),
            ("🗂", "Range mes téléchargements", "Propose un classement du dossier"),
            ("📰", "Quoi de neuf en IA ?", "Les nouveautés, en quelques lignes"),
        ];
        let l = ((ui.available_width() - 12.0) / 2.0).min(360.0);
        for ligne in cartes.chunks(2) {
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - 2.0 * l - 10.0) / 2.0).max(0.0));
                for (ic, titre, sous) in ligne {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(l, 74.0), egui::Sense::click());
                    let f = if resp.hovered() { th.carte_survol } else { th.carte };
                    ui.painter().rect(rect, th.r(14), f, Stroke::new(1.0, if resp.hovered() { th.accent } else { th.bordure }), egui::StrokeKind::Inside);
                    ui.painter().text(rect.left_top() + egui::vec2(16.0, 22.0), egui::Align2::LEFT_CENTER, *ic, egui::FontId::proportional(20.0), if th.plat { th.texte } else { th.accent_txt });
                    ui.painter().text(rect.left_top() + egui::vec2(46.0, 22.0), egui::Align2::LEFT_CENTER, *titre, egui::FontId::proportional(15.0), th.texte);
                    ui.painter().text(rect.left_top() + egui::vec2(46.0, 48.0), egui::Align2::LEFT_CENTER, *sous, egui::FontId::proportional(12.5), th.faible);
                    if resp.clicked() {
                        actions.push(Action::Suggestion(titre.to_string()));
                    }
                }
            });
        }
    });
}

/// Une ligne de petits boutons sous le message : copier, réessayer, modifier, tokens au survol.
fn barre_actions(ui: &mut egui::Ui, th: &Theme, m: &Message, idx: usize, visible: bool, travaille: bool, actions: &mut Vec<Action>) {
    let user = m.role == "user";
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), if user { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }, |ui| {
        // hauteur réservée même quand la barre est cachée : sinon la mise en page bouge au survol et la barre clignote
        ui.set_height(30.0);
        if !visible || m.contenu.is_empty() {
            return;
        }
        let petit = |t: &str| egui::Button::new(RichText::new(t).size(12.0).color(th.faible)).frame(false);
        if ui.add(petit("📋 Copier")).clicked() {
            actions.push(Action::Copier(m.contenu.clone()));
        }
        if user && !travaille && ui.add(petit("✏ Modifier")).clicked() {
            actions.push(Action::DebutEdition(m.id, m.contenu.clone()));
        }
        if !user && !travaille && ui.add(petit("↻ Réessayer")).clicked() {
            actions.push(Action::Reessayer(idx));
        }
        let tokens = m.contenu.chars().count() / 4;
        let cout = estimer_cout(&m.fournisseur, 0, tokens);
        ui.label(RichText::new(format!("≈ {tokens} tokens{}", if cout > 0.0 && !user { format!(" · ≈ {cout:.4} $") } else { String::new() })).size(11.5).color(th.faible));
    });
}

/// Prix indicatifs (dollars par million de tokens, entrée / sortie) : une estimation, pas une facture.
pub fn prix(fournisseur: &str) -> (f64, f64) {
    let f = fournisseur.to_lowercase();
    if f.contains("anthropic") {
        (3.0, 15.0)
    } else if f.contains("openai") {
        (0.4, 1.6)
    } else if f.contains("gemini") || f.contains("google") {
        (0.3, 2.5)
    } else if f.contains("mistral") {
        (0.2, 0.6)
    } else if f.contains("deepseek") {
        (0.27, 1.1)
    } else if f.contains("groq") {
        (0.15, 0.6)
    } else {
        (0.0, 0.0) // NVIDIA (crédits gratuits), serveurs locaux, GitHub Models, OpenRouter variable
    }
}

pub fn estimer_cout(fournisseur: &str, tokens_in: usize, tokens_out: usize) -> f64 {
    let (pi, po) = prix(fournisseur);
    (tokens_in as f64 * pi + tokens_out as f64 * po) / 1_000_000.0
}

/// Un message du fil. Renvoie son rectangle (pour détecter le survol).
fn message(ui: &mut egui::Ui, m: &Message, th: &Theme, en_cours: bool, temps: f64, largeur: f32, ouverts: &mut HashMap<u64, bool>, ident: Option<&(String, String, [u8; 3])>) -> egui::Rect {
    let user = m.role == "user";
    if user {
        let g = ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            egui::Frame::new()
                .fill(th.bulle_user)
                .stroke(if th.sans_bulle_ia { Stroke::new(1.0, th.bordure) } else { Stroke::new(1.0, th.accent2.gamma_multiply(0.4)) })
                .corner_radius(th.r(16))
                .shadow(th.ombre_douce(12))
                .inner_margin(egui::Margin::symmetric(16, 11))
                .show(ui, |ui| {
                    ui.set_max_width(largeur * 0.78);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(egui::Label::new(RichText::new(&m.contenu).size(15.0).color(th.texte_user)).wrap());
                        if m.injecte {
                            ui.label(RichText::new("reçu pendant le travail").size(11.5).color(th.texte_user.gamma_multiply(0.7)));
                        }
                    });
                });
        });
        return g.response.rect;
    }
    // assistant
    let contenu = |ui: &mut egui::Ui, ouverts: &mut HashMap<u64, bool>| {
        ui.horizontal(|ui| {
            match ident {
                Some((nom, emoji, couleur)) => {
                    crate::bots_ui::avatar_bot(ui, emoji, *couleur, 24.0);
                    ui.label(RichText::new(nom).strong().size(14.0));
                }
                None => {
                    avatar(ui, th, 24.0, temps, en_cours);
                    ui.label(RichText::new("Jarvis").strong().size(14.0));
                }
            }
            if !m.fournisseur.is_empty() {
                let (txt, col) = if m.secours { ("Secours", th.avert) } else if m.local { ("💻 Local", th.succes) } else { ("☁️ Cloud", th.accent_txt) };
                egui::Frame::new().fill(col.gamma_multiply(0.16)).corner_radius(th.r(6)).inner_margin(egui::Margin::symmetric(7, 1)).show(ui, |ui| {
                    ui.label(RichText::new(txt).size(11.5).strong().color(col));
                });
                ui.label(RichText::new(format!("{} · {}", m.fournisseur, m.modele)).size(11.5).color(th.faible));
            }
            if !m.heure.is_empty() {
                ui.label(RichText::new(&m.heure).size(11.5).color(th.faible));
            }
        });
        ui.add_space(4.0);
        if !m.plan_liste.is_empty() {
            liste_plan(ui, &m.plan_liste, th);
            ui.add_space(6.0);
        }
        crate::pyramide::bloc_message(ui, &m.pyramide, th, m.id);
        bloc_web(ui, m, th);
        // le bloc « 💭 Réflexion »
        if !m.reflexion.is_empty() {
            let ouvert = ouverts.get(&m.id).copied().unwrap_or(en_cours && m.contenu.is_empty());
            let titre = if m.reflexion_s > 0 { format!("💭 Réflexion ({} s)", m.reflexion_s) } else if en_cours && m.contenu.is_empty() { "💭 Réflexion en cours…".to_string() } else { "💭 Réflexion".to_string() };
            let r = egui::CollapsingHeader::new(RichText::new(titre).size(13.0).color(th.faible)).id_salt(("refl", m.id)).open(Some(ouvert)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&m.reflexion).size(13.0).italics().color(th.faible)).wrap());
            });
            if r.header_response.clicked() {
                ouverts.insert(m.id, !ouvert);
            }
            ui.add_space(4.0);
        }
        if m.contenu.is_empty() && en_cours {
            if m.reflexion.is_empty() {
                ui.horizontal(|ui| {
                    for k in 0..3 {
                        let phase = if th.effets_lumineux { ((temps * 3.0 - k as f64 * 0.6).sin() * 0.5 + 0.5) as f32 } else { 0.5 };
                        let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
                        let haut = if th.effets_lumineux { phase * 4.0 } else { 0.0 };
                        ui.painter().circle_filled(r.center() - egui::vec2(0.0, haut), 3.5, th.accent_txt.gamma_multiply(0.35 + 0.65 * phase));
                    }
                    ui.label(RichText::new("Jarvis réfléchit…").size(13.0).color(th.faible));
                });
            }
        } else {
            markdown::afficher(ui, &m.contenu, th, en_cours, temps);
        }
        liste_sources(ui, m, th);
    };
    if th.sans_bulle_ia {
        let g = ui.scope(|ui| {
            ui.set_width(largeur);
            contenu(ui, ouverts);
        });
        g.response.rect
    } else {
        let g = egui::Frame::new().fill(th.bulle_ia).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(16)).shadow(th.ombre_douce(14)).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(largeur * 0.94 - 34.0);
            contenu(ui, ouverts);
        });
        g.response.rect
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.traiter_evenements(ctx);
        self.api_traiter(ctx);
        self.suivre_theme(ctx);
        self.moteur_automatisations(ctx);
        let th = self.theme;
        let toujours_avant = self.autor.toujours.len();

        // la barre de titre Windows suit le thème (la fenêtre n'existe qu'après la première image)
        if self.dwm_indice != th.indice || self.dwm_essais < 6 {
            self.dwm_essais = self.dwm_essais.saturating_add(1);
            themes::barre_de_titre(&th);
            self.dwm_indice = th.indice;
        }

        // raccourcis : Maj+Tab (mode d'autorisation), Échap (stop, ou retour des réglages)
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab)) {
            let suivant = self.autor.mode().suivant();
            self.choisir_permission(suivant);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.vue == Vue::Reglages {
                self.vue = Vue::Chat;
            } else if self.generation.is_some() {
                self.arreter();
            }
        }

        // fond (dégradé ou plat) et décor animé du thème
        let plein = root.max_rect();
        th.peindre_fond(root.painter(), plein);
        if self.reglages.decors && self.reglages.mode_app != "bots" && self.vue == Vue::Chat {
            th.peindre_decor(root.painter(), plein, ctx.input(|i| i.time));
            if th.deco != 0 {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        if self.vue == Vue::Reglages {
            reglages_pages::afficher(self, root, ctx);
        } else {
            self.vue_chat(root, ctx);
        }

        self.confirmation_libre(ctx);
        self.fenetre_conseil(ctx);
        self.notifications(ctx);
        self.pc_maj_deblocage();
        crate::navmodeles_ui::fenetre_selecteur(self, ctx);
        crate::materiel_ui::fenetre_confirmation(self, ctx);
        crate::tuto_nvidia::fenetre(self, ctx);
        reglages_pages::assistant_premier_lancement(self, ctx);

        if self.autor.toujours.len() != toujours_avant {
            self.sauver_reglages();
        }
        if self.sale && self.dernier_enregistrement.elapsed() > Duration::from_secs(10) {
            self.sauver_conversations();
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.dictee.arreter_tout();
        crate::api_studio::supprimer_api_json(&stockage::dossier());
        if let Some(g) = &self.generation {
            g.stop.store(true, Ordering::Relaxed);
        }
        self.sauver_conversations();
        self.sauver_reglages();
        self.sauver_autos();
    }
}

impl App {
    fn vue_chat(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let th = self.theme;
        if !self.autor.en_attente.is_empty() {
            egui::Panel::top("accord").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 8))).show(root, |ui| {
                if let Some(d) = autorisations::bandeau(ui, &self.autor, &th) {
                    self.autor.repondre(d);
                }
            });
        }
        egui::Panel::top("entete").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 8))).show(root, |ui| {
            self.barre_haut(ui, ctx);
        });
        // largeurs des deux colonnes, bornées : liste 180-480, panneau de droite 220-520, le chat garde au moins 360 px
        let total = root.max_rect().width();
        let ouvert_droit = self.reglages.panneau_droit && self.reglages.mode_app != "bots";
        let lg = largeur_gauche_effective(self.reglages.larg_gauche, if ouvert_droit { self.reglages.larg_droite } else { 0.0 }, total);
        let gauche = egui::Panel::left("gauche")
            .resizable(false)
            .exact_size(lg)
            .frame(egui::Frame::new().fill(th.panneau).stroke(Stroke::new(1.0, th.bordure)).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(root, |ui| self.colonne_gauche(ui));
        let mut ouvert = ouvert_droit;
        let ld = largeur_droite_effective(self.reglages.larg_droite, lg, total);
        let droite = egui::Panel::right("droite")
            .resizable(false)
            .exact_size(ld)
            .frame(egui::Frame::new().fill(th.panneau).stroke(Stroke::new(1.0, th.bordure)).inner_margin(egui::Margin::symmetric(12, 4)))
            .show_collapsible(root, &mut ouvert, |ui| self.colonne_droite(ui));
        let mut a_sauver = false;
        let rg = gauche.response.rect;
        let (sortie, fin) = bordure_redimensionnable(root, "bordure_gauche", rg.right(), rg.top(), rg.bottom(), &th);
        if let Some(x) = sortie {
            self.reglages.larg_gauche = largeur_gauche_effective(x - rg.left(), if ouvert_droit { ld } else { 0.0 }, total);
        }
        a_sauver |= fin == FinBordure::Termine;
        if fin == FinBordure::DoubleClic {
            self.reglages.larg_gauche = LARG_GAUCHE_DEFAUT;
            a_sauver = true;
        }
        if let Some(d) = droite {
            let rd = d.response.rect;
            let (sortie, fin) = bordure_redimensionnable(root, "bordure_droite", rd.left(), rd.top(), rd.bottom(), &th);
            if let Some(x) = sortie {
                self.reglages.larg_droite = largeur_droite_effective(rd.right() - x, lg, total);
            }
            a_sauver |= fin == FinBordure::Termine;
            if fin == FinBordure::DoubleClic {
                self.reglages.larg_droite = LARG_DROITE_DEFAUT;
                a_sauver = true;
            }
        }
        if a_sauver {
            self.sauver_reglages(); // une seule écriture, à la fin du glissement
        }
        let mode = self.reglages.mode_app.clone();
        if mode != "bots" {
            egui::Panel::bottom("saisie").frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 0))).show(root, |ui| {
                self.zone_saisie(ui, ctx);
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 0))).show(root, |ui| {
            if mode == "bots" {
                self.vue_bots(ui, ctx);
            } else {
                self.zone_chat(ui, ctx);
            }
        });
    }
}

/// Texte qui passe à la ligne, abrégé à `lignes` lignes (« … » à la fin) ; le texte complet s'affiche en infobulle au survol.
/// Un mot trop long (JSON, chemin, URL) est coupé au lieu de déborder.
pub fn texte_abrege(ui: &mut egui::Ui, mut job: LayoutJob, complet: &str, lignes: usize) -> egui::Response {
    job.wrap.max_rows = lignes;
    job.wrap.break_anywhere = true;
    let r = ui.add(egui::Label::new(job).wrap());
    if complet.chars().count() > 30 { r.on_hover_text(complet) } else { r }
}

/// Un texte simple abrégé (voir `texte_abrege`).
fn texte_abrege_simple(ui: &mut egui::Ui, texte: &str, fonte: FontId, couleur: Color32, lignes: usize) {
    let mut job = LayoutJob::default();
    job.append(texte, 0.0, TextFormat { font_id: fonte, color: couleur, ..Default::default() });
    texte_abrege(ui, job, texte, lignes);
}

// ---------------------------------------------------------------- bordures redimensionnables

pub const LARG_GAUCHE_DEFAUT: f32 = 250.0;
pub const LARG_DROITE_DEFAUT: f32 = 300.0;
const CHAT_MIN: f32 = 360.0;

fn borne(v: f32, min: f32, max: f32) -> f32 {
    let v = if v.is_finite() { v } else { min };
    v.clamp(min, max.max(min))
}

/// Largeur de la liste de gauche : 180 à 480 px, et le chat (au milieu) garde au moins 360 px.
pub fn largeur_gauche_effective(voulue: f32, droite: f32, total: f32) -> f32 {
    borne(voulue, 180.0, (total - droite - CHAT_MIN).min(480.0))
}

/// Largeur du panneau de droite : 220 à 520 px, et le chat garde au moins 360 px.
pub fn largeur_droite_effective(voulue: f32, gauche: f32, total: f32) -> f32 {
    borne(voulue, 220.0, (total - gauche - CHAT_MIN).min(520.0))
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum FinBordure {
    Rien,
    Termine,
    DoubleClic,
}

/// Poignée de 6 px sur une bordure verticale : curseur ↔ au survol, fine ligne d'accent de 2 px au survol et pendant le
/// glissement. Seule la COULEUR de la ligne change (pas de clignotement de mise en page).
/// Renvoie la position x du pointeur pendant le glissement, et l'état de fin (glissement terminé / double-clic).
fn bordure_redimensionnable(ui: &mut egui::Ui, id: &str, x: f32, haut: f32, bas: f32, th: &Theme) -> (Option<f32>, FinBordure) {
    let zone = egui::Rect::from_min_max(egui::pos2(x - 3.0, haut), egui::pos2(x + 3.0, bas));
    let r = ui.interact(zone, egui::Id::new(id), egui::Sense::click_and_drag());
    let actif = r.hovered() || r.dragged();
    if actif {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    ui.painter().line_segment([egui::pos2(x, haut), egui::pos2(x, bas)], Stroke::new(2.0, if actif { th.accent } else { Color32::TRANSPARENT }));
    let fin = if r.double_clicked() {
        FinBordure::DoubleClic
    } else if r.drag_stopped() {
        FinBordure::Termine
    } else {
        FinBordure::Rien
    };
    let pos = if r.dragged() { r.interact_pointer_pos().map(|p| p.x) } else { None };
    (pos, fin)
}

// ---------------------------------------------------------------- activité, plan et sources

/// Une ligne de l'onglet « Activité » : icône, heure, statut, durée ; extrait ou paramètres dépliables ; URL cliquable.
fn ligne_activite(ui: &mut egui::Ui, l: &Ligne, th: &Theme) {
    let (icone, titre, detail) = l.evt.resume();
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(icone).size(14.0));
            ui.label(RichText::new(&l.heure).monospace().size(11.0).color(th.accent_txt));
            ui.label(RichText::new(l.statut.icone()).size(12.0));
            if l.duree_ms > 0 {
                ui.label(RichText::new(if l.duree_ms >= 1000 { format!("{:.1} s", l.duree_ms as f32 / 1000.0) } else { format!("{} ms", l.duree_ms) }).size(11.0).color(th.faible));
            }
        });
        texte_abrege_simple(ui, &titre, FontId::proportional(12.5), th.texte, 3);
        match &l.evt {
            EvenementActivite::PageOuverte { url, .. } => {
                if ui.link(RichText::new(abreger(url, 70)).size(11.5)).on_hover_text(format!("Ouvrir dans le navigateur : {url}")).clicked() {
                    crate::outils_pc::ouvrir_url(url);
                }
            }
            EvenementActivite::PageLue { extrait, .. } => {
                egui::CollapsingHeader::new(RichText::new("Voir l'extrait lu").size(12.0).color(th.faible)).id_salt(("ext", l.id)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(extrait).size(11.5).color(th.faible)).wrap());
                });
            }
            EvenementActivite::OutilAppele { args, resultat, .. } => {
                if l.statut != Statut::EnCours && !resultat.is_empty() {
                    texte_abrege_simple(ui, &resultat.replace('\n', " "), FontId::proportional(11.5), th.faible, 3);
                }
                egui::CollapsingHeader::new(RichText::new("Détails").size(12.0).color(th.faible)).id_salt(("det", l.id)).show(ui, |ui| {
                    texte_abrege_simple(ui, &format!("Paramètres : {}", if args.is_empty() { "(aucun)" } else { args }), FontId::monospace(11.0), th.texte, 3);
                    texte_abrege_simple(ui, &format!("Résultat : {}", abreger(resultat, 600)), FontId::proportional(11.5), th.faible, 3);
                });
            }
            _ => {
                if !detail.is_empty() {
                    texte_abrege_simple(ui, &detail, FontId::proportional(12.0), th.faible, 3);
                }
            }
        }
    });
}

/// La liste d'étapes de l'agent avec cases à cocher (affichage seul).
fn liste_plan(ui: &mut egui::Ui, etapes: &[crate::stockage::EtapePlan], th: &Theme) {
    let faites = etapes.iter().filter(|e| e.fait).count();
    ui.label(RichText::new(format!("📋 Plan · {faites}/{} étapes", etapes.len())).strong().size(13.0).color(th.accent_txt));
    for e in etapes {
        let (case, t) = if e.fait { ("☑", RichText::new(&e.texte).size(13.0).strikethrough().color(th.faible)) } else { ("☐", RichText::new(&e.texte).size(13.0)) };
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(case).size(14.0).color(if e.fait { th.succes } else { th.texte }));
            ui.add(egui::Label::new(t).wrap());
        });
    }
}

/// Le bloc repliable « 🔎 A cherché « … » · 6 sites consultés » au-dessus de la réponse.
fn bloc_web(ui: &mut egui::Ui, m: &Message, th: &Theme) {
    let lues: Vec<&crate::stockage::SourceWeb> = m.sources.iter().filter(|s| s.lu).collect();
    if m.recherches.is_empty() && lues.is_empty() {
        return;
    }
    let q = match m.recherches.as_slice() {
        [] => String::new(),
        [a] => format!("A cherché « {} »", abreger(a, 60)),
        [a, reste @ ..] => format!("A cherché « {} » et {} autre(s)", abreger(a, 50), reste.len()),
    };
    let titre = match (q.is_empty(), lues.len()) {
        (false, 0) => format!("🔎 {q}"),
        (false, n) => format!("🔎 {q} · {n} site{} consulté{}", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" }),
        (true, n) => format!("🌐 {n} site{} consulté{}", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" }),
    };
    egui::CollapsingHeader::new(RichText::new(titre).size(13.0).color(th.faible)).id_salt(("web", m.id)).show(ui, |ui| {
        for r in &m.recherches {
            ui.label(RichText::new(format!("🔎 {r}")).size(12.5).color(th.faible));
        }
        for s in &lues {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("[{}]", s.n)).monospace().size(12.0).color(th.accent_txt));
                if ui.link(RichText::new(format!("{} · {}", abreger(&s.titre, 50), crate::activite::domaine(&s.url))).size(12.5)).on_hover_text(&s.url).clicked() {
                    crate::outils_pc::ouvrir_url(&s.url);
                }
            });
        }
    });
    ui.add_space(4.0);
}

/// La liste « Sources » cliquable en bas de la réponse : les sources citées [n], sinon les pages lues.
fn liste_sources(ui: &mut egui::Ui, m: &Message, th: &Theme) {
    let mut a_montrer: Vec<&crate::stockage::SourceWeb> = m.sources.iter().filter(|s| m.contenu.contains(&format!("[{}]", s.n))).collect();
    if a_montrer.is_empty() {
        a_montrer = m.sources.iter().filter(|s| s.lu).collect();
    }
    if a_montrer.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Sources").strong().size(12.5).color(th.faible));
    for s in a_montrer {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("[{}]", s.n)).monospace().size(12.0).color(th.accent_txt));
            let nom = if s.titre.is_empty() { crate::activite::domaine(&s.url) } else { format!("{} · {}", abreger(&s.titre, 60), crate::activite::domaine(&s.url)) };
            if ui.link(RichText::new(nom).size(12.5)).on_hover_text(&s.url).clicked() {
                crate::outils_pc::ouvrir_url(&s.url);
            }
        });
    }
}