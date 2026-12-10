//! L'orchestre de bout en bout, sans micro ni haut-parleur : de fausses oreilles et une fausse bouche (qui notent
//! ce qu'on leur demande) et un faux cerveau HTTP (qui note ce qu'on lui envoie et rend un flux NDJSON lent).
//! Les evenements du micro (DebutParole, Partiel, Transcription…) sont envoyes a la main, comme le ferait voix-ecoute.

use super::*;
use crate::moteurs::{Bouche, Oreilles, ParamsBouche};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::AtomicUsize;

const P1: &str = "Il était une fois un vieux roi très sage qui vivait dans un grand château.";
const P2: &str = "Il avait trois filles.";
const P3: &str = "La plus jeune était la plus sage.";

#[derive(Default)]
struct Notes(Mutex<Vec<String>>);
impl Notes {
    fn noter(&self, s: String) {
        self.0.lock().unwrap().push(s);
    }
    fn tout(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn nb(&self, debut: &str) -> usize {
        self.tout().iter().filter(|s| s.starts_with(debut)).count()
    }
}

struct FausseBouche {
    notes: Arc<Notes>,
    en_cours: AtomicUsize,
}
impl Bouche for FausseBouche {
    fn dire(&self, texte: &str) {
        self.en_cours.fetch_add(1, Ordering::SeqCst);
        self.notes.noter(format!("dire:{texte}"));
    }
    fn stop(&self) {
        self.en_cours.store(0, Ordering::SeqCst);
        self.notes.noter("stop".into());
    }
    fn parle(&self) -> bool {
        self.en_cours.load(Ordering::SeqCst) > 0 // la voix « parle » tant que le test ne la coupe pas
    }
    fn ding(&self) {}
    fn volume_relatif(&self, f: f32) {
        self.notes.noter(format!("volume:{f}"));
    }
    fn reconfigurer(&self, _: &ParamsBouche) -> Result<(), String> {
        Ok(())
    }
    fn voix_disponibles(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

struct FausseOreille;
impl Oreilles for FausseOreille {
    fn ecouter_maintenant(&self) {}
    fn annuler(&self) {}
    fn micro_actif(&self, _: bool) {}
    fn jarvis_parle(&self, _: bool) {}
    fn transcrire_wav(&self, _: &Path) -> Result<String, String> {
        Err("non".into())
    }
    fn liste_micros(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Le faux cerveau : la 1re demande recoit `flux` (delai en ms avant chaque ligne), les suivantes une phrase courte.
fn faux_cerveau(listener: TcpListener, flux: Vec<(u64, Value)>, requetes: Arc<Mutex<Vec<Value>>>) {
    std::thread::spawn(move || {
        let compteur = Arc::new(AtomicUsize::new(0));
        for conn in listener.incoming().flatten() {
            let (flux, requetes) = (flux.clone(), requetes.clone());
            let compteur = compteur.clone();
            let mut conn = conn;
            std::thread::spawn(move || {
                let mut lecteur = BufReader::new(conn.try_clone().unwrap());
                let mut premiere = String::new();
                lecteur.read_line(&mut premiere).unwrap_or(0);
                let mut longueur = 0usize;
                loop {
                    let mut h = String::new();
                    if lecteur.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                        longueur = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut corps = vec![0u8; longueur];
                let _ = lecteur.read_exact(&mut corps);
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                if !premiere.contains("/cerveau") {
                    return;
                }
                let numero = compteur.fetch_add(1, Ordering::SeqCst);
                requetes.lock().unwrap().push(serde_json::from_slice(&corps).unwrap_or(Value::Null));
                let lignes = if numero == 0 {
                    flux
                } else {
                    vec![(0, json!({"phrase": "Demain il fera beau."})), (0, json!({"fin": true, "reponse": "Demain il fera beau.", "reste": "", "suivi": false}))]
                };
                for (delai, l) in lignes {
                    std::thread::sleep(Duration::from_millis(delai));
                    if conn.write_all(format!("{l}\n").as_bytes()).is_err() {
                        return; // annule par Jarvis
                    }
                }
            });
        }
    });
}

struct Banc {
    tx: Sender<Msg>,
    notes: Arc<Notes>,
    requetes: Arc<Mutex<Vec<Value>>>,
}

impl Banc {
    fn demarrer(flux: Vec<(u64, Value)>) -> Banc {
        Banc::demarrer_avec(flux, "")
    }

    /// `micro_en_plus` : lignes ajoutees a la section [micro] de la config du banc.
    fn demarrer_avec(flux: Vec<(u64, Value)>, micro_en_plus: &str) -> Banc {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requetes = Arc::new(Mutex::new(Vec::new()));
        faux_cerveau(listener, flux, requetes.clone());
        let dossier = std::env::temp_dir().join(format!("jarvis-voix-banc-{port}"));
        let _ = std::fs::create_dir_all(&dossier);
        std::fs::write(
            dossier.join("config.toml"),
            format!("[general]\nphrase_demarrage = \"\"\nlancer_givre = false\n[givre]\nurl = \"http://127.0.0.1:{port}\"\n[conversation]\nmode_casque = false\n[micro]\nconversation = 0\nconversation_continue = false\n{micro_en_plus}\n"),
        )
        .unwrap();
        let cfg = Config::charger(&dossier, None);
        let (tx, rx) = canal();
        let notes = Arc::new(Notes::default());
        let secours = Arc::new(crate::secours::Secours::new(cfg.clone(), "jeton-test".into()));
        let partage = Partage { etat: Arc::new(Mutex::new(("repos".into(), String::new()))), micro: Arc::new(AtomicBool::new(true)), voix: Mutex::new(String::new()) };
        let hote = Arc::new(crate::moteur::HoteVoix {
            tx: tx.clone(),
            micro: partage.micro.clone(),
            etat: partage.etat.clone(),
            selection: Mutex::new(None),
            sortie: std::sync::atomic::AtomicI32::new(0),
        });
        let pont = Arc::new(jarvis_registre::Pont::new());
        let registre = Arc::new(jarvis_registre::Registre::new(jarvis_registre::Ctx::pour_tests()));
        let moteur = Arc::new(crate::moteur::Moteur { cfg: cfg.clone(), registre, pont, secours: secours.clone(), hote, jeton: "jeton-test".into() });
        let ctx = Arc::new(Contexte {
            partage,
            barre: Barre::demarrer(port),
            cerveau: Cerveau::new(cfg.clone(), secours),
            moteur,
            oreilles: Mutex::new(Arc::new(FausseOreille)),
            bouche: Arc::new(FausseBouche { notes: notes.clone(), en_cours: AtomicUsize::new(0) }),
            tx: tx.clone(),
            cfg,
        });
        std::thread::spawn(move || Jarvis::new(ctx, rx).lancer());
        Banc { tx, notes, requetes }
    }

    fn envoyer(&self, m: Msg) {
        self.tx.send(m).unwrap();
        std::thread::sleep(Duration::from_millis(60)); // laisse l'orchestre traiter avant l'evenement suivant
    }
    fn ecoute(&self, e: Evt) {
        self.envoyer(Msg::Ecoute(e));
    }
    fn partiel(&self, t: &str) {
        self.ecoute(Evt::Partiel(t.into()));
    }
    fn requetes(&self) -> Vec<Value> {
        self.requetes.lock().unwrap().clone()
    }

    /// Pose une question ; rend la main quand Jarvis a commence a dire sa reponse (2 phrases envoyees a la voix).
    fn jarvis_parle(&self) {
        let (rtx, _rrx) = channel();
        self.envoyer(Msg::Demande { texte: "raconte moi une histoire".into(), reponse: rtx });
        assert!(attendre(|| self.notes.nb("dire:") >= 2), "Jarvis n'a pas parle : {:?}", self.notes.tout());
        self.envoyer(Msg::Parole(EvtParole::Debut)); // la voix joue la 1re phrase
    }
}

fn attendre(mut f: impl FnMut() -> bool) -> bool {
    for _ in 0..250 {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn flux_histoire(delai_p3: u64) -> Vec<(u64, Value)> {
    vec![
        (0, json!({"phrase": P1})),
        (0, json!({"phrase": P2})),
        (delai_p3, json!({"phrase": P3})),
        (50, json!({"fin": true, "reponse": format!("{P1} {P2} {P3}"), "reste": "", "suivi": false})),
    ]
}

#[test]
fn coupure_normale_par_deux_mots() {
    let b = Banc::demarrer(flux_histoire(900));
    b.jarvis_parle();
    b.ecoute(Evt::DebutParole);
    b.partiel("euh");
    assert_eq!(b.notes.nb("volume:"), 0, "« euh » n'est pas un mot");
    b.partiel("attends");
    assert!(b.notes.tout().contains(&"volume:0.3".to_string()), "pas de baisse au 1er mot reel");
    assert_eq!(b.notes.nb("stop"), 0);
    b.partiel("attends c'est");
    assert!(attendre(|| b.notes.nb("stop") == 1), "pas d'arret au 2e mot");
    let notes = b.notes.tout();
    assert_eq!(notes.last().map(String::as_str), Some("volume:1"), "volume pas remis : {notes:?}");
    // il continue d'ecouter : fin de parole, puis la phrase complete (apres que le cerveau a fini en silence)
    b.ecoute(Evt::FinParole);
    assert_eq!(b.requetes().len(), 1, "la reponse coupee ne doit pas etre redemandee avant la transcription");
    std::thread::sleep(Duration::from_millis(1300));
    let phrase = "attends c'est quoi la météo demain";
    b.ecoute(Evt::Transcription { texte: phrase.into(), audio_ms: 2000, calcul_ms: 100 });
    assert!(attendre(|| b.requetes().len() == 2), "la phrase n'est pas partie au cerveau");
    let r = &b.requetes()[1];
    assert_eq!(r["texte"], phrase);
    assert_eq!(r["question_coupee"], "raconte moi une histoire");
    assert_eq!(r["coupe"], P1);
    assert_eq!(r["pas_dit"], format!("{P2} {P3}"));
    assert_eq!(r["reprise_depuis"], format!("{P1} {P2} {P3}"), "la reprise commence au debut de la phrase coupee");
    assert_eq!(r["pas_dit_complet"], true);
    assert_eq!(b.requetes()[0].get("reprise_depuis"), None, "pas de champ de reprise sans coupure");
}

#[test]
fn bruit_il_continue_et_remet_le_volume() {
    let b = Banc::demarrer(flux_histoire(0));
    b.jarvis_parle();
    b.ecoute(Evt::DebutParole);
    b.partiel("hum");
    b.partiel("mmh ah");
    assert_eq!(b.notes.nb("volume:"), 0);
    b.partiel("tiens"); // un seul mot reel : il baisse, sans se couper
    assert!(b.notes.tout().contains(&"volume:0.3".to_string()));
    b.ecoute(Evt::FinParole);
    b.ecoute(Evt::Transcription { texte: "tiens".into(), audio_ms: 600, calcul_ms: 50 });
    assert_eq!(b.notes.tout().last().map(String::as_str), Some("volume:1"));
    // un bruit pur : pas de transcription du tout
    b.ecoute(Evt::DebutParole);
    b.partiel("tiens");
    b.ecoute(Evt::FinParole);
    b.ecoute(Evt::RienEntendu);
    assert_eq!(b.notes.tout().last().map(String::as_str), Some("volume:1"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(b.notes.nb("stop"), 0, "il ne doit jamais s'arreter : {:?}", b.notes.tout());
    assert_eq!(b.requetes().len(), 1);
}

#[test]
fn l_echo_de_sa_propre_voix_ne_baisse_ni_ne_coupe() {
    let b = Banc::demarrer(flux_histoire(0));
    b.jarvis_parle();
    b.ecoute(Evt::DebutParole);
    b.partiel("une fois un vieux roi");
    b.partiel("une fois un vieux roi très sage qui vivait");
    b.partiel("Il avait trois filles");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(b.notes.nb("volume:"), 0, "{:?}", b.notes.tout());
    assert_eq!(b.notes.nb("stop"), 0);
    assert_eq!(b.requetes().len(), 1);
}

#[test]
fn mot_d_arret_coupe_tout_de_suite_sans_reprise() {
    let b = Banc::demarrer(flux_histoire(900));
    b.jarvis_parle();
    b.ecoute(Evt::DebutParole);
    b.partiel("stop");
    assert!(attendre(|| b.notes.nb("stop") == 1), "pas d'arret : {:?}", b.notes.tout());
    b.ecoute(Evt::FinParole);
    b.ecoute(Evt::Transcription { texte: "stop".into(), audio_ms: 700, calcul_ms: 50 });
    std::thread::sleep(Duration::from_millis(1300));
    let r = b.requetes();
    assert_eq!(r.len(), 1, "aucune nouvelle demande apres « stop »");
    assert!(r[0].get("reprise_depuis").is_none() && r[0].get("question_coupee").is_none() && r[0].get("pas_dit_complet").is_none());
}

#[test]
fn sans_interrompre_ni_couper_en_parlant_rien_ne_change() {
    for reglage in ["interrompre = false\ncouper_en_parlant = false"] {
        let b = Banc::demarrer_avec(flux_histoire(300), reglage);
        b.jarvis_parle();
        b.ecoute(Evt::DebutParole);
        b.partiel("attends c'est quoi");
        b.partiel("attends c'est quoi la météo");
        b.ecoute(Evt::FinParole);
        b.ecoute(Evt::Transcription { texte: "attends c'est quoi la météo".into(), audio_ms: 2000, calcul_ms: 100 });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(b.notes.nb("volume:"), 0, "{reglage} : le volume ne doit pas bouger : {:?}", b.notes.tout());
        assert_eq!(b.notes.nb("stop"), 0, "{reglage} : il ne doit pas se couper : {:?}", b.notes.tout());
        assert_eq!(b.requetes().len(), 1, "{reglage}");
    }
}

#[test]
fn couper_en_parlant_sans_interrompre_hey_jarvis_ne_coupe_pas() {
    let b = Banc::demarrer_avec(flux_histoire(900), "interrompre = false\ncouper_en_parlant = true");
    b.jarvis_parle();
    b.ecoute(Evt::MotCle(0.99));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(b.notes.nb("stop"), 0, "« Hey Jarvis » ne doit pas couper : {:?}", b.notes.tout());
    b.ecoute(Evt::DebutParole);
    b.partiel("attends");
    b.partiel("attends c'est");
    assert!(attendre(|| b.notes.nb("stop") == 1), "ta phrase par-dessus doit couper : {:?}", b.notes.tout());
}

#[test]
fn interrompre_sans_couper_en_parlant_seul_hey_jarvis_coupe() {
    let b = Banc::demarrer_avec(flux_histoire(900), "interrompre = true\ncouper_en_parlant = false");
    b.jarvis_parle();
    b.ecoute(Evt::DebutParole);
    b.partiel("attends");
    b.partiel("attends c'est");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(b.notes.nb("stop"), 0, "une phrase par-dessus ne doit pas couper : {:?}", b.notes.tout());
    assert_eq!(b.notes.nb("volume:"), 0, "{:?}", b.notes.tout());
    b.ecoute(Evt::MotCle(0.99));
    assert!(attendre(|| b.notes.nb("stop") == 1), "« Hey Jarvis » doit couper : {:?}", b.notes.tout());
}
