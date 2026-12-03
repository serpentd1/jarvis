//! L'orchestration de la conversation (portee de la classe Jarvis de main.py) : etats, mode d'ecoute, suite de la
//! conversation, coupure de la parole (barge-in), lecture phrase par phrase pendant le flux de la barre.
//!
//! Un seul fil (« worker ») recoit tous les evenements (ecoute, bouche, HTTP, cerveau) et fait avancer la machine.

use crate::barre::Barre;
use crate::cerveau::{Annulable, Cerveau, Reponse};
use crate::config::Config;
use crate::moteurs::{Bouche, Evt, EvtParole, Oreilles};
use crate::texte::{commande_autour_du_mot, decouper_phrases, enlever_mot_activation, est_stop, normaliser};
use crate::{avert, info};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Msg {
    Ecoute(Evt),
    Parole(EvtParole),
    EcouterMaintenant,
    Micro(bool),
    Dire(String),
    /// Une demande texte (sans transcription) a dire a voix haute ; la reponse est renvoyee des qu'elle est prete.
    Demande { texte: String, reponse: Sender<Reponse> },
    Phrase(u64, String),
    FinCerveau(u64, Reponse),
    Quitter,
}

/// Ce que le serveur HTTP lit.
pub struct Partage {
    pub etat: Arc<Mutex<(String, String)>>,
    pub micro: Arc<AtomicBool>,
    pub voix: Mutex<String>,
}

pub struct Contexte {
    pub cfg: Config,
    pub oreilles: Mutex<Arc<dyn Oreilles>>,
    pub bouche: Arc<dyn Bouche>,
    pub partage: Partage,
    pub tx: Sender<Msg>,
    pub cerveau: Cerveau,
    pub barre: Barre,
    pub moteur: Arc<crate::moteur::Moteur>,
}

