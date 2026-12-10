//! L'exécution des bots : exécuteur sans interface (même routeur et même boucle d'agent que le chat), sous-agents de délégation,
//! boucle de décision du flux « Pour toi », conseil des bots, aperçu et génération de l'éditeur.
//!
//! Tout tourne dans des fils de travail ; l'interface reçoit des `BotEvt` (dans `Evt::Bot`) par le canal habituel.
//! Avec une clé API, plusieurs fils peuvent tourner en parallèle ; en mode Local, l'application n'en lance qu'un à la fois.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::activite::Emetteur;
use crate::autorisations::{Decision, ModePermission, Niveau};
use crate::bots::{self, ActionBot, Annulation, Bot, Carte, EntreeDecision, EtatCarte, StatutDecision, Verdict, Vote};
use crate::cles::Coffre;
use crate::fournisseurs::{self, Fournisseur};
use crate::outils::{ConfigOutils, Registre};
use crate::pont_jarvis::Pont;
use crate::reflexion::Niveau as Reflexion;
use crate::routeur::{self, Evt, Travail};
use crate::stockage::{self, Reglages, maintenant_ms};

/// Ce que les fils de travail renvoient à l'interface.
pub enum BotEvt {
    SousAgent { conv: u64, msg: u64, maj: MajSousAgent },
    /// Une étape du flux : une carte « Pour toi » et/ou une décision à noter au journal.
    Flux { bot_id: String, carte: Option<Carte>, decision: Option<EntreeDecision>, fini: bool, note: String },
    /// Le résultat de l'action d'une carte acceptée.
    ActionFaite { carte: u64, resultat: Result<String, String>, decision: EntreeDecision },
    Apercu { id: u64, texte: String, fin: bool, secours: bool },
    Conseil { id: u64, idx: usize, avis: String, vote: Option<Vote>, secours: bool },
    Generation { id: u64, resultat: Result<Bot, String> },
}

pub enum MajSousAgent {
    Activite(String),
    Texte(String),
    Fin { ok: bool, duree_ms: u64 },
}

/// L'environnement d'un fil de travail (tout est cloné : le fil ne touche jamais à l'interface).
#[derive(Clone)]
pub struct Contexte {
    pub reglages: Reglages,
    pub coffre: Coffre,
    pub pont: Pont,
    pub tx: Sender<Evt>,
    pub ctx: eframe::egui::Context,
    pub mode: ModePermission,
}

impl Contexte {
    /// Au moins une clé d'API cloud et l'interrupteur n'est pas sur « Local ».
    pub fn complet(&self) -> bool {
        est_complet(&self.reglages, &self.coffre)
    }
    fn envoyer(&self, e: BotEvt) {
        let _ = self.tx.send(Evt::Bot(e));
        self.ctx.request_repaint();
    }
}

pub fn est_complet(r: &Reglages, c: &Coffre) -> bool {
    (r.provenance != "local" && fournisseurs::construire(r, c).iter().any(|f| !f.local() && f.a_une_cle())) || crate::catalogue_local::local_complet()
}

static COMPTEUR: AtomicU64 = AtomicU64::new(0);

pub fn nouvel_id() -> u64 {
    maintenant_ms() * 1000 + COMPTEUR.fetch_add(1, Ordering::Relaxed) % 1000
}

// ---------------------------------------------------------------- l'exécuteur

pub struct Demande {
    pub bot: Bot,
    pub messages: Vec<(String, String)>,
    pub permission: ModePermission,
    pub refus_auto: bool,
    /// Ajouté au prompt système (mission, format de réponse…).
    pub extra: String,
    /// Aucun outil : conversation simple.
    pub sans_outils: bool,
}

pub struct Sortie {
    pub texte: String,
    pub secours: bool,
    pub fournisseur: String,
    pub modele: String,
    pub duree_ms: u64,
}

pub enum Progres {
    Activite(String),
    Texte(String),
}

/// Les fournisseurs, avec le fournisseur et le modèle préférés du bot.
pub fn fournisseurs_du_bot(c: &Contexte, bot: &Bot) -> (Vec<Box<dyn Fournisseur>>, String) {
    let mut r = c.reglages.clone();
    if bot.fournisseur != "auto" && !bot.modele.trim().is_empty() {
        if bot.fournisseur == fournisseurs::ID_PERSO {
            r.perso.modele = bot.modele.clone();
        } else {
            r.modeles.insert(bot.fournisseur.clone(), bot.modele.clone());
        }
    }
    let fs = fournisseurs::construire(&r, &c.coffre);
    let mode = if bot.fournisseur != "auto" && fs.iter().any(|f| f.id() == bot.fournisseur && f.configure()) { bot.fournisseur.clone() } else { "auto".to_string() };
    (fs, mode)
}

