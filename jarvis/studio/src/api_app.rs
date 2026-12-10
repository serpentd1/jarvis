//! Le pont entre le serveur « API Studio » (fils réseau) et l'application (fil d'interface).
//!
//! Le serveur envoie des commandes par un canal ; l'appli les traite au début de chaque image et lance la MÊME boucle
//! d'agent que le chat (`App::demarrer` : mode Agent, outils, routeur, mode d'autorisation, journal d'activité), dans la
//! conversation « Île ». Les réponses repartent par un canal à usage unique.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::activite::EvenementActivite;
use crate::api_studio::{Agent, Etape, ReponseAgent};
use crate::app::{App, Vue, abreger};
use crate::autorisations::Decision;
use crate::stockage::Conversation;

/// Sans réponse au bout de ce délai, un accord demandé par l'île est refusé.
const DELAI_ACCORD: Duration = Duration::from_secs(120);
/// Attente maximale d'une réponse de l'appli (garde-fou : le serveur ne doit jamais attendre sans fin).
const DELAI_REPONSE: Duration = Duration::from_secs(900);
const TITRE_ILE: &str = "Île";
const CONSIGNE_ILE: &str = "# Consigne : réponse vocale (Île de Jarvis)\nTa réponse sera DITE À VOIX HAUTE. Réponds en 1 à 3 phrases courtes, en français simple, sans markdown, sans liste, sans titre, sans code ni lien. Dis ce que tu as fait ou la réponse, rien d'autre.";

pub enum Cmd {
    Agent { texte: String, source: String, rep: Sender<ReponseAgent> },
    Accord { id: String, oui: bool, rep: Sender<ReponseAgent> },
    Arreter,
}

/// Côté serveur : implémente `Agent` en parlant à l'appli par un canal.
pub struct PontApp {
    tx: Mutex<Sender<Cmd>>,
    occupe: Arc<AtomicBool>,
    reveil: Arc<Mutex<Option<egui::Context>>>,
}

/// Vrai si la fenêtre était réduite et que l'API l'a restaurée (sans lui donner le focus) : on la réduit de nouveau à la fin.
static RESTAUREE: AtomicBool = AtomicBool::new(false);

/// Une fenêtre réduite ne dessine plus d'images : l'agent n'avancerait pas. On la restaure donc, sans prendre le focus.
fn restaurer_si_reduite() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_SHOWNOACTIVATE, ShowWindow};
    unsafe extern "system" fn rappel(h: HWND, _: LPARAM) -> i32 {
        // SAFETY : appel Win32 simple sur un handle fourni par EnumWindows.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == std::process::id() && IsWindowVisible(h) != 0 && IsIconic(h) != 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
                RESTAUREE.store(true, Ordering::SeqCst);
            }
        }
        1
    }
    // SAFETY : le rappel ne touche à aucun état partagé hors d'un atomique.
    unsafe {
        EnumWindows(Some(rappel), 0);
    }
}

impl PontApp {
    /// Renvoie le pont (pour le serveur), le récepteur de commandes et le drapeau « occupé » (pour l'appli).
    pub fn creer(reveil: Arc<Mutex<Option<egui::Context>>>) -> (Arc<PontApp>, Receiver<Cmd>, Arc<AtomicBool>) {
        let (tx, rx) = channel();
        let occupe = Arc::new(AtomicBool::new(false));
        (Arc::new(PontApp { tx: Mutex::new(tx), occupe: occupe.clone(), reveil }), rx, occupe)
    }

    fn envoyer(&self, c: Cmd) -> bool {
        if matches!(c, Cmd::Agent { .. } | Cmd::Accord { .. }) {
            restaurer_si_reduite();
        }
        let ok = self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(c).is_ok();
        if let Some(ctx) = self.reveil.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            ctx.request_repaint();
        }
        ok
    }

    fn attendre(rx: Receiver<ReponseAgent>) -> ReponseAgent {
        match rx.recv_timeout(DELAI_REPONSE) {
            Ok(r) => r,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => ReponseAgent::Erreur("L'agent met trop de temps à répondre.".into()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => ReponseAgent::Erreur("Studio s'est arrêté avant la fin de la tâche.".into()),
        }
    }
}