impl Contexte {
    pub fn oreilles(&self) -> Arc<dyn Oreilles> {
        self.oreilles.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Normal,
    Question,
    Conversation,
    Annonce,
    Coupe,
}

impl Mode {
    fn discussion(self) -> bool {
        matches!(self, Mode::Conversation | Mode::Annonce | Mode::Coupe)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Genre {
    Reponse,
    Annonce,
    FinConversation,
}

struct Echange {
    id: u64,
    genre: Genre,
    toi: String,
    texte_user: String,
    annulable: Annulable,
    phrases: Vec<String>,
    recues: Vec<String>,
    cerveau_fini: bool,
    rep: Option<Reponse>,
    debuts: usize,
    fins: usize,
    dernier_dire: Instant,
    par_dessus: bool,
    dit_au_debut: String,
    fin_phrase: Instant,
    t_cerveau: Option<Instant>,
    t_fin_cerveau: Option<Instant>,
    t_voix: Option<Instant>,
    /// Temps entre la fin de la parole détectée et la fin de la transcription (None : demande écrite).
    stt_ms: Option<u128>,
    depuis_texte: bool,
    reponse_tx: Option<Sender<Reponse>>,
}

enum Phase {
    Repos,
    Ecoute { mode: Mode, mot_cle: bool, limite: Option<Instant> },
    Echange(Box<Echange>),
}

pub struct Jarvis {
    ctx: Arc<Contexte>,
    rx: Receiver<Msg>,
    phase: Phase,
    annonces: VecDeque<String>,
    demandes: VecDeque<(String, Sender<Reponse>)>,
    ecouter_demande: bool,
    question_a_completer: Option<String>,
    coupe: String,
    pas_dit: String,
    suivant: u64,
    fin_voulue: Option<Instant>,
    /// Chrono du tour en cours d'écoute : fin de la parole détectée, puis durée jusqu'à la transcription (ms).
    fin_parole: Option<Instant>,
    stt_ms: Option<u128>,
}

impl Jarvis {
    pub fn new(ctx: Arc<Contexte>, rx: Receiver<Msg>) -> Jarvis {
        Jarvis {
            ctx,
            rx,
            phase: Phase::Repos,
            annonces: VecDeque::new(),
            demandes: VecDeque::new(),
            ecouter_demande: false,
            question_a_completer: None,
            coupe: String::new(),
            pas_dit: String::new(),
            suivant: 0,
            fin_voulue: None,
            fin_parole: None,
            stt_ms: None,
        }
    }

    fn cfg(&self) -> &Config {
        &self.ctx.cfg
    }
    fn casque(&self) -> bool {
        self.cfg().oui("conversation", "mode_casque")
    }
    fn continuer(&self) -> bool {
        self.cfg().oui("micro", "conversation_continue")
    }
    fn conversation_s(&self) -> f64 {
        self.cfg().num("micro", "conversation")
    }
    fn micro_ouvert(&self) -> bool {
        self.ctx.partage.micro.load(Ordering::SeqCst)
    }

    fn changer(&self, etat: &str, texte: &str, toi: &str, duree: f64) {
        {
            let mut e = self.ctx.partage.etat.lock().unwrap();
            e.0 = etat.to_string();
            if !texte.is_empty() {
                e.1 = texte.to_string();
            }
        }
        self.ctx.barre.etat(etat, texte, "", "", duree, toi);
    }

    /// La boucle : jusqu'a « Quitter ».
    pub fn lancer(mut self) {
        let phrase = self.cfg().txt("general", "phrase_demarrage");
        self.changer("repos", "Prêt", "", 0.0);
        info!("Jarvis est prêt. Dis « Hey Jarvis »…");
        if !phrase.trim().is_empty() {
            self.annonces.push_back(phrase);
        }
        loop {
            match self.rx.recv_timeout(Duration::from_millis(40)) {
                Ok(Msg::Quitter) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(m) => self.message(m),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tic();
            if self.fin_voulue.is_some_and(|t| Instant::now() >= t) {
                break;
            }
        }
        self.ctx.bouche.stop();
    }

    // ── evenements ───────────────────────────────────────────
    fn message(&mut self, m: Msg) {
        match m {
            Msg::Ecoute(e) => self.evenement_ecoute(e),
            Msg::Parole(e) => self.evenement_parole(e),
            Msg::EcouterMaintenant => match self.phase {
                Phase::Repos => self.ecouter_demande = true,
                Phase::Ecoute { .. } => {}
                Phase::Echange(_) => self.ecouter_demande = true,
            },
            Msg::Micro(actif) => {
                self.ctx.partage.micro.store(actif, Ordering::SeqCst);
                self.ctx.oreilles().micro_actif(actif);
                info!("Micro {}", if actif { "allumé" } else { "coupé" });
                if !actif && matches!(self.phase, Phase::Ecoute { .. }) {
                    self.ctx.oreilles().annuler();
                    self.phase = Phase::Repos;
                }
                let etat = self.ctx.partage.etat.lock().unwrap().0.clone();
                self.changer(&etat, "", "", 0.0);
            }
            Msg::Dire(p) => {
                if !p.trim().is_empty() {
                    self.annonces.push_back(p);
                }
            }
            Msg::Demande { texte, reponse } => self.demandes.push_back((texte, reponse)),
            Msg::Phrase(id, p) => self.phrase_du_cerveau(id, p),
            Msg::FinCerveau(id, rep) => self.fin_du_cerveau(id, rep),
            Msg::Quitter => {}
        }
    }

    fn evenement_ecoute(&mut self, e: Evt) {
        match (&mut self.phase, e) {
            (_, Evt::Erreur(m)) => avert!("écoute : {m}"),
            (Phase::Repos, Evt::MotCle(score)) => {
                if self.micro_ouvert() {
                    info!("« Hey Jarvis » entendu ({score:.2})");
                    self.demarrer_ecoute(Mode::Normal, true);
                }
            }
            (Phase::Ecoute { limite, .. }, Evt::DebutParole) => {
                *limite = None;
                self.changer("parole", "Je t'entends…", "", 0.0);
            }
            (Phase::Ecoute { .. }, Evt::FinParole) => {
                self.fin_parole = Some(Instant::now());
                self.changer("reflechit", "", "", 0.0)
            }
            (Phase::Ecoute { mode, mot_cle, .. }, Evt::Transcription { texte, audio_ms, calcul_ms }) => {
                let (mode, mot_cle) = (*mode, *mot_cle);
                info!("transcription {audio_ms} ms d'audio en {calcul_ms} ms");
                self.stt_ms = self.fin_parole.take().map(|t| t.elapsed().as_millis());
                self.phase = Phase::Repos;
                self.texte_entendu(mode, mot_cle, texte, Instant::now());
            }
            (Phase::Ecoute { mode, .. }, Evt::RienEntendu) => {
                let mode = *mode;
                self.rien_entendu(mode);
            }
            (Phase::Echange(_), e) => self.ecoute_pendant_la_parole(e),
            _ => {}
        }
    }

    fn evenement_parole(&mut self, e: EvtParole) {
        let Phase::Echange(ex) = &mut self.phase else { return };
        match e {
            EvtParole::Debut => {
                ex.debuts += 1;
                if ex.t_voix.is_none() {
                    ex.t_voix = Some(Instant::now());
                }
                let p = ex.phrases.get(ex.debuts - 1).cloned().unwrap_or_default();
                let duree = p.chars().count() as f64 / 15.0;
                let etat = if ex.par_dessus { "parle_ecoute" } else { "parle" };
                self.ctx.oreilles().jarvis_parle(true);
                self.changer(etat, &p, "", duree);
            }
            EvtParole::Fin | EvtParole::Interrompu => ex.fins += 1,
            EvtParole::Erreur(m) => {
                avert!("voix : {m}");
                ex.fins += 1;
            }
        }
    }

    // ── ecoute d'une commande ────────────────────────────────
    fn demarrer_ecoute(&mut self, mode: Mode, mot_cle: bool) {
        let m = |c: &str| self.cfg().num("micro", c);
        let continuer = self.continuer();
        let attente = match mode {
            Mode::Conversation => {
                if continuer { m("fin_conversation") } else { m("conversation") }
            }
            Mode::Coupe => 2.0,
            Mode::Annonce => m("conversation"),
            _ => m("attente_debut"),
        };
        let texte = if mode == Mode::Conversation && continuer { "On discute… (dis « stop » pour finir)" } else { "À toi, je t'écoute…" };
        self.changer("ecoute", texte, "", 0.0);
        if self.cfg().oui("micro", "ding") && !mode.discussion() {
            self.ctx.bouche.ding();
        }
        self.ctx.bouche.prechauffer();
        if !mot_cle {
            self.ctx.oreilles().ecouter_maintenant();
        }
        self.phase = Phase::Ecoute { mode, mot_cle, limite: Some(Instant::now() + Duration::from_secs_f64(attente.max(0.5))) };
    }

    /// Rien entendu avant la fin du delai (ou transcription vide) : on revient au « Hey Jarvis », ou la discussion continue.
    fn rien_entendu(&mut self, mode: Mode) {
        self.phase = Phase::Repos;
        self.changer("repos", "", "", 0.0);
        if mode == Mode::Coupe && (self.continuer() || self.conversation_s() > 0.0) {
            self.demarrer_ecoute(Mode::Conversation, false); // il continue d'ecouter apres t'avoir coupe
        }
    }

    /// Ce que l'ecoute a transcrit : mots d'arret, fin de conversation, ou une vraie demande pour le cerveau.
    fn texte_entendu(&mut self, mode: Mode, mot_cle: bool, texte: String, fin_phrase: Instant) {
        let mut texte = texte.trim().to_string();
        if mot_cle || mode == Mode::Coupe {
            texte = commande_autour_du_mot(&texte);
        }
        let discussion = mode.discussion();
        if texte.trim().is_empty() {
            info!("(rien compris)");
            self.phase = Phase::Repos;
            self.changer("repos", "", "", 0.0);
            // un bruit ne coupe pas la discussion
            if matches!(mode, Mode::Conversation | Mode::Coupe) && (self.continuer() || self.conversation_s() > 0.0) {
                self.demarrer_ecoute(Mode::Conversation, false);
            }
            return;
        }
        let a_completer = self.question_a_completer.take();
        info!("Toi    : {texte}");
        if est_stop(&texte) {
            // « stop » dit à Jarvis : le pilotage du clavier et de la souris s'arrête aussi, entre deux actions
            jarvis_registre::pilotage::demander_arret();
        }
        if mode == Mode::Coupe && est_stop(&texte) {
            info!("Jarvis se tait");
            self.fin_sans_rien_dire();
            self.changer("repos", "", "", 0.0);
            return;
        }
        if discussion && est_stop(&texte) {
            info!("Fin de la conversation");
            self.commencer(Genre::FinConversation, String::new(), String::new(), fin_phrase, None, false);
            return;
        }
        if mode == Mode::Coupe {
            if let Some(a) = a_completer {
                texte = format!("{a} {texte}");
                info!("Ta phrase en entier : {texte}");
            }
        }
        let toi = {
            let s = enlever_mot_activation(&texte);
            if s.is_empty() { texte.clone() } else { s }
        };
        self.commencer(Genre::Reponse, toi, texte, fin_phrase, None, false);
    }

    /// Les mots d'arret a la fin : la conversation s'arrete sans que Jarvis dise rien (les modules ferment ce qui etait en cours).
    fn fin_sans_rien_dire(&mut self) {
        let moteur = self.ctx.moteur.clone();
        std::thread::spawn(move || {
            let _ = moteur.fin();
        });
    }

    // ── une reponse (ou une annonce) en train d'etre dite ────
    fn commencer(&mut self, genre: Genre, toi: String, texte: String, fin_phrase: Instant, rep_tx: Option<Sender<Reponse>>, depuis_texte: bool) {
        self.suivant += 1;
        let id = self.suivant;
        let annulable = Annulable::default();
        let ex = Echange {
            id,
            genre,
            toi: toi.clone(),
            texte_user: texte.clone(),
            annulable: annulable.clone(),
            phrases: Vec::new(),
            recues: Vec::new(),
            cerveau_fini: genre == Genre::Annonce,
            rep: None,
            debuts: 0,
            fins: 0,
            dernier_dire: Instant::now(),
            par_dessus: false,
            dit_au_debut: String::new(),
            fin_phrase,
            t_cerveau: None,
            t_fin_cerveau: None,
            t_voix: None,
            stt_ms: self.stt_ms.take(),
            depuis_texte,
            reponse_tx: rep_tx,
        };
        let tx = self.ctx.tx.clone();
        match genre {
            Genre::Reponse => {
                self.changer("reflechit", &texte, &toi, 0.0);
                let (coupe, pas_dit) = (std::mem::take(&mut self.coupe), std::mem::take(&mut self.pas_dit));
                let ctx = self.ctx.clone();
                std::thread::spawn(move || {
                    let envoi = tx.clone();
                    let rep = ctx.cerveau.repondre(&texte, "voix", &coupe, &pas_dit, &annulable, &mut |p| {
                        let _ = envoi.send(Msg::Phrase(id, p));
                    });
                    let _ = tx.send(Msg::FinCerveau(id, rep));
                });
            }
            Genre::FinConversation => {
                self.changer("reflechit", "", "", 0.0);
                let moteur = self.ctx.moteur.clone();
                std::thread::spawn(move || {
                    let bilan = moteur.fin()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "D'accord, à plus tard !".into());
                    let _ = tx.send(Msg::Phrase(id, bilan.clone()));
                    let _ = tx.send(Msg::FinCerveau(id, Reponse { texte: bilan, suivi: false, reste: Some(String::new()) }));
                });
            }
            Genre::Annonce => {}
        }
        self.phase = Phase::Echange(Box::new(ex));
    }

    fn dire(ex: &mut Echange, bouche: &dyn Bouche, texte: &str) {
        for m in decouper_phrases(texte, 40) {
            bouche.dire(&m);
            ex.phrases.push(m);
        }
        ex.dernier_dire = Instant::now();
    }

    fn phrase_du_cerveau(&mut self, id: u64, p: String) {
        let ctx = self.ctx.clone();
        let Phase::Echange(ex) = &mut self.phase else { return };
        if ex.id != id {
            return;
        }
        ex.t_cerveau.get_or_insert_with(Instant::now);
        ex.recues.push(p.clone());
        Self::dire(ex, ctx.bouche.as_ref(), &p);
    }

    fn fin_du_cerveau(&mut self, id: u64, rep: Reponse) {
        let ctx = self.ctx.clone();
        let Phase::Echange(ex) = &mut self.phase else { return };
        if ex.id != id {
            return;
        }
        let reste = rep.reste.clone().unwrap_or_else(|| rep.texte.clone());
        if !reste.trim().is_empty() {
            Self::dire(ex, ctx.bouche.as_ref(), &reste);
        }
        if ex.genre == Genre::Reponse {
            info!("Jarvis : {}", rep.texte);
        }
        if let Some(tx) = ex.reponse_tx.take() {
            let _ = tx.send(rep.clone());
        }
        ex.t_fin_cerveau = Some(Instant::now());
        ex.rep = Some(rep);
        ex.cerveau_fini = true;
        ex.dernier_dire = Instant::now();
    }

    /// Ce que l'ecoute entend pendant que Jarvis parle : « Hey Jarvis », ta voix, un mot d'arret.
    fn ecoute_pendant_la_parole(&mut self, e: Evt) {
        let ctx = self.ctx.clone();
        let cfg = &ctx.cfg;
        let interrompre = self.micro_ouvert() && cfg.oui("micro", "interrompre");
        let couper = interrompre && cfg.oui("micro", "couper_en_parlant");
        let casque = self.casque();
        let Phase::Echange(ex) = &mut self.phase else { return };
        match e {
            Evt::MotCle(score) => {
                let seuil = (cfg.num("micro", "seuil_activation") as f32).max(0.7);
                if interrompre && score >= seuil {
                    info!("Coupé par « Hey Jarvis »");
                    self.interrompre(Interruption::MotCle);
                }
            }
            Evt::DebutParole if couper => {
                if !ex.par_dessus {
                    ex.par_dessus = true;
                    ex.dit_au_debut = ex.phrases[..ex.debuts.min(ex.phrases.len())].join(" ");
                    if casque {
                        info!("Tu me parles par-dessus : je finis ma phrase et je t'écoute");
                    }
                }
            }
            Evt::Transcription { texte, .. } if couper => {
                let texte = texte.trim().to_string();
                ex.par_dessus = false;
                if texte.is_empty() {
                    info!("Bruit pendant qu'il parlait : il continue");
                } else if est_stop(&texte) && !sa_propre_voix(&texte, &ex.phrases) {
                    info!("« {texte} » pendant que je parlais : je me tais");
                    self.interrompre(Interruption::Stop);
                } else if casque {
                    info!("Ta phrase, entendue pendant que je parlais : {texte}");
                    self.interrompre(Interruption::Phrase(texte));
                } else {
                    info!("Entendu pendant que je parlais (pas un mot d'arrêt, j'ignore) : {texte}");
                }
            }
            Evt::RienEntendu | Evt::FinParole => ex.par_dessus = false,
            _ => {}
        }
    }

    fn interrompre(&mut self, cause: Interruption) {
        if matches!(cause, Interruption::Stop) {
            jarvis_registre::pilotage::demander_arret(); // « stop » pendant qu'il agit : arrêt d'urgence du pilotage
        }
        let Phase::Echange(ex) = std::mem::replace(&mut self.phase, Phase::Repos) else { return };
        let ex = *ex;
        self.ctx.bouche.stop();
        self.ctx.oreilles().jarvis_parle(false);
        ex.annulable.couper();
        if let Some(tx) = &ex.reponse_tx {
            let _ = tx.send(ex.rep.clone().unwrap_or(Reponse { texte: ex.recues.join(" "), ..Default::default() }));
        }
        let complet = if ex.recues.is_empty() { ex.rep.as_ref().map(|r| r.texte.clone()).unwrap_or_default() } else { ex.recues.join(" ") };
        let dit = ex.phrases[..ex.debuts.min(ex.phrases.len())].join(" ");
        if ex.genre != Genre::FinConversation {
            self.noter_coupure(&dit, &if ex.genre == Genre::Annonce { ex.phrases.join(" ") } else { complet });
        }
        self.changer("repos", "", "", 0.0);
        match cause {
            Interruption::Stop => {
                self.pas_dit.clear();
                self.fin_sans_rien_dire();
            }
            Interruption::Phrase(texte) => {
                if ex.genre == Genre::Reponse && dit.chars().count() < 40 {
                    self.question_a_completer = Some(ex.texte_user.clone()); // il n'avait presque rien dit : tu continuais sans doute
                    self.coupe = "…".into();
                    self.pas_dit.clear();
                }
                self.texte_entendu(Mode::Coupe, false, texte, Instant::now());
            }
            Interruption::MotCle => self.demarrer_ecoute(Mode::Normal, true),
        }
    }

    /// Dit au cerveau ou il a ete coupe : ce qu'il a dit, et ce qu'il n'a pas eu le temps de dire.
    fn noter_coupure(&mut self, dit: &str, complet: &str) {
        let dit = dit.trim();
        let mots: Vec<&str> = complet.split_whitespace().collect();
        let pas_dit = if dit.is_empty() {
            complet.trim().to_string()
        } else {
            mots.iter().skip(dit.split_whitespace().count()).copied().collect::<Vec<_>>().join(" ")
        };
        self.coupe = if !dit.is_empty() && pas_dit.is_empty() { String::new() } else if dit.is_empty() { "…".into() } else { dit.to_string() };
        self.pas_dit = pas_dit;
        let fin: String = dit.chars().rev().take(80).collect::<Vec<_>>().into_iter().rev().collect();
        info!("Coupé après « {fin} »{}", if self.pas_dit.is_empty() { " (il avait fini)".to_string() } else { format!(" ; pas dit : « {} »", self.pas_dit.chars().take(120).collect::<String>()) });
    }

    // ── a chaque tour ────────────────────────────────────────
    fn tic(&mut self) {
        let ctx = self.ctx.clone();
        match &mut self.phase {
            Phase::Ecoute { mode, limite: Some(l), .. } if Instant::now() >= *l => {
                let mode = *mode;
                ctx.oreilles().annuler();
                info!("(personne n'a parlé)");
                self.rien_entendu(mode);
            }
            Phase::Echange(ex) => {
                if ex.cerveau_fini && !ctx.bouche.parle() && ex.dernier_dire.elapsed() > Duration::from_millis(150) {
                    self.terminer();
                } else if ex.cerveau_fini && ex.dernier_dire.elapsed() > Duration::from_secs(180) {
                    avert!("la voix ne finit pas : j'abandonne cette phrase");
                    ctx.bouche.stop();
                    self.terminer();
                }
            }
            Phase::Repos => self.au_repos(),
            _ => {}
        }
    }

    fn au_repos(&mut self) {
        if let Some(p) = self.annonces.pop_front() {
            self.changer("parle", &p, "", 0.0);
            self.commencer(Genre::Annonce, String::new(), String::new(), Instant::now(), None, false);
            let ctx = self.ctx.clone();
            if let Phase::Echange(ex) = &mut self.phase {
                Self::dire(ex, ctx.bouche.as_ref(), &p);
            }
        } else if let Some((texte, tx)) = self.demandes.pop_front() {
            self.ctx.oreilles().annuler();
            self.commencer(Genre::Reponse, texte.clone(), texte, Instant::now(), Some(tx), true);
        } else if self.ecouter_demande {
            self.ecouter_demande = false;
            self.demarrer_ecoute(Mode::Normal, false);
        }
    }

    /// La reponse (ou l'annonce) est finie d'etre dite : suite de la conversation.
    fn terminer(&mut self) {
        let Phase::Echange(ex) = std::mem::replace(&mut self.phase, Phase::Repos) else { return };
        let ex = *ex;
        self.ctx.oreilles().jarvis_parle(false);
        self.changer("repos", "", "", 0.0);
        let suivant = match ex.genre {
            Genre::Reponse => {
                let rep = ex.rep.clone().unwrap_or_default();
                // l'echange s'ajoute au fil du chat de l'ile (sans changer l'etat affiche)
                self.ctx.barre.etat("", "", &ex.toi, &rep.texte, 0.0, "");
                self.journal_latence(&ex);
                if rep.suivi {
                    Some(Mode::Question)
                } else if ex.depuis_texte {
                    None
                } else if self.continuer() || self.conversation_s() > 0.0 {
                    Some(Mode::Conversation)
                } else {
                    None
                }
            }
            Genre::Annonce => {
                if self.micro_ouvert() && self.annonces.is_empty() && self.conversation_s() > 0.0 { Some(Mode::Annonce) } else { None }
            }
            Genre::FinConversation => None,
        };
        if let Some(mode) = suivant {
            self.demarrer_ecoute(mode, false);
        }
    }

    /// Une ligne de temps par tour dans le journal de la voix : « tour : stt=0.42s ia_1er=0.90s … ».
    fn journal_latence(&self, ex: &Echange) {
        if !self.cfg().oui("conversation", "journal_latence") {
            return;
        }
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis();
        let t = Temps {
            stt: ex.stt_ms,
            ia_1er: ex.t_cerveau.map(|c| ms(ex.fin_phrase, c)),
            ia_fin: ex.t_fin_cerveau.map(|c| ms(ex.fin_phrase, c)),
            tts_1re: ex.t_voix.map(|v| ms(ex.fin_phrase, v)),
        };
        info!("{}", t.ligne());
    }
}

/// Les temps d'un tour, en ms. `ia_*` et `tts_1re` sont comptés depuis la fin de la transcription (ou la demande
/// écrite) ; `stt` va de la fin de la parole détectée à la transcription.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Temps {
    stt: Option<u128>,
    ia_1er: Option<u128>,
    ia_fin: Option<u128>,
    tts_1re: Option<u128>,
}

impl Temps {
    /// Fin de la parole → début de la première phrase dite (ce que l'utilisateur ressent).
    fn total(&self) -> Option<u128> {
        self.tts_1re.map(|t| t + self.stt.unwrap_or(0))
    }