/// Le registre d'outils limité à ceux du bot.
pub fn registre_du_bot(c: &Contexte, bot: &Bot, permission: ModePermission, em: Emetteur, stop: Arc<AtomicBool>) -> Registre {
    let cfg = ConfigOutils::construire(&c.reglages, &c.coffre, permission, em, stop);
    let mut r = Registre::standard(&c.pont, cfg);
    r.retenir(&bot.outils);
    r
}

fn emetteur_muet(c: &Contexte) -> Emetteur {
    let (tx, _rx) = channel();
    Emetteur::new(tx, c.ctx.clone(), 0, 0)
}

/// Exécute une demande jusqu'au bout (bloquant) : à appeler dans un fil.
pub fn executer(c: &Contexte, d: Demande, stop: Arc<AtomicBool>, progres: &mut dyn FnMut(Progres)) -> Sortie {
    let debut = Instant::now();
    let (tx, rx) = channel::<Evt>();
    let em = Emetteur::new(tx.clone(), c.ctx.clone(), 0, 0);
    let (fs, mode) = fournisseurs_du_bot(c, &d.bot);
    let agent = !d.sans_outils && !d.bot.outils.is_empty();
    let registre = if agent { registre_du_bot(c, &d.bot, d.permission, em.clone(), stop.clone()) } else { Registre::default() };
    let mut systeme = d.bot.prompt(&bots::resumer_prefs(&bots::charger_prefs(&d.bot.id)));
    if !d.extra.trim().is_empty() {
        systeme.push_str(&format!("\n\n{}", d.extra.trim()));
    }
    routeur::lancer(Travail {
        conv: 0,
        msg: 0,
        messages: d.messages,
        systeme,
        mode,
        mode_app: if agent { "agent".into() } else { "chat".into() },
        permission: d.permission,
        reflexion: Reflexion::depuis(&d.bot.reflexion),
        rapide: false,
        provenance: c.reglages.provenance.clone(),
        boite: Default::default(),
        compacter: false,
        fournisseurs: fs,
        registre,
        em,
        max_etapes: c.reglages.max_etapes.clamp(1, 15),
        refus_auto: d.refus_auto,
        pont: c.pont.clone(),
        tx,
        ctx: c.ctx.clone(),
        stop: stop.clone(),
        tampon_resume: Mutex::new(String::new()),
        pyr: None,
    });
    let mut s = Sortie { texte: String::new(), secours: false, fournisseur: String::new(), modele: String::new(), duree_ms: 0 };
    loop {
        let Ok(e) = rx.recv_timeout(Duration::from_secs(300)) else {
            stop.store(true, Ordering::Relaxed);
            break;
        };
        match e {
            Evt::Morceau { texte, .. } => {
                s.texte.push_str(&texte);
                progres(Progres::Texte(texte));
            }
            Evt::Choix { fournisseur, modele, secours, .. } => {
                s.fournisseur = fournisseur;
                s.modele = modele;
                s.secours = secours;
            }
            Evt::ActiviteDebut { evt, .. } => {
                let (i, t, _) = evt.resume();
                progres(Progres::Activite(format!("{i} {t}")));
            }
            Evt::Accord { outil, niveau, detail, reponse } => {
                // l'accord passe par le bandeau de l'application (mode Demander…)
                if c.tx.send(Evt::Accord { outil, niveau, detail, reponse: reponse.clone() }).is_err() {
                    let _ = reponse.send(Decision::Refuser);
                }
                c.ctx.request_repaint();
            }
            Evt::Fin { .. } => break,
            _ => {}
        }
    }
    s.duree_ms = debut.elapsed().as_millis() as u64;
    s
}

// ---------------------------------------------------------------- sous-agents (délégation « @Chercheur … »)

/// Confie une sous-tâche à un bot. L'activité en direct, le texte et la fin reviennent à l'interface (`BotEvt::SousAgent`).
pub fn lancer_sous_agent(c: Contexte, conv: u64, msg: u64, bot: Bot, tache: String, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name(format!("sous-agent-{}", bot.id)).spawn(move || {
        let debut = Instant::now();
        let permission = c.mode;
        let d = Demande { bot, messages: vec![("user".into(), tache)], permission, refus_auto: false, extra: "Tu travailles comme SOUS-AGENT : une tâche t'est confiée par l'agent principal. Réponds directement avec le résultat, de façon concise et vérifiable.".into(), sans_outils: false };
        let mut progres = |p: Progres| match p {
            Progres::Activite(a) => c.envoyer(BotEvt::SousAgent { conv, msg, maj: MajSousAgent::Activite(a) }),
            Progres::Texte(t) => c.envoyer(BotEvt::SousAgent { conv, msg, maj: MajSousAgent::Texte(t) }),
        };
        let s = executer(&c, d, stop.clone(), &mut progres);
        let ok = !s.secours && !s.texte.trim().is_empty() && !stop.load(Ordering::Relaxed);
        c.envoyer(BotEvt::SousAgent { conv, msg, maj: MajSousAgent::Fin { ok, duree_ms: debut.elapsed().as_millis() as u64 } });
    });
}

