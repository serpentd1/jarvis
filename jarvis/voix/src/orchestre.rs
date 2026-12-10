//! L'orchestration de la conversation (portee de la classe Jarvis de main.py) : etats, mode d'ecoute, suite de la
//! conversation, coupure de la parole (barge-in), lecture phrase par phrase pendant le flux de la barre.
//!
//! Un seul fil (« worker ») recoit tous les evenements (ecoute, bouche, HTTP, cerveau) et fait avancer la machine.

use crate::barre::Barre;
use crate::cerveau::{Annulable, Cerveau, ContexteCoupure, Reponse};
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
    /// Apres avoir coupe la parole de Jarvis : la phrase de l'utilisateur.
    Coupe,
    /// Quelques secondes de plus apres une phrase tres courte coupee (« attends ») : il continue, sans mot de reveil.
    Suite,
}

impl Mode {
    fn discussion(self) -> bool {
        matches!(self, Mode::Conversation | Mode::Annonce | Mode::Coupe | Mode::Suite)
    }
}

/// Volume relatif de Jarvis des qu'il entend une vraie parole par-dessus la sienne.
const NIVEAU_BAISSE: f32 = 0.3;
/// Apres une coupure par les mots, on attend au plus ce temps la fin de ta phrase (garde-fou).
const ATTENTE_PHRASE_COUPEE: Duration = Duration::from_secs(30);
/// Une phrase coupee de ce nombre de mots (ou moins) : on laisse du temps pour la suite.
const MOTS_PHRASE_COURTE: usize = 2;
/// Secondes laissees pour la suite d'une phrase tres courte.
const ATTENTE_SUITE_S: f64 = 3.0;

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
    /// Phrases (un `dire` chacune) jouees en entier : la phrase en cours est `phrases[lues]`.
    lues: usize,
    dernier_dire: Instant,
    /// L'utilisateur parle par-dessus Jarvis (DebutParole recu, transcription finale pas encore arrivee).
    par_dessus: bool,
    /// Sa parole est finie (FinParole) : les partiels en retard sont ignores.
    fini_parole: bool,
    /// Le volume de Jarvis est baisse en ce moment.
    baisse: bool,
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
    /// Le contexte de la derniere coupure (envoye au cerveau avec la phrase de l'utilisateur).
    coupure: Option<Coupure>,
    /// Phrase tres courte retenue (≤ 2 mots) en attendant la suite.
    retenu: Option<String>,
    /// Ce que Jarvis disait quand on l'a coupe : l'echo de ses enceintes est retire de ta phrase.
    echo_coupure: Vec<String>,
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
            coupure: None,
            retenu: None,
            echo_coupure: Vec::new(),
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
                    self.abandonner_coupure();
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
                let p = ex.phrases.get(ex.lues).or_else(|| ex.phrases.get(ex.debuts - 1)).cloned().unwrap_or_default();
                let duree = p.chars().count() as f64 / 15.0;
                let etat = if ex.par_dessus { "parle_ecoute" } else { "parle" };
                self.ctx.oreilles().jarvis_parle(true);
                self.changer(etat, &p, "", duree);
            }
            EvtParole::PhraseLue => ex.lues += 1,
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
            Mode::Suite => ATTENTE_SUITE_S,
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
        if mode == Mode::Suite && self.retenu.is_some() {
            // personne n'a continue : la phrase courte part telle quelle
            self.texte_entendu(Mode::Suite, false, String::new(), Instant::now());
            return;
        }
        self.abandonner_coupure();
        if mode == Mode::Coupe && (self.continuer() || self.conversation_s() > 0.0) {
            self.demarrer_ecoute(Mode::Conversation, false); // il continue d'ecouter apres t'avoir coupe
        }
    }

    /// Ce que l'ecoute a transcrit : mots d'arret, fin de conversation, ou une vraie demande pour le cerveau.
    fn texte_entendu(&mut self, mode: Mode, mot_cle: bool, texte: String, fin_phrase: Instant) {
        let mut texte = texte.trim().to_string();
        if mode == Mode::Coupe {
            texte = sans_echo(&texte, &self.echo_coupure); // sa propre voix, reentendue par les enceintes
        }
        if mot_cle || mode == Mode::Coupe || mode == Mode::Suite {
            texte = commande_autour_du_mot(&texte);
        }
        if mode == Mode::Suite {
            // la suite d'une phrase tres courte : on recolle les deux morceaux
            if let Some(debut) = self.retenu.take() {
                texte = if texte.trim().is_empty() { debut } else { format!("{debut} {}", texte.trim()) };
                info!("Ta phrase en entier : {texte}");
            }
        }
        let discussion = mode.discussion();
        if texte.trim().is_empty() {
            info!("(rien compris)");
            self.abandonner_coupure();
            self.phase = Phase::Repos;
            self.changer("repos", "", "", 0.0);
            // un bruit ne coupe pas la discussion
            if matches!(mode, Mode::Conversation | Mode::Coupe | Mode::Suite) && (self.continuer() || self.conversation_s() > 0.0) {
                self.demarrer_ecoute(Mode::Conversation, false);
            }
            return;
        }
        info!("Toi    : {texte}");
        if est_stop(&texte) {
            // « stop » dit à Jarvis : le pilotage du clavier et de la souris s'arrête aussi, entre deux actions
            jarvis_registre::pilotage::demander_arret();
        }
        if matches!(mode, Mode::Coupe | Mode::Suite) && est_stop(&texte) {
            info!("Jarvis se tait");
            self.abandonner_coupure();
            self.question_a_completer = None;
            self.fin_sans_rien_dire();
            self.changer("repos", "", "", 0.0);
            return;
        }
        if mode == Mode::Coupe && mots_utiles(&texte) <= MOTS_PHRASE_COURTE {
            // « attends » : il va peut-etre continuer. On laisse quelques secondes (sans « Hey Jarvis »), puis on envoie.
            info!("Phrase très courte : je t'écoute encore {ATTENTE_SUITE_S} s");
            self.retenu = Some(texte);
            self.phase = Phase::Repos;
            self.demarrer_ecoute(Mode::Suite, false);
            return;
        }
        let a_completer = self.question_a_completer.take();
        if discussion && est_stop(&texte) {
            info!("Fin de la conversation");
            self.abandonner_coupure();
            self.commencer(Genre::FinConversation, String::new(), String::new(), fin_phrase, None, false);
            return;
        }
        if matches!(mode, Mode::Coupe | Mode::Suite) {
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
            lues: 0,
            dernier_dire: Instant::now(),
            par_dessus: false,
            fini_parole: false,
            baisse: false,
            fin_phrase,
            t_cerveau: None,
            t_fin_cerveau: None,
            t_voix: None,
            stt_ms: self.stt_ms.take(),
            depuis_texte,
            reponse_tx: rep_tx,
        };
        let tx = self.ctx.tx.clone();
        // la reponse coupee : on sait maintenant ce qu'il restait a dire ; si elle tournait encore, on l'annule ici
        let contexte = if genre == Genre::Reponse { self.finaliser_coupure() } else { self.abandonner_coupure(); None };
        match genre {
            Genre::Reponse => {
                self.changer("reflechit", &texte, &toi, 0.0);
                let (coupe, pas_dit) = (std::mem::take(&mut self.coupe), std::mem::take(&mut self.pas_dit));
                let ctx = self.ctx.clone();
                std::thread::spawn(move || {
                    let envoi = tx.clone();
                    let rep = ctx.cerveau.repondre(&texte, "voix", &coupe, &pas_dit, contexte.as_ref(), &annulable, &mut |p| {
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
                    let _ = tx.send(Msg::FinCerveau(id, Reponse { texte: bilan, suivi: false, reste: Some(String::new()), fin_recue: true }));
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
        if let Some(c) = self.coupure.as_mut().filter(|c| c.id == id) {
            c.apres.push(p); // reponse coupee : on la lit en silence, pour savoir ce qu'il restait a dire
            return;
        }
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
        if let Some(c) = self.coupure.as_mut().filter(|c| c.id == id) {
            let reste = rep.reste.clone().unwrap_or_else(|| rep.texte.clone());
            if !reste.trim().is_empty() {
                c.apres.push(reste);
            }
            c.fini = rep.fin_recue;
            return;
        }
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

    /// Ce que l'ecoute entend pendant que Jarvis parle : « Hey Jarvis », ta voix par-dessus la sienne (casque ou
    /// enceintes), un mot d'arret. Des qu'il entend un vrai mot il baisse la voix ; au bout de `mots_pour_couper` vrais
    /// mots (ou un mot d'arret) il se tait et ecoute ta phrase en entier ; si ce n'etait qu'un bruit il remet le volume.
    fn ecoute_pendant_la_parole(&mut self, e: Evt) {
        let ctx = self.ctx.clone();
        let cfg = &ctx.cfg;
        let micro = self.micro_ouvert();
        let interrompre = micro && cfg.oui("micro", "interrompre");
        let couper = micro && cfg.oui("micro", "couper_en_parlant");
        let baisser = cfg.oui("micro", "baisser_le_son");
        let seuil_mots = cfg.mots_pour_couper();
        let casque = self.casque();
        let Phase::Echange(ex) = &mut self.phase else { return };
        let bouche = ctx.bouche.as_ref();
        match e {
            Evt::MotCle(score) => {
                let seuil = (cfg.num("micro", "seuil_activation") as f32).max(0.7);
                if interrompre && score >= seuil {
                    info!("Coupé par « Hey Jarvis »");
                    self.interrompre(Interruption::MotCle);
                }
            }
            Evt::DebutParole if couper => {
                ex.par_dessus = true;
                ex.fini_parole = false;
                if casque && baisser && !ex.baisse {
                    // au casque il n'y a pas d'echo : la moindre voix baisse deja la sienne
                    info!("Tu me parles par-dessus : je baisse la voix et je t'écoute");
                    bouche.volume_relatif(NIVEAU_BAISSE);
                    ex.baisse = true;
                }
            }
            Evt::Partiel(texte) if couper && ex.par_dessus && !ex.fini_parole => {
                let echo = texte_echo(ex);
                let propre = sans_echo(&texte, &echo);
                let stop = est_stop(&propre) && !sa_propre_voix(&propre, &ex.phrases);
                let geste = geste_partiel(mots_reels(&texte, &echo), stop, ex.baisse, baisser, seuil_mots);
                match geste {
                    Geste::Baisser => {
                        info!("J'entends « {texte} » par-dessus ma voix : je baisse");
                        bouche.volume_relatif(NIVEAU_BAISSE);
                        ex.baisse = true;
                    }
                    Geste::Couper => {
                        info!("« {texte} » pendant que je parlais : je me tais et j'écoute la suite");
                        self.interrompre(Interruption::Mots);
                    }
                    Geste::Stop => {
                        info!("« {texte} » pendant que je parlais : je me tais");
                        self.interrompre(Interruption::Stop);
                    }
                    Geste::Rien | Geste::Remonter => {}
                }
            }
            Evt::FinParole if couper => ex.fini_parole = true,
            Evt::Transcription { texte, .. } if couper => {
                let texte = texte.trim().to_string();
                ex.par_dessus = false;
                ex.fini_parole = true;
                let echo = texte_echo(ex);
                let propre = sans_echo(&texte, &echo);
                let stop = est_stop(&propre) && !sa_propre_voix(&propre, &ex.phrases);
                let geste = if texte.is_empty() {
                    if ex.baisse { Geste::Remonter } else { Geste::Rien }
                } else {
                    geste_final(mots_reels(&texte, &echo), stop, casque, ex.baisse, seuil_mots)
                };
                match geste {
                    Geste::Stop => {
                        info!("« {texte} » pendant que je parlais : je me tais");
                        self.interrompre(Interruption::Stop);
                    }
                    Geste::Couper => {
                        info!("Ta phrase, entendue pendant que je parlais : {propre}");
                        self.interrompre(Interruption::Phrase(propre));
                    }
                    Geste::Remonter => {
                        info!("Ce n'était pas pour moi (« {texte} ») : je remets la voix et je continue");
                        bouche.volume_relatif(1.0);
                        ex.baisse = false;
                    }
                    Geste::Rien | Geste::Baisser => info!("Entendu pendant que je parlais (pas assez de mots pour me couper) : {texte}"),
                }
            }
            Evt::RienEntendu => {
                ex.par_dessus = false;
                ex.fini_parole = true;
                if ex.baisse {
                    info!("Bruit pendant que je parlais : je remets la voix et je continue");
                    bouche.volume_relatif(1.0);
                    ex.baisse = false;
                }
            }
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
        self.ctx.bouche.volume_relatif(1.0); // le volume normal pour la suite
        self.ctx.oreilles().jarvis_parle(false);
        if let Some(tx) = &ex.reponse_tx {
            let _ = tx.send(ex.rep.clone().unwrap_or(Reponse { texte: ex.recues.join(" "), ..Default::default() }));
        }
        self.echo_coupure = texte_echo(&ex);
        let parlait = ex.debuts > ex.fins;
        let n_dit = nb_dites(ex.phrases.len(), ex.lues, parlait);
        let dit = ex.phrases[..n_dit].join(" ");
        let complet = if ex.genre == Genre::Annonce || !ex.recues.is_empty() || ex.rep.is_none() {
            ex.phrases.join(" ")
        } else {
            ex.rep.as_ref().map(|r| r.texte.clone()).unwrap_or_default()
        };
        // la reponse du cerveau n'est PAS annulee tout de suite (sauf « stop ») : on la lit en silence jusqu'a ce que ta
        // phrase soit transcrite, pour savoir ce qu'il restait a dire
        let garder = ex.genre == Genre::Reponse && !matches!(cause, Interruption::Stop) && self.cfg().oui("micro", "couper_en_parlant");
        if garder {
            self.coupure = Some(Coupure {
                id: ex.id,
                annulable: ex.annulable.clone(),
                question: ex.texte_user.clone(),
                phrases: ex.phrases.clone(),
                n_dit,
                reprise_idx: ex.lues.min(ex.phrases.len()),
                apres: Vec::new(),
                fini: ex.rep.as_ref().is_some_and(|r| r.fin_recue),
                a_completer: false,
            });
        } else {
            ex.annulable.couper();
        }
        if ex.genre != Genre::FinConversation {
            self.noter_coupure(&dit, &complet);
        }
        self.changer("repos", "", "", 0.0);
        match cause {
            Interruption::Stop => {
                self.pas_dit.clear();
                self.fin_sans_rien_dire();
            }
            Interruption::Phrase(texte) => {
                self.noter_phrase_courte(&ex, &dit);
                self.texte_entendu(Mode::Coupe, false, texte, Instant::now());
            }
            Interruption::Mots => {
                // il se tait mais l'ecoute continue : la phrase complete arrive (FinParole puis Transcription)
                self.noter_phrase_courte(&ex, &dit);
                self.phase = Phase::Ecoute { mode: Mode::Coupe, mot_cle: false, limite: Some(Instant::now() + ATTENTE_PHRASE_COUPEE) };
                self.changer("parole", "Je t'écoute…", "", 0.0);
            }
            Interruption::MotCle => self.demarrer_ecoute(Mode::Normal, true),
        }
    }

    /// Il n'avait presque rien dit : tu continuais sans doute ta phrase (elle sera recollee a la question).
    fn noter_phrase_courte(&mut self, ex: &Echange, dit: &str) {
        if ex.genre == Genre::Reponse && dit.chars().count() < 40 {
            self.question_a_completer = Some(ex.texte_user.clone());
            if let Some(c) = &mut self.coupure {
                c.a_completer = true;
            }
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

    /// La phrase de l'utilisateur est la : on arrete le cerveau de la reponse coupee (s'il tournait encore) et on
    /// prepare ce qu'on lui dit : ce qui a ete dit / pas dit (avec tout ce qui est arrive depuis) et de quoi reprendre.
    fn finaliser_coupure(&mut self) -> Option<ContexteCoupure> {
        let c = self.coupure.take()?;
        if !c.fini {
            c.annulable.couper();
        }
        let dit = c.phrases[..c.n_dit.min(c.phrases.len())].join(" ");
        let complet = [c.phrases.join(" "), c.apres.join(" ")].into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join(" ");
        self.noter_coupure(&dit, &complet);
        if c.a_completer {
            self.coupe = "…".into();
            self.pas_dit.clear();
        }
        Some(ContexteCoupure { question_coupee: c.question, reprise_depuis: reprise_depuis(&c.phrases, c.reprise_idx, &c.apres), pas_dit_complet: c.fini })
    }

    /// La reponse coupee ne servira pas (rien compris, mot d'arret, micro coupe…) : on arrete le cerveau.
    fn abandonner_coupure(&mut self) {
        self.question_a_completer = None; // la phrase interrompue ne sera pas completee : rien a recoller plus tard
        if let Some(c) = self.coupure.take() {
            c.annulable.couper();
        }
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
        self.abandonner_coupure(); // au repos, plus aucune reponse coupee en attente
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
        if ex.baisse {
            self.ctx.bouche.volume_relatif(1.0);
        }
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
    /// Ta phrase entiere est deja transcrite.
    Phrase(String),
    /// Assez de vrais mots entendus : il se tait, ta phrase n'est pas finie.
    Mots,
}

/// La reponse coupee, gardee jusqu'a ce que ta phrase soit transcrite.
struct Coupure {
    id: u64,
    annulable: Annulable,
    /// La demande dont la reponse a ete coupee.
    question: String,
    /// Tout ce qui avait ete envoye a la voix.
    phrases: Vec<String>,
    /// Nombre de ces phrases comptees comme dites (la phrase en cours comprise).
    n_dit: usize,
    /// La phrase a redire pour reprendre : celle qui etait en cours (ou la suivante), depuis son debut.
    reprise_idx: usize,
    /// Ce que le cerveau a donne depuis la coupure (lu en silence).
    apres: Vec<String>,
    /// Le `{"fin":true}` est arrive.
    fini: bool,
    a_completer: bool,
}

/// Le mot d'arret entendu est dans la phrase que Jarvis dit : c'est sans doute l'echo de sa voix, pas toi.
fn sa_propre_voix(entendu: &str, phrases: &[String]) -> bool {
    let n = normaliser(entendu);
    !n.is_empty() && phrases.iter().any(|t| format!(" {} ", normaliser(t)).contains(&format!(" {n} ")))
}

// ── ce que l'utilisateur dit par-dessus Jarvis ───────────────

/// Bruits de bouche et hesitations : ils ne comptent pas comme de vrais mots.
const HESITATIONS: [&str; 26] = [
    "euh", "heu", "eu", "hum", "humm", "hm", "hmm", "hmmm", "mm", "mmm", "mmh", "mh", "mhm", "ah", "oh", "ha", "ho", "bah", "ben", "eh", "he",
    "hein", "pff", "pfff", "ouh", "ouf",
];

struct MotEntendu {
    /// Index du « mot » (separe par des espaces) du texte d'origine.
    origine: usize,
    norme: String,
    hesitation: bool,
    echo: bool,
}

/// Les phrases que Jarvis est en train de dire (ou vient de dire) : c'est ce que le micro peut reentendre par les enceintes.
fn texte_echo(ex: &Echange) -> Vec<String> {
    let fin = (ex.lues + 2).min(ex.phrases.len());
    let debut = ex.lues.saturating_sub(2).min(fin);
    ex.phrases[debut..fin].to_vec()
}

/// Decoupe `texte` en mots normalises et marque ceux qui sont des hesitations ou l'echo de `dit` : une suite d'au
/// moins 2 mots qui se retrouve telle quelle dans ce que Jarvis dit, un mot isole colle a un echo, ou une phrase
/// d'au moins 2 mots dont tous les mots sont dans ce que Jarvis dit.
fn analyser(texte: &str, dit: &[String]) -> Vec<MotEntendu> {
    let mut mots: Vec<MotEntendu> = Vec::new();
    for (i, brut) in texte.split_whitespace().enumerate() {
        for n in normaliser(brut).split_whitespace() {
            mots.push(MotEntendu { origine: i, norme: n.to_string(), hesitation: HESITATIONS.contains(&n), echo: false });
        }
    }
    let jarvis: Vec<String> = dit.iter().flat_map(|t| normaliser(t).split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect();
    if jarvis.is_empty() || mots.is_empty() {
        return mots;
    }
    let normes: Vec<String> = mots.iter().map(|m| m.norme.clone()).collect();
    let vu = |i: usize, l: usize| jarvis.windows(l).any(|w| w == &normes[i..i + l]);
    for i in 0..mots.len() {
        // la plus longue suite commençant en i qui est dans le texte de Jarvis
        let mut l = 0;
        while i + l < mots.len() && vu(i, l + 1) {
            l += 1;
        }
        if l >= 2 {
            for m in &mut mots[i..i + l] {
                m.echo = true;
            }
        }
    }
    let connu = |m: &MotEntendu| jarvis.contains(&m.norme);
    for i in 0..mots.len() {
        let colle = (i > 0 && mots[i - 1].echo) || mots.get(i + 1).is_some_and(|m| m.echo);
        if !mots[i].echo && colle && connu(&mots[i]) {
            mots[i].echo = true;
        }
    }
    if mots.len() >= 2 && mots.iter().all(|m| m.echo || m.hesitation || connu(m)) {
        for m in &mut mots {
            m.echo = true;
        }
    }
    mots
}

/// Le nombre de VRAIS mots entendus : ni hesitation (« euh », « hum »…), ni echo de la voix de Jarvis.
fn mots_reels(texte: &str, dit: &[String]) -> usize {
    analyser(texte, dit).iter().filter(|m| !m.hesitation && !m.echo).count()
}

/// Le texte sans les mots qui sont l'echo de Jarvis (les hesitations restent : c'est ce que tu as dit).
fn sans_echo(texte: &str, dit: &[String]) -> String {
    let mots = analyser(texte, dit);
    texte
        .split_whitespace()
        .enumerate()
        .filter(|(i, _)| {
            let siens: Vec<&MotEntendu> = mots.iter().filter(|m| m.origine == *i).collect();
            siens.is_empty() || !siens.iter().all(|m| m.echo)
        })
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Mots d'une phrase sans les hesitations.
fn mots_utiles(texte: &str) -> usize {
    normaliser(texte).split_whitespace().filter(|m| !HESITATIONS.contains(m)).count()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Geste {
    Rien,
    Baisser,
    Couper,
    Stop,
    Remonter,
}

/// Que faire d'une transcription partielle : `reels` vrais mots, `stop` = mot d'arret (hors echo), `baisse` = la voix
/// est deja baissee, `baisser_actif` = micro.baisser_le_son, `seuil` = micro.mots_pour_couper.
fn geste_partiel(reels: usize, stop: bool, baisse: bool, baisser_actif: bool, seuil: usize) -> Geste {
    if stop {
        Geste::Stop
    } else if reels >= seuil.max(1) {
        Geste::Couper
    } else if reels >= 1 && baisser_actif && !baisse {
        Geste::Baisser
    } else {
        Geste::Rien
    }
}

/// Que faire quand l'enonce est fini sans avoir coupe en route : la transcription complete a `reels` vrais mots. Au
/// casque (pas d'echo) un seul vrai mot suffit ; sinon `seuil`. Rien de tout ca : on remet le volume si on l'a baisse.
fn geste_final(reels: usize, stop: bool, casque: bool, baisse: bool, seuil: usize) -> Geste {
    if stop {
        Geste::Stop
    } else if reels >= seuil.max(1) || (casque && reels >= 1) {
        Geste::Couper
    } else if baisse {
        Geste::Remonter
    } else {
        Geste::Rien
    }
}

/// Nombre de phrases a compter comme dites : les `lues`, plus celle qui est en train d'etre dite.
fn nb_dites(nb_phrases: usize, lues: usize, parle_maintenant: bool) -> usize {
    (if parle_maintenant { lues + 1 } else { lues }).min(nb_phrases)
}

/// Le texte a redire si tu acceptes la reprise : la phrase en cours au moment de la coupure, depuis son debut
/// (`depuis`), puis toutes les phrases suivantes deja recues, y compris celles arrivees depuis la coupure (`apres`).
fn reprise_depuis(phrases: &[String], depuis: usize, apres: &[String]) -> String {
    phrases[depuis.min(phrases.len())..]
        .iter()
        .chain(apres)
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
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

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn les_hesitations_ne_sont_pas_de_vrais_mots() {
        let rien = v(&[]);
        assert_eq!(mots_reels("euh", &rien), 0);
        assert_eq!(mots_reels("Euh... hum", &rien), 0);
        assert_eq!(mots_reels("hmm mmh ah oh bah ben", &rien), 0);
        assert_eq!(mots_reels("euh attends", &rien), 1);
        assert_eq!(mots_reels("ben non attends", &rien), 2);
        assert_eq!(mots_reels("Non, attends un peu !", &rien), 4);
        assert_eq!(mots_reels("", &rien), 0);
        assert_eq!(mots_utiles("euh attends"), 1);
    }

    #[test]
    fn l_echo_de_jarvis_ne_compte_pas() {
        let dit = v(&["Voici la météo de demain à Paris.", "Il fera beau avec quinze degrés."]);
        // ce que le micro reentend par les enceintes
        assert_eq!(mots_reels("voici la météo de demain", &dit), 0);
        assert_eq!(mots_reels("la météo de demain à Paris il fera beau", &dit), 0);
        // une erreur de transcription au milieu de l'echo : le mot isole colle a l'echo reste de l'echo
        assert_eq!(mots_reels("voici la météo demain", &dit), 0);
        // l'utilisateur parle vraiment (meme melange a l'echo)
        assert_eq!(mots_reels("non attends", &dit), 2);
        assert_eq!(mots_reels("attends voici la météo de demain", &dit), 1);
        assert_eq!(mots_reels("c'est quoi la température ressentie", &dit), 5); // « la » est dans le texte de Jarvis mais isole : reste un vrai mot
        // sans echo : pas de texte de Jarvis, tout compte
        assert_eq!(mots_reels("voici la météo", &v(&[])), 3);
    }

    #[test]
    fn le_texte_final_est_debarrasse_de_l_echo() {
        let dit = v(&["Voici la météo de demain à Paris."]);
        assert_eq!(sans_echo("voici la météo de demain non attends", &dit), "non attends");
        assert_eq!(sans_echo("Euh non attends", &dit), "Euh non attends");
        assert_eq!(sans_echo("la météo de demain", &dit), "");
        assert_eq!(sans_echo("Non, attends !", &v(&[])), "Non, attends !");
    }

    #[test]
    fn baisser_couper_ou_remonter_le_son() {
        use Geste::*;
        // partiel : (reels, stop, deja baisse, baisser_le_son, seuil)
        assert_eq!(geste_partiel(0, false, false, true, 2), Rien);
        assert_eq!(geste_partiel(1, false, false, true, 2), Baisser);
        assert_eq!(geste_partiel(1, false, true, true, 2), Rien); // deja baisse
        assert_eq!(geste_partiel(1, false, false, false, 2), Rien); // micro.baisser_le_son = false
        assert_eq!(geste_partiel(2, false, false, true, 2), Couper);
        assert_eq!(geste_partiel(2, false, true, false, 2), Couper);
        assert_eq!(geste_partiel(1, false, false, true, 1), Couper); // seuil reglable
        assert_eq!(geste_partiel(5, false, false, true, 6), Baisser);
        assert_eq!(geste_partiel(0, true, false, true, 2), Stop); // un mot d'arret coupe des 1 mot
        assert_eq!(geste_partiel(1, true, true, true, 3), Stop);
        // fin de l'enonce sans coupure : bruit -> on remonte le son ; assez de mots -> on coupe
        assert_eq!(geste_final(0, false, false, true, 2), Remonter);
        assert_eq!(geste_final(0, false, false, false, 2), Rien);
        assert_eq!(geste_final(1, false, false, true, 2), Remonter); // un seul mot aux enceintes : pas assez
        assert_eq!(geste_final(1, false, true, true, 2), Couper); // au casque, un mot suffit
        assert_eq!(geste_final(3, false, false, true, 2), Couper);
        assert_eq!(geste_final(0, true, false, true, 2), Stop);
    }

    #[test]
    fn phrases_dites_et_reprise() {
        let phrases = v(&["Il était une fois un roi.", "Il avait trois filles.", "La plus jeune était sage."]);
        // en train de dire la 2e phrase (une lue) : elle compte comme dite
        assert_eq!(nb_dites(3, 1, true), 2);
        // entre deux phrases : seules les lues comptent
        assert_eq!(nb_dites(3, 1, false), 1);
        assert_eq!(nb_dites(3, 3, true), 3);
        assert_eq!(nb_dites(0, 0, false), 0);
        // la phrase en cours depuis son debut + les suivantes deja recues, y compris en silence apres la coupure
        let apres = v(&["Un jour, un dragon arriva.", "  "]);
        assert_eq!(reprise_depuis(&phrases, 1, &apres), "Il avait trois filles. La plus jeune était sage. Un jour, un dragon arriva.");
        assert_eq!(reprise_depuis(&phrases, 0, &[]), "Il était une fois un roi. Il avait trois filles. La plus jeune était sage.");
        // tout etait dit : seul ce qui est arrive depuis compte
        assert_eq!(reprise_depuis(&phrases, 3, &apres), "Un jour, un dragon arriva.");
        assert_eq!(reprise_depuis(&phrases, 9, &[]), "");
    }
}

#[cfg(test)]
#[path = "orchestre_tests.rs"]
mod bout_en_bout;