impl Agent for PontApp {
    fn agent(&self, texte: &str, source: &str) -> ReponseAgent {
        if self.occupe.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return ReponseAgent::Occupe;
        }
        let (rep, rx) = channel();
        if !self.envoyer(Cmd::Agent { texte: texte.to_string(), source: source.to_string(), rep }) {
            self.occupe.store(false, Ordering::SeqCst);
            return ReponseAgent::Erreur("Studio n'est pas prêt.".into());
        }
        let r = Self::attendre(rx);
        if matches!(r, ReponseAgent::Erreur(_)) {
            self.occupe.store(false, Ordering::SeqCst);
        }
        r
    }

    fn accord(&self, id: &str, oui: bool) -> ReponseAgent {
        let (rep, rx) = channel();
        if !self.envoyer(Cmd::Accord { id: id.to_string(), oui, rep }) {
            return ReponseAgent::Erreur("Studio n'est pas prêt.".into());
        }
        Self::attendre(rx)
    }

    fn arreter(&self) {
        let _ = self.envoyer(Cmd::Arreter);
    }

    fn occupe(&self) -> bool {
        self.occupe.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------------------------------- côté appli

struct AccordApi {
    id: String,
    /// Identifiant de la demande dans `Gestion::en_attente`.
    uid: u64,
    depuis: Instant,
}

struct ApiRun {
    conv: u64,
    msg: u64,
    debut: Instant,
    /// La requête HTTP qui attend la prochaine réponse.
    waiter: Option<Sender<ReponseAgent>>,
    accord: Option<AccordApi>,
    /// Une réponse prête mais que personne n'attend encore (livrée au prochain /accord).
    pret: Option<ReponseAgent>,
}

#[derive(Default)]
pub struct EtatApi {
    rx: Option<Receiver<Cmd>>,
    occupe: Arc<AtomicBool>,
    run: Option<ApiRun>,
    /// Consigne ajoutée au prompt système du prochain démarrage (réponse vocale).
    pub consigne: Option<String>,
    compteur: u32,
}

/// Texte de la réponse, nettoyé pour être dit à voix haute (sans symboles markdown).
pub fn pour_oral(contenu: &str, interrompu: bool) -> String {
    let brut = contenu.trim();
    if brut.is_empty() || brut.starts_with("*(pas de réponse)*") {
        return if interrompu { "J'ai arrêté.".into() } else { "Je n'ai pas de réponse.".into() };
    }
    let propre: String = brut
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '>', '-', '•']).trim())
        .filter(|l| !l.is_empty() && !l.starts_with("```"))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !matches!(c, '*' | '`' | '#' | '|'))
        .collect();
    let propre = propre.replace("(arrêté)", "").trim().to_string();
    if propre.is_empty() { if interrompu { "J'ai arrêté.".into() } else { "Je n'ai pas de réponse.".into() } } else { propre }
}

fn etape_de(e: &EvenementActivite) -> Option<Etape> {
    match e {
        EvenementActivite::OutilAppele { nom, args, resultat, .. } => Some(Etape { outil: nom.clone(), resume: abreger(if resultat.trim().is_empty() { args } else { resultat }, 120) }),
        EvenementActivite::RechercheWeb { requete, .. } => Some(Etape { outil: "recherche_web".into(), resume: abreger(requete, 120) }),
        EvenementActivite::PageOuverte { url, titre } => Some(Etape { outil: "page_web".into(), resume: abreger(if titre.is_empty() { url } else { titre }, 120) }),
        EvenementActivite::SousAgent { nom, tache } => Some(Etape { outil: "sous_agent".into(), resume: abreger(&format!("{nom} : {tache}"), 120) }),
        EvenementActivite::PageLue { .. } => None,
    }
}

impl App {
    /// Branche le canal de commandes du serveur (appelé une fois, au démarrage).
    pub fn api_brancher(&mut self, rx: Receiver<Cmd>, occupe: Arc<AtomicBool>) {
        self.api.rx = Some(rx);
        self.api.occupe = occupe;
    }

    fn etapes_depuis(&self, debut: Instant) -> Vec<Etape> {
        self.activite.iter().filter(|l| l.debut >= debut).filter_map(|l| etape_de(&l.evt)).take(12).collect()
    }