// ---------------------------------------------------------------- flux « Pour toi » : Observer → Réfléchir → Proposer → Agir → Apprendre

pub struct Proposition {
    pub titre: String,
    pub contenu: String,
    pub pourquoi: String,
    pub action: Option<ActionBot>,
}

const FORMAT_PROPOSITION: &str = "RÉPONDS UNIQUEMENT par un objet JSON, sans texte autour : \
{\"titre\": \"titre court\", \"contenu\": \"3 phrases au plus\", \"pourquoi\": \"ton raisonnement en 2-3 phrases\", \
\"action\": null ou {\"outil\": \"nom d'un de tes outils\", \"args\": {…}}}. \
Si tu n'as rien d'utile à proposer, réponds {\"titre\": \"\"}. Une seule proposition.";

/// Lit la réponse du bot (JSON, éventuellement entouré de texte). None = rien à proposer.
pub fn analyser_proposition(texte: &str) -> Option<Proposition> {
    let d = texte.find('{')?;
    let f = texte.rfind('}')?;
    if f < d {
        return None;
    }
    let v: Value = serde_json::from_str(&texte[d..=f]).ok()?;
    let chaine = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let titre = chaine("titre");
    if titre.is_empty() {
        return None;
    }
    let action = v.get("action").filter(|a| a.is_object()).and_then(|a| {
        let outil = a.get("outil").and_then(|x| x.as_str())?.trim().to_string();
        (!outil.is_empty()).then(|| ActionBot { outil, args: a.get("args").cloned().unwrap_or_else(|| json!({})) })
    });
    Some(Proposition { titre, contenu: chaine("contenu"), pourquoi: chaine("pourquoi"), action })
}

fn entree(bot: &Bot, quoi: &str, pourquoi: &str, resultat: &str, statut: StatutDecision, annulation: Option<Annulation>) -> EntreeDecision {
    EntreeDecision {
        id: nouvel_id(),
        quand_ms: maintenant_ms(),
        heure: stockage::heure()[..5].to_string(),
        bot_id: bot.id.clone(),
        bot: bot.nom.clone(),
        emoji: bot.emoji.clone(),
        quoi: quoi.to_string(),
        pourquoi: pourquoi.to_string(),
        resultat: resultat.to_string(),
        statut,
        annulation,
    }
}

/// « fichiers_ecrire {…} » : ce qu'il faut pour défaire l'action (quand c'est possible).
fn preparer_annulation(outil: &str, args: &Value, sandbox: &[String]) -> Option<Annulation> {
    let resoudre = |p: &str| -> String {
        let p = p.trim();
        if std::path::Path::new(p).is_relative() {
            if let Some(b) = sandbox.first() {
                return std::path::Path::new(b.trim()).join(p).display().to_string();
            }
        }
        p.to_string()
    };
    match outil {
        "fichiers_ecrire" => {
            let chemin = resoudre(args["chemin"].as_str()?);
            let ancien = std::fs::read_to_string(&chemin).ok();
            Some(Annulation::RestaurerFichier { chemin, ancien })
        }
        "fichiers_deplacer" => {
            let (de, vers) = (resoudre(args["source"].as_str()?), resoudre(args["destination"].as_str()?));
            (!std::path::Path::new(&vers).is_dir()).then_some(Annulation::Deplacer { de, vers })
        }
        _ => None,
    }
}

/// Exécute directement l'action d'un bot (déjà décidée ou acceptée). Renvoie le résultat et de quoi l'annuler.
pub fn executer_action(c: &Contexte, bot: &Bot, a: &ActionBot, stop: Arc<AtomicBool>) -> (Result<String, String>, Option<Annulation>) {
    if !bot.outils.iter().any(|o| *o == a.outil) {
        return (Err(format!("l'outil « {} » n'est pas autorisé pour ce bot", a.outil)), None);
    }
    let reg = registre_du_bot(c, bot, c.mode, emetteur_muet(c), stop);
    let Some(o) = reg.trouver(&a.outil) else { return (Err(format!("outil inconnu : {}", a.outil)), None) };
    let annul = preparer_annulation(&a.outil, &a.args, &c.reglages.sandbox);
    let r = o.executer(&a.args);
    let annul = if r.is_ok() { annul } else { None };
    (r, annul)
}

