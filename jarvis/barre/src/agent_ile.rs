//! Agent IA de Studio dans la petite île : le bouton « Agent » écoute (via Studio), envoie la phrase à l'agent,
//! affiche la réponse dans l'île et la fait dire par la voix de Jarvis si elle est là.
//! L'état est global (un seul agent à la fois) ; les appels à Studio se font dans des fils à part
//! (voir studio_api), qui réveillent la fenêtre par Msg::AgentMaj.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::data::{Msg, Out};
use crate::studio_api::{Client, Reponse};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Repos,
    Ecoute,
    Reflechit,
    Reponse,
    Accord,
    Erreur,
}

#[derive(Clone, Debug)]
pub struct Etat {
    pub phase: Phase,
    /// Ce que l'utilisateur a dit (transcrit par Studio).
    pub toi: String,
    /// La réponse (ou le message d'erreur).
    pub texte: String,
    pub accord_id: String,
    pub depuis: Instant,
    /// Numéro de la session : une réponse tardive d'une session abandonnée est ignorée.
    session: u64,
}

static ETAT: Mutex<Option<Etat>> = Mutex::new(None);

/// Combien de temps la réponse reste affichée.
const AFFICHAGE: Duration = Duration::from_secs(15);

fn verrou<T>(f: impl FnOnce(&mut Etat) -> T) -> T {
    let mut g = ETAT.lock().unwrap_or_else(|e| e.into_inner());
    let e = g.get_or_insert_with(|| Etat { phase: Phase::Repos, toi: String::new(), texte: String::new(), accord_id: String::new(), depuis: Instant::now(), session: 0 });
    f(e)
}

pub fn etat() -> Etat {
    verrou(|e| e.clone())
}

/// L'agent occupe l'île (écoute, travail, réponse affichée, accord, erreur).
pub fn actif() -> bool {
    verrou(|e| e.phase != Phase::Repos)
}

/// Change l'état si la session `session` est toujours la bonne ; renvoie `false` sinon (session abandonnée).
fn mettre(out: &Out, session: u64, f: impl FnOnce(&mut Etat)) -> bool {
    let ok = verrou(|e| {
        if e.session != session {
            return false;
        }
        f(e);
        e.depuis = Instant::now();
        true
    });
    if ok {
        out.send(Msg::AgentMaj);
    }
    ok
}

/// Clic sur le bouton « Agent » (ou sur la bande de l'île pendant que l'agent travaille).
pub fn cliquer(out: &Out) {
    let e = etat();
    match e.phase {
        Phase::Repos => demarrer(out),
        Phase::Ecoute => {
            // Studio rend alors à /ecouter ce qui a été entendu
            std::thread::spawn(|| {
                let _ = Client::defaut().arreter_ecoute();
            });
        }
        Phase::Reflechit => {
            abandonner(out);
            std::thread::spawn(|| {
                let _ = Client::defaut().arreter();
            });
        }
        Phase::Accord => {}
        Phase::Reponse | Phase::Erreur => abandonner(out),
    }
}

/// Retour au repos tout de suite (la session en cours est abandonnée).
pub fn abandonner(out: &Out) {
    verrou(|e| {
        e.session += 1;
        e.phase = Phase::Repos;
    });
    out.send(Msg::AgentMaj);
}

fn demarrer(out: &Out) {
    let session = verrou(|e| {
        e.session += 1;
        e.phase = Phase::Ecoute;
        e.toi.clear();
        e.texte.clear();
        e.depuis = Instant::now();
        e.session
    });
    out.send(Msg::AgentMaj);
    let out = out.clone();
    std::thread::spawn(move || {
        let c = Client::defaut();
        match c.ecouter(30) {
            Ok(t) if t.is_empty() => finir_erreur(&out, session, "Je n'ai rien entendu."),
            Ok(t) => travailler(&out, session, &c, t, None),
            Err(e) => finir_erreur(&out, session, &e.to_string()),
        }
    });
}

/// Réponse à la question d'accord (boutons Oui / Non de l'île).
pub fn repondre_accord(out: &Out, oui: bool) {
    let (session, id, toi) = verrou(|e| (e.session, e.accord_id.clone(), e.toi.clone()));
    if etat().phase != Phase::Accord {
        return;
    }
    let out = out.clone();
    std::thread::spawn(move || {
        let c = Client::defaut();
        travailler(&out, session, &c, toi, Some((id, oui)));
    });
}

/// Envoie la phrase à l'agent (ou la réponse d'accord) et traite ce qui revient.
fn travailler(out: &Out, session: u64, c: &Client, toi: String, accord: Option<(String, bool)>) {
    if !mettre(out, session, |e| {
        e.phase = Phase::Reflechit;
        e.toi = toi.clone();
    }) {
        return;
    }
    let rep = match &accord {
        None => c.agent(&toi),
        Some((id, oui)) => c.accord(id, *oui),
    };
    match rep {
        Ok(r) => traiter(out, session, r),
        Err(e) => finir_erreur(out, session, &e.to_string()),
    }
}

fn traiter(out: &Out, session: u64, r: Reponse) {
    if let Some(a) = r.accord {
        mettre(out, session, |e| {
            e.phase = Phase::Accord;
            e.texte = a.question.clone();
            e.accord_id = a.id.clone();
        });
        return;
    }
    let texte = r.texte.unwrap_or_else(|| "C'est fait.".to_string());
    if mettre(out, session, |e| {
        e.phase = Phase::Reponse;
        e.texte = texte.clone();
    }) {
        crate::jarvis_link::dire(texte);
        retour_au_repos(out, session, AFFICHAGE);
    }
}

fn finir_erreur(out: &Out, session: u64, msg: &str) {
    if mettre(out, session, |e| {
        e.phase = Phase::Erreur;
        e.texte = msg.to_string();
    }) {
        crate::sys::log(&format!("Agent : {msg}"));
        retour_au_repos(out, session, Duration::from_secs(8));
    }
}

fn retour_au_repos(out: &Out, session: u64, delai: Duration) {
    let out = out.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delai);
        let fini = verrou(|e| {
            let a_cacher = e.session == session && matches!(e.phase, Phase::Reponse | Phase::Erreur);
            if a_cacher {
                e.phase = Phase::Repos;
            }
            a_cacher
        });
        if fini {
            out.send(Msg::AgentMaj);
        }
    });
}

/// Hauteur de la bande de l'île selon l'état (logique) : 64 pour écouter / réfléchir, plus pour une réponse ou une question.
pub fn hauteur(lignes: usize, boutons: bool) -> f32 {
    let n = lignes.clamp(1, MAX_LIGNES) as f32;
    44.0 + n * 17.0 + if boutons { 34.0 } else { 0.0 }
}

pub const MAX_LIGNES: usize = 6;
pub const LARGEUR: f32 = 470.0;