    fn conv_ile(&mut self) -> u64 {
        if let Some(c) = self.convs.iter().find(|c| c.titre == TITRE_ILE) {
            return c.id;
        }
        let mut c = Conversation::nouvelle();
        c.id = self.id_unique();
        c.titre = TITRE_ILE.into();
        let id = c.id;
        self.convs.insert(0, c);
        id
    }

    /// À appeler au début de chaque image : traite les commandes du serveur et surveille les accords.
    pub(crate) fn api_traiter(&mut self, ctx: &egui::Context) {
        let cmds: Vec<Cmd> = self.api.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for c in cmds {
            match c {
                Cmd::Agent { texte, source, rep } => self.api_lancer(ctx, texte, source, rep),
                Cmd::Accord { id, oui, rep } => self.api_accorder(&id, oui, rep),
                Cmd::Arreter => {
                    if self.generation.is_some() {
                        self.arreter();
                    }
                }
            }
        }
        self.api_surveiller();
    }

    fn api_lancer(&mut self, ctx: &egui::Context, texte: String, source: String, rep: Sender<ReponseAgent>) {
        if self.generation.is_some() || self.compactage {
            self.api.occupe.store(false, Ordering::SeqCst);
            let _ = rep.send(ReponseAgent::Occupe);
            return;
        }
        let conv = self.conv_ile();
        self.actuelle = conv;
        self.vue = Vue::Chat;
        if source == "ile" {
            self.api.consigne = Some(CONSIGNE_ILE.to_string());
        }
        let debut = Instant::now();
        let auto = (self.reglages.mode.clone(), "agent".to_string(), self.reflexion_choisie());
        self.demarrer(ctx, Some(texte), Some(auto));
        self.api.consigne = None;
        if let Some(i) = self.index_conv(conv) {
            self.convs[i].titre = TITRE_ILE.into(); // `demarrer` titre une conversation vide d'après le premier message
        }
        match self.generation.as_ref().map(|g| (g.conv, g.msg)) {
            Some((c, m)) => self.api.run = Some(ApiRun { conv: c, msg: m, debut, waiter: Some(rep), accord: None, pret: None }),
            None => {
                self.api.occupe.store(false, Ordering::SeqCst);
                let _ = rep.send(ReponseAgent::Erreur("L'agent n'a pas pu démarrer.".into()));
            }
        }
    }

    fn api_accorder(&mut self, id: &str, oui: bool, rep: Sender<ReponseAgent>) {
        let Some(run) = self.api.run.as_mut() else {
            let _ = rep.send(ReponseAgent::Erreur("Aucune tâche en cours.".into()));
            return;
        };
        if run.accord.as_ref().is_some_and(|a| a.id == id) {
            let a = run.accord.take();
            run.pret = None;
            if let Some(a) = a {
                self.decider(a.uid, if oui { Decision::UneFois } else { Decision::Refuser });
            }
        }
        // cette requête attend maintenant la suite (ou la reçoit tout de suite si elle est déjà prête)
        let Some(run) = self.api.run.as_mut() else { return };
        match run.pret.take() {
            Some(p) => {
                let fini = matches!(p, ReponseAgent::Fini { .. });
                let _ = rep.send(p);
                if fini {
                    self.api.run = None;
                }
            }
            None => run.waiter = Some(rep),
        }
    }

    /// Applique une décision à la demande `uid` (si elle est toujours en attente : le premier qui répond gagne).
    fn decider(&mut self, uid: u64, dec: Decision) -> bool {
        let Some(p) = self.autor.en_attente.iter().position(|d| d.id == uid) else { return false };
        if let Some(d) = self.autor.en_attente.remove(p) {
            if let Some(r) = d.reponse {
                let _ = r.send(dec);
            }
        }
        true
    }