/// Demande l'accord de l'utilisateur (bandeau d'accord) et attend sa réponse.
fn demander_accord(c: &Contexte, outil: &str, niveau: Niveau, detail: &str, stop: &AtomicBool) -> bool {
    let (rtx, rrx) = channel();
    if c.tx.send(Evt::Accord { outil: outil.to_string(), niveau, detail: detail.to_string(), reponse: rtx }).is_err() {
        return false;
    }
    c.ctx.request_repaint();
    let attente = Instant::now();
    loop {
        match rrx.recv_timeout(Duration::from_millis(300)) {
            Ok(d) => return d != Decision::Refuser,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::Relaxed) || attente.elapsed() > Duration::from_secs(900) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

/// Un tour du flux pour un bot planifié. `consigne` : la mission écrite dans l'automatisation liée.
pub fn lancer_flux(c: Contexte, bot: Bot, consigne: String, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name(format!("flux-{}", bot.id)).spawn(move || {
        let fin = |c: &Contexte, bot: &Bot, note: &str| c.envoyer(BotEvt::Flux { bot_id: bot.id.clone(), carte: None, decision: None, fini: true, note: note.to_string() });
        // 1-2. Observer et réfléchir : le bot lit (mode Plan = lecture seule) puis formule une proposition
        let mission = format!(
            "Date du jour : {}. MISSION PLANIFIÉE : {}\nObserve la situation avec tes outils de lecture, réfléchis, puis décide s'il y a quelque chose d'utile à proposer à l'utilisateur.\n{}",
            stockage::jour_texte(),
            if consigne.trim().is_empty() { "fais ton tour de veille habituel." } else { consigne.trim() },
            FORMAT_PROPOSITION
        );
        let d = Demande { bot: bot.clone(), messages: vec![("user".into(), mission)], permission: ModePermission::Plan, refus_auto: false, extra: String::new(), sans_outils: false };
        let s = executer(&c, d, stop.clone(), &mut |_| {});
        if s.secours {
            return fin(&c, &bot, "aucun modèle n'a répondu (répondeur de secours) : rien proposé");
        }
        let Some(p) = analyser_proposition(&s.texte) else {
            return fin(&c, &bot, "le bot n'a rien à proposer pour l'instant");
        };
        // 3. Proposer : l'action et son risque
        let niveau = p.action.as_ref().and_then(|a| {
            if !bot.outils.iter().any(|o| *o == a.outil) {
                return None;
            }
            registre_du_bot(&c, &bot, c.mode, emetteur_muet(&c), stop.clone()).trouver(&a.outil).map(|o| o.niveau())
        });
        let action = if niveau.is_some() { p.action.clone() } else { None };
        let niveau_texte = niveau.map(|n| n.libelle()).unwrap_or("Lire").to_string();
        let quoi = match &action {
            Some(a) => format!("{} → {} {}", p.titre, a.outil, a.args),
            None => p.titre.clone(),
        };
        let mut carte = Carte {
            id: nouvel_id(),
            bot_id: bot.id.clone(),
            bot_nom: bot.nom.clone(),
            emoji: bot.emoji.clone(),
            couleur: bot.couleur,
            titre: p.titre.clone(),
            contenu: p.contenu.clone(),
            pourquoi: p.pourquoi.clone(),
            action: action.clone(),
            niveau: niveau_texte.clone(),
            etat: EtatCarte::Nouveau,
            cree_ms: maintenant_ms(),
            ..Default::default()
        };
        let verdict = match niveau {
            Some(n) => bots::decider(bot.autonomie, n, c.mode),
            None => Verdict::Proposer, // pas d'action : simple information
        };
        match (verdict, &action) {
            (Verdict::Proposer, _) | (_, None) => {
                let dec = entree(&bot, &quoi, &p.pourquoi, "en attente de ta réponse (carte « Pour toi »)", StatutDecision::Propose, None);
                c.envoyer(BotEvt::Flux { bot_id: bot.id.clone(), carte: Some(carte), decision: Some(dec), fini: true, note: "proposition".into() });
            }
            (v, Some(a)) => {
                // 4. Agir (autonomie) : seul, ou après l'accord du mode global
                let niv = niveau.unwrap_or(Niveau::Lire);
                if v == Verdict::AgirAvecAccord && !demander_accord(&c, &a.outil, niv, &format!("{} (bot {})", a.args, bot.nom), &stop) {
                    let dec = entree(&bot, &quoi, &p.pourquoi, "refusé au moment de l'accord", StatutDecision::Refuse, None);
                    carte.etat = EtatCarte::Refuse;
                    return c.envoyer(BotEvt::Flux { bot_id: bot.id.clone(), carte: Some(carte), decision: Some(dec), fini: true, note: "accord refusé".into() });
                }
                let (r, annul) = executer_action(&c, &bot, a, stop.clone());
                let (statut, texte) = match &r {
                    Ok(t) => (StatutDecision::Fait, t.chars().take(400).collect::<String>()),
                    Err(e) => (StatutDecision::Echec, e.clone()),
                };
                let dec = entree(&bot, &quoi, &p.pourquoi, &texte, statut, annul);
                carte.etat = EtatCarte::AgiSeul;
                carte.resultat = texte;
                c.envoyer(BotEvt::Flux { bot_id: bot.id.clone(), carte: Some(carte), decision: Some(dec), fini: true, note: "action faite".into() });
            }
        }
    });
}

/// L'utilisateur a dit « Oui, fais-le » sur une carte : le bot exécute l'action (puis « apprendre » est fait par l'application).
pub fn executer_carte(c: Contexte, bot: Bot, carte: Carte, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("carte-action".into()).spawn(move || {
        let Some(a) = carte.action.clone() else { return };
        let quoi = format!("{} → {} {}", carte.titre, a.outil, a.args);
        let niveau = bots_niveau(&c, &bot, &a, &stop);
        // « Oui » vaut accord pour Lire et Modifier ; un dangereux reste soumis au mode global (accord sauf Tout autoriser)
        if niveau == Niveau::Dangereux && c.mode != ModePermission::ToutAutoriser && !demander_accord(&c, &a.outil, niveau, &format!("{} (bot {})", a.args, bot.nom), &stop) {
            let dec = entree(&bot, &quoi, &carte.pourquoi, "accord refusé", StatutDecision::Refuse, None);
            return c.envoyer(BotEvt::ActionFaite { carte: carte.id, resultat: Err("accord refusé".into()), decision: dec });
        }
        let (r, annul) = executer_action(&c, &bot, &a, stop);
        let (statut, texte) = match &r {
            Ok(t) => (StatutDecision::Accepte, t.chars().take(400).collect::<String>()),
            Err(e) => (StatutDecision::Echec, e.clone()),
        };
        let dec = entree(&bot, &quoi, &carte.pourquoi, &texte, statut, annul);
        c.envoyer(BotEvt::ActionFaite { carte: carte.id, resultat: r, decision: dec });
    });
}

fn bots_niveau(c: &Contexte, bot: &Bot, a: &ActionBot, stop: &Arc<AtomicBool>) -> Niveau {
    registre_du_bot(c, bot, c.mode, emetteur_muet(c), stop.clone()).trouver(&a.outil).map(|o| o.niveau()).unwrap_or(Niveau::Dangereux)
}

// ---------------------------------------------------------------- conseil des bots

/// Réunit Prudent 🛡️, Créatif 🎨 et Efficace ⚡. Avec une clé API : 3 fils en parallèle ; en mode Local : un par un, avis courts.
pub fn lancer_conseil(c: Contexte, id: u64, question: String, stop: Arc<AtomicBool>) {
    let local = !c.complet();
    let un_membre = move |c: Contexte, idx: usize, question: String, stop: Arc<AtomicBool>| {
        let (nom, emoji, consigne) = bots::MEMBRES[idx];
        let bot = Bot {
            id: format!("conseil-{}", bots::identifiant(nom)),
            nom: nom.into(),
            emoji: emoji.into(),
            instructions: format!(
                "{consigne}\nTu es membre du Conseil des bots : on te soumet une décision. Donne ton avis ({}) puis ton vote. \
RÉPONDS UNIQUEMENT par {{\"avis\": \"...\", \"vote\": \"pour\" | \"contre\" | \"abstention\"}}.",
                if local { "2 phrases au maximum" } else { "3 à 5 phrases" }
            ),
            reflexion: if local { "bas".into() } else { "auto".into() },
            ..Default::default()
        };
        let d = Demande { bot, messages: vec![("user".into(), format!("Décision à examiner :\n{question}"))], permission: ModePermission::Plan, refus_auto: true, extra: String::new(), sans_outils: true };
        let s = executer(&c, d, stop, &mut |_| {});
        let (avis, vote) = if s.secours || s.texte.trim().is_empty() { ("(aucun modèle n'a répondu)".to_string(), None) } else { let (a, v) = bots::analyser_avis(&s.texte); (a, Some(v)) };
        c.envoyer(BotEvt::Conseil { id, idx, avis, vote, secours: s.secours });
    };
    if local {
        let _ = std::thread::Builder::new().name("conseil".into()).spawn(move || {
            for idx in 0..3 {
                un_membre(c.clone(), idx, question.clone(), stop.clone());
            }
        });
    } else {
        for idx in 0..3 {
            let (c, q, s) = (c.clone(), question.clone(), stop.clone());
            let f = un_membre.clone();
            let _ = std::thread::Builder::new().name(format!("conseil-{idx}")).spawn(move || f(c, idx, q, s));
        }
    }
}

// ---------------------------------------------------------------- éditeur : aperçu et génération

/// L'aperçu de l'éditeur : discuter en direct avec le bot en cours d'édition (lecture seule : mode Plan).
pub fn lancer_apercu(c: Contexte, id: u64, bot: Bot, messages: Vec<(String, String)>, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("apercu-bot".into()).spawn(move || {
        let d = Demande { bot, messages, permission: ModePermission::Plan, refus_auto: true, extra: "(Aperçu dans l'éditeur : tes outils sont en lecture seule.)".into(), sans_outils: false };
        let mut cumul = String::new();
        let s = executer(&c, d, stop, &mut |p| {
            if let Progres::Texte(t) = p {
                cumul.push_str(&t);
                c.envoyer(BotEvt::Apercu { id, texte: cumul.clone(), fin: false, secours: false });
            }
        });
        c.envoyer(BotEvt::Apercu { id, texte: s.texte, fin: true, secours: s.secours });
    });
}

/// Onglet « Créer » : le modèle remplit la configuration d'après la description en langage naturel.
pub fn lancer_generation(c: Contexte, id: u64, description: String, outils: Vec<(String, String, Niveau)>) {
    let _ = std::thread::Builder::new().name("generer-bot".into()).spawn(move || {
        let liste: String = outils.iter().map(|(n, d, niv)| format!("- {n} ({}) : {d}\n", niv.libelle())).collect();
        let bot = Bot {
            id: "architecte".into(),
            nom: "Architecte".into(),
            emoji: "🛠️".into(),
            instructions: format!(
                "Tu conçois des bots pour Jarvis Studio. À partir de la description de l'utilisateur, produis UNIQUEMENT un objet JSON (sans texte autour) avec les clés : \
\"nom\" (court), \"emoji\" (un seul), \"description\" (une phrase), \"instructions\" (le prompt système du bot, en français, 5 à 10 lignes, à la 2e personne), \
\"outils\" (sous-ensemble STRICT de la liste ci-dessous, seulement le nécessaire), \"autonomie\" (\"propose seulement\", \"petites choses\" ou \"tout\" ; par défaut \"propose seulement\"), \
\"reflexion\" (\"auto\", \"bas\", \"moyen\" ou \"haut\"), \"amorces\" (4 phrases de départ), \"couleur\" (\"#rrggbb\").\nOutils disponibles :\n{liste}"
            ),
            ..Default::default()
        };
        let noms: Vec<String> = outils.iter().map(|o| o.0.clone()).collect();
        let d = Demande { bot, messages: vec![("user".into(), description)], permission: ModePermission::Plan, refus_auto: true, extra: String::new(), sans_outils: true };
        let s = executer(&c, d, Arc::new(AtomicBool::new(false)), &mut |_| {});
        let resultat = if s.secours || s.texte.trim().is_empty() { Err("aucun modèle n'a répondu".to_string()) } else { Bot::depuis_reponse_modele(&s.texte, &noms) };
        c.envoyer(BotEvt::Generation { id, resultat });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autorisations::ModePermission as Mode;
    use crate::bots::Autonomie;
    use std::io::{Read, Write};
    use std::sync::mpsc::Receiver;

    /// Faux serveur compatible OpenAI (comme LM Studio) : GET /models, puis une réponse de la file par POST /chat/completions.
    /// Renvoie (adresse /v1, corps des requêtes reçues, arrêt).
    fn faux_lm(reponses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        let corps: Arc<Mutex<Vec<String>>> = Default::default();
        let arret = Arc::new(AtomicBool::new(false));
        let (c2, a2) = (corps.clone(), arret.clone());
        let file = Arc::new(Mutex::new(std::collections::VecDeque::from(reponses)));
        std::thread::spawn(move || {
            while !a2.load(Ordering::Relaxed) {
                let Ok((mut s, _)) = l.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                let mut tampon = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let Ok(n) = s.read(&mut buf) else { break };
                    if n == 0 {
                        break;
                    }
                    tampon.extend_from_slice(&buf[..n]);
                    let txt = String::from_utf8_lossy(&tampon).to_string();
                    if let Some(p) = txt.find("\r\n\r\n") {
                        let long = txt.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0);
                        if tampon.len() >= p + 4 + long {
                            break;
                        }
                    }
                }
                let txt = String::from_utf8_lossy(&tampon).to_string();
                if txt.starts_with("GET") {
                    let j = "{\"data\":[{\"id\":\"faux-modele-chat\"}]}";
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{j}", j.len());
                } else {
                    c2.lock().unwrap().push(txt.clone());
                    let r = file.lock().unwrap().pop_front().unwrap_or_else(|| "(plus de réponse prévue)".into());
                    let sse = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices": [{"delta": {"content": r}}]}));
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse}");
                }
            }
        });
        (url, corps, arret)
    }

    fn contexte_test(url: &str, sandbox: &str, mode: Mode) -> (Contexte, Receiver<Evt>) {
        let mut r = Reglages::default();
        r.urls.insert("lmstudio".into(), url.to_string());
        r.provenance = "local".into();
        r.sandbox = vec![sandbox.to_string()];
        let (tx, rx) = channel();
        let pont = Pont::demarrer(|| {});
        (Contexte { reglages: r, coffre: Coffre::default(), pont, tx, ctx: eframe::egui::Context::default(), mode }, rx)
    }

    fn dossier_test(nom: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("studio-test-{nom}-{}", nouvel_id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn attendre_flux(rx: &Receiver<Evt>, accord: Decision) -> (Option<Carte>, Option<EntreeDecision>, String) {
        loop {
            match rx.recv_timeout(Duration::from_secs(60)).expect("le flux n'a rien renvoyé") {
                Evt::Accord { reponse, .. } => {
                    let _ = reponse.send(accord);
                }
                Evt::Bot(BotEvt::Flux { carte, decision, fini: true, note, .. }) => return (carte, decision, note),
                _ => {}
            }
        }
    }

    #[test]
    fn bot_complet_avec_faux_serveur_local() {
        // Le bot « Fichiers » lit un fichier avec son outil, puis répond : instructions, outils filtrés et boucle d'agent testés.
        let d = dossier_test("bot");
        std::fs::write(d.join("a.txt"), "bonjour le monde").unwrap();
        let appel = format!("[[outil:fichiers_lire {}]]", json!({"chemin": d.join("a.txt").display().to_string()}));
        let (url, corps, arret) = faux_lm(vec![appel, "Le fichier contient : bonjour le monde.".into()]);
        let (c, _rx) = contexte_test(&url, &d.display().to_string(), Mode::Demander);
        let mut bot = bots::bots_fournis().remove(1);
        bot.outils = vec!["fichiers_lire".into()];
        bot.instructions = "INSTRUCTION-SPECIALE-DU-BOT".into();
        let d_ = Demande { bot, messages: vec![("user".into(), "Lis a.txt".into())], permission: Mode::Demander, refus_auto: true, extra: String::new(), sans_outils: false };
        let mut activites = Vec::new();
        let s = executer(&c, d_, Arc::new(AtomicBool::new(false)), &mut |p| {
            if let Progres::Activite(a) = p {
                activites.push(a);
            }
        });
        arret.store(true, Ordering::Relaxed);
        assert!(!s.secours, "le faux serveur doit répondre : {}", s.texte);
        assert!(s.texte.contains("bonjour le monde"), "réponse : {}", s.texte);
        assert!(activites.iter().any(|a| a.contains("fichiers_lire")), "activités : {activites:?}");
        let premier = corps.lock().unwrap()[0].clone();
        assert!(premier.contains("INSTRUCTION-SPECIALE-DU-BOT"), "les instructions du bot sont dans le prompt système");
        assert!(premier.contains("fichiers_lire") && !premier.contains("fichiers_supprimer") && !premier.contains("powershell"), "seuls les outils du bot sont proposés");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn proposition(outil: &str, args: Value) -> String {
        json!({"titre": "Noter la veille", "contenu": "Je note le résumé.", "pourquoi": "Parce que.", "action": {"outil": outil, "args": args}}).to_string()
    }

    fn flux_pour(autonomie: bots::Autonomie, mode: Mode, outil: &str, args: Value, outils: &[&str]) -> (Option<Carte>, Option<EntreeDecision>, String) {
        flux_pour_accord(autonomie, mode, outil, args, outils, Decision::UneFois)
    }

    fn flux_pour_accord(autonomie: bots::Autonomie, mode: Mode, outil: &str, args: Value, outils: &[&str], accord: Decision) -> (Option<Carte>, Option<EntreeDecision>, String) {
        let d = dossier_test("flux");
        std::fs::write(d.join("note.txt"), "ancien").unwrap();
        let args = json!(args.to_string().replace("DOSSIER", &d.display().to_string().replace('\\', "\\\\")));
        let args: Value = serde_json::from_str(args.as_str().unwrap()).unwrap();
        let (url, _corps, arret) = faux_lm(vec![proposition(outil, args)]);
        let (c, rx) = contexte_test(&url, &d.display().to_string(), mode);
        let mut bot = bots::bots_fournis().remove(1);
        bot.id = format!("test-flux-{}", nouvel_id());
        bot.autonomie = autonomie;
        bot.outils = outils.iter().map(|s| s.to_string()).collect();
        lancer_flux(c, bot, "veille".into(), Arc::new(AtomicBool::new(false)));
        let r = attendre_flux(&rx, accord);
        arret.store(true, Ordering::Relaxed);
        let contenu = std::fs::read_to_string(d.join("note.txt")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&d);
        // on renvoie aussi le contenu final du fichier dans la note, pour vérifier si le bot a agi
        (r.0, r.1, format!("{}|{}", r.2, contenu))
    }

    #[test]
    fn flux_propose_seulement_ne_fait_que_proposer() {
        let (carte, dec, note) = flux_pour(Autonomie::Propose, Mode::ToutAutoriser, "fichiers_ecrire", json!({"chemin": "DOSSIER\\note.txt", "contenu": "NEUF"}), &["fichiers_ecrire", "fichiers_lire"]);
        let c = carte.expect("une carte");
        assert_eq!(c.etat, EtatCarte::Nouveau);
        assert_eq!(c.niveau, "Modifier");
        assert_eq!(dec.unwrap().statut, StatutDecision::Propose);
        assert!(note.ends_with("|ancien"), "le fichier ne doit pas avoir changé : {note}");
    }

    #[test]
    fn flux_petites_choses_agit_seul_pour_modifier_et_annulable() {
        let (carte, dec, note) = flux_pour(Autonomie::Petites, Mode::Demander, "fichiers_ecrire", json!({"chemin": "DOSSIER\\note.txt", "contenu": "NEUF"}), &["fichiers_ecrire", "fichiers_lire"]);
        let c = carte.expect("une carte");
        assert_eq!(c.etat, EtatCarte::AgiSeul, "{note}");
        assert!(note.ends_with("|NEUF"), "le bot a écrit seul : {note}");
        let e = dec.unwrap();
        assert_eq!(e.statut, StatutDecision::Fait);
        assert!(matches!(e.annulation, Some(Annulation::RestaurerFichier { ancien: Some(ref a), .. }) if a == "ancien"), "↩ annuler possible");
    }

    #[test]
    fn flux_petites_choses_propose_le_dangereux() {
        let (carte, dec, note) = flux_pour(Autonomie::Petites, Mode::ToutAutoriser, "fichiers_supprimer", json!({"chemin": "DOSSIER\\note.txt"}), &["fichiers_supprimer", "fichiers_lire"]);
        let c = carte.expect("une carte");
        assert_eq!(c.etat, EtatCarte::Nouveau);
        assert_eq!(c.niveau, "Dangereux");
        assert_eq!(dec.unwrap().statut, StatutDecision::Propose);
        assert!(note.ends_with("|ancien"), "rien supprimé : {note}");
    }

    #[test]
    fn flux_decide_de_tout_en_tout_autoriser_sans_demande() {
        let (carte, _dec, note) = flux_pour(Autonomie::Tout, Mode::ToutAutoriser, "fichiers_ecrire", json!({"chemin": "DOSSIER\\note.txt", "contenu": "NEUF"}), &["fichiers_ecrire"]);
        assert_eq!(carte.unwrap().etat, EtatCarte::AgiSeul);
        assert!(note.ends_with("|NEUF"), "{note}");
    }

    #[test]
    fn flux_decide_de_tout_en_mode_demander_passe_par_l_accord() {
        let args = json!({"chemin": "DOSSIER\\note.txt", "contenu": "NEUF"});
        let (carte, _d, note) = flux_pour_accord(Autonomie::Tout, Mode::Demander, "fichiers_ecrire", args.clone(), &["fichiers_ecrire"], Decision::UneFois);
        assert_eq!(carte.unwrap().etat, EtatCarte::AgiSeul);
        assert!(note.ends_with("|NEUF"), "accord donné : le bot agit : {note}");
        let (carte, dec, note) = flux_pour_accord(Autonomie::Tout, Mode::Demander, "fichiers_ecrire", args, &["fichiers_ecrire"], Decision::Refuser);
        assert_eq!(carte.unwrap().etat, EtatCarte::Refuse);
        assert_eq!(dec.unwrap().statut, StatutDecision::Refuse);
        assert!(note.ends_with("|ancien"), "accord refusé : rien n'est écrit : {note}");
    }

    #[test]
    fn flux_ignore_un_outil_hors_de_la_liste_du_bot() {
        // le bot n'a pas powershell : l'action est écartée, il ne reste qu'une carte d'information
        let (carte, _dec, _note) = flux_pour(Autonomie::Tout, Mode::ToutAutoriser, "powershell", json!({"commande": "echo x"}), &["fichiers_lire"]);
        let c = carte.unwrap();
        assert!(c.action.is_none());
        assert_eq!(c.etat, EtatCarte::Nouveau);
    }

    #[test]
    fn proposition_depuis_json() {
        let t = "Voici :\n{\"titre\":\"Ranger\",\"contenu\":\"c\",\"pourquoi\":\"p\",\"action\":{\"outil\":\"fichiers_deplacer\",\"args\":{\"source\":\"a\",\"destination\":\"b\"}}}";
        let p = analyser_proposition(t).unwrap();
        assert_eq!(p.titre, "Ranger");
        assert_eq!(p.action.as_ref().unwrap().outil, "fichiers_deplacer");
        assert!(analyser_proposition("{\"titre\":\"\"}").is_none());
        assert!(analyser_proposition("rien").is_none());
        let sans = analyser_proposition("{\"titre\":\"Info\",\"action\":null}").unwrap();
        assert!(sans.action.is_none());
    }

    #[test]
    fn annulation_preparee_pour_ecrire_et_deplacer() {
        let d = std::env::temp_dir().join(format!("studio-test-prep-{}", maintenant_ms()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "avant").unwrap();
        let sb = vec![d.display().to_string()];
        let a = preparer_annulation("fichiers_ecrire", &json!({"chemin": "a.txt", "contenu": "x"}), &sb).unwrap();
        assert!(matches!(a, Annulation::RestaurerFichier { ancien: Some(ref t), .. } if t == "avant"));
        let n = preparer_annulation("fichiers_ecrire", &json!({"chemin": "neuf.txt", "contenu": "x"}), &sb).unwrap();
        assert!(matches!(n, Annulation::RestaurerFichier { ancien: None, .. }));
        assert!(preparer_annulation("fichiers_supprimer", &json!({"chemin": "a.txt"}), &sb).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