    fn ligne(&self) -> String {
        let s = |v: Option<u128>| v.map(|m| format!("{:.2}s", m as f64 / 1000.0)).unwrap_or_else(|| "-".into());
        let lent = if self.total().is_some_and(|t| t >= 1500) { " (trop lent)" } else { "" };
        format!("tour : stt={} ia_1er={} ia_fin={} tts_1re={} total={}{lent}", s(self.stt), s(self.ia_1er), s(self.ia_fin), s(self.tts_1re), s(self.total()))
    }
}

enum Interruption {
    MotCle,
    Stop,
    Phrase(String),
}

/// Le mot d'arret entendu est dans la phrase que Jarvis dit : c'est sans doute l'echo de sa voix, pas toi.
fn sa_propre_voix(entendu: &str, phrases: &[String]) -> bool {
    let n = normaliser(entendu);
    !n.is_empty() && phrases.iter().any(|t| format!(" {} ", normaliser(t)).contains(&format!(" {n} ")))
}

pub fn canal() -> (Sender<Msg>, Receiver<Msg>) {
    channel()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ligne_de_temps_du_tour() {
        let t = Temps { stt: Some(420), ia_1er: Some(600), ia_fin: Some(900), tts_1re: Some(800) };
        assert_eq!(t.ligne(), "tour : stt=0.42s ia_1er=0.60s ia_fin=0.90s tts_1re=0.80s total=1.22s");
        assert_eq!(t.total(), Some(1220));
        let lent = Temps { stt: Some(900), ia_1er: Some(1000), ia_fin: None, tts_1re: Some(1200) };
        assert!(lent.ligne().ends_with("total=2.10s (trop lent)") && lent.ligne().contains("ia_fin=-"));
        // demande écrite : pas de transcription, pas de voix si l'appel a échoué
        let ecrit = Temps { stt: None, ia_1er: None, ia_fin: None, tts_1re: None };
        assert_eq!(ecrit.ligne(), "tour : stt=- ia_1er=- ia_fin=- tts_1re=- total=-");
    }
}