    /// Une demande d'accord vient d'arriver pendant une tâche de l'île : on la transmet à l'appelant.
    pub(crate) fn api_accord_demande(&mut self, uid: u64, outil: &str, detail: &str) {
        if !self.autor.en_attente.iter().any(|d| d.id == uid) {
            return; // accordé tout de suite par le mode d'autorisation
        }
        let (gen_conv, gen_msg) = match &self.generation {
            Some(g) => (g.conv, g.msg),
            None => return,
        };
        self.api.compteur += 1;
        let id = format!("a{}", self.api.compteur);
        let etapes = match self.api.run.as_ref() {
            Some(r) if r.conv == gen_conv && r.msg == gen_msg => self.etapes_depuis(r.debut),
            _ => return,
        };
        let question = format!("Je dois utiliser {outil} : {}. Tu es d'accord ?", abreger(detail, 140));
        let Some(run) = self.api.run.as_mut() else { return };
        run.accord = Some(AccordApi { id: id.clone(), uid, depuis: Instant::now() });
        let r = ReponseAgent::Accord { id, question, etapes };
        match run.waiter.take() {
            Some(w) => {
                let _ = w.send(r);
            }
            None => run.pret = Some(r),
        }
    }

    /// Accords expirés (120 s : refus) ou déjà tranchés dans la fenêtre de Studio.
    fn api_surveiller(&mut self) {
        let Some(run) = self.api.run.as_ref() else { return };
        let Some(a) = run.accord.as_ref() else { return };
        let (uid, id, expire) = (a.uid, a.id.clone(), a.depuis.elapsed() > DELAI_ACCORD);
        let encore = self.autor.en_attente.iter().any(|d| d.id == uid);
        if encore && !expire {
            return;
        }
        if encore {
            self.decider(uid, Decision::Refuser);
        }
        if let Some(run) = self.api.run.as_mut() {
            run.accord = None;
            if matches!(&run.pret, Some(ReponseAgent::Accord { id: i, .. }) if *i == id) {
                run.pret = None;
            }
        }
    }

    /// Fin d'une génération (appelé au début de `App::fin`) : si c'était la tâche de l'île, on répond à l'appelant.
    pub(crate) fn api_fin(&mut self, ctx: &egui::Context, conv: u64, msg: u64, interrompu: bool) {
        let Some(run) = self.api.run.as_ref() else { return };
        if run.conv != conv || run.msg != msg {
            return;
        }
        if RESTAUREE.swap(false, Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)); // la fenêtre était réduite avant : on la remet
        }
        let contenu = self.convs.iter().find(|c| c.id == conv).and_then(|c| c.messages.iter().find(|m| m.id == msg)).map(|m| m.contenu.clone()).unwrap_or_default();
        let r = ReponseAgent::Fini { texte: pour_oral(&contenu, interrompu), etapes: self.etapes_depuis(run.debut) };
        self.api.occupe.store(false, Ordering::SeqCst);
        if let Some(run) = self.api.run.as_mut() {
            run.accord = None;
            match run.waiter.take() {
                Some(w) => {
                    let _ = w.send(r);
                    self.api.run = None;
                }
                None => run.pret = Some(r),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texte_nettoye_pour_l_oral() {
        assert_eq!(pour_oral("**Il est 14 h 32.**\n\n- bien sûr", false), "Il est 14 h 32. bien sûr");
        assert_eq!(pour_oral("", false), "Je n'ai pas de réponse.");
        assert_eq!(pour_oral("*(arrêté)*", true), "J'ai arrêté.");
    }

    #[test]
    fn pont_occupe_et_canal_ferme() {
        let (pont, rx, occupe) = PontApp::creer(Default::default());
        drop(rx); // l'appli a disparu : une erreur, pas une attente sans fin
        assert!(matches!(pont.agent("x", "ile"), ReponseAgent::Erreur(_)));
        assert!(!occupe.load(Ordering::SeqCst));
        occupe.store(true, Ordering::SeqCst);
        assert_eq!(pont.agent("x", "ile"), ReponseAgent::Occupe);
    }

    #[test]
    fn appli_qui_lache_la_reponse_donne_une_erreur() {
        let (pont, rx, _occupe) = PontApp::creer(Default::default());
        let p2 = pont.clone();
        let fil = std::thread::spawn(move || p2.agent("x", "ile"));
        let Cmd::Agent { rep, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!() };
        drop(rep);
        assert!(matches!(fil.join().unwrap(), ReponseAgent::Erreur(_)));
    }
}
