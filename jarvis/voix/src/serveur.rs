//! L'API locale de Jarvis (127.0.0.1:47801) : tout core/serveur.py, servi par JarvisVoix.
//!
//!   GET /, GET /etat, POST /demander /ecouter /micro /oublier /dire /quitter /redemarrer /couper-voix,
//!   GET|POST /voix, POST /selection, GET|POST /api/{nom}, POST /cerveau/{quoi}, GET /extension (WebSocket) ;
//!   en plus (JarvisVoix) : GET /micros, POST /micro-appareil, POST /injecter ;
//!   internes (jeton X-Jarvis-Jeton, pour le Python de secours) : GET|POST /interne/extension, GET /interne/selection.
//!
//! Memes filtres Host/Origin que le Python : une page web ne peut pas piloter Jarvis. Et le jeton X-Jarvis-Jeton (registre/src/jeton.rs) est exige : 401 sinon. Corps limite a 256 Ko.
//! Serveur maison (un fil par connexion, « Connection: close ») : il faut le TcpStream pour le WebSocket.

use crate::cerveau::Annulable;
use crate::moteur::{SORTIE_COUPER_VOIX, SORTIE_REDEMARRER};
use crate::moteurs::{CATALOGUE, voix_du_catalogue};
use crate::orchestre::{Contexte, Msg};
use crate::{avert, info};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const MAX_CORPS: usize = 256 * 1024;
const MAX_ENTETE: usize = 32 * 1024;

type Rep = (u16, Value);

fn texte_statut(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn repondre(s: &mut TcpStream, code: u16, v: &Value) {
    let corps = v.to_string();
    let tete = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        texte_statut(code),
        corps.len()
    );
    let _ = s.write_all(tete.as_bytes()).and_then(|_| s.write_all(corps.as_bytes()));
    let _ = s.flush();
}

struct Requete {
    methode: String,
    chemin: String,
    requete: String,
    entetes: Vec<(String, String)>,
    corps: Vec<u8>,
}

impl Requete {
    fn entete(&self, nom: &str) -> Option<&str> {
        self.entetes.iter().find(|(k, _)| k == nom).map(|(_, v)| v.as_str())
    }
}

/// Lit la requete (entete + corps). Err(code) = a refuser avec ce code.
fn lire(s: &mut TcpStream) -> Result<Requete, u16> {
    let mut tampon = Vec::new();
    let mut bloc = [0u8; 4096];
    let fin = loop {
        if let Some(p) = tampon.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if tampon.len() > MAX_ENTETE {
            return Err(400);
        }
        match s.read(&mut bloc) {
            Ok(0) | Err(_) => return Err(400),
            Ok(n) => tampon.extend_from_slice(&bloc[..n]),
        }
    };
    let tete = String::from_utf8_lossy(&tampon[..fin]).to_string();
    let mut lignes = tete.split("\r\n");
    let premiere = lignes.next().unwrap_or("");
    let mut mots = premiere.split_whitespace();
    let (methode, cible) = (mots.next().unwrap_or("").to_string(), mots.next().unwrap_or("/"));
    let (chemin, requete) = cible.split_once('?').unwrap_or((cible, ""));
    let entetes: Vec<(String, String)> = lignes.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
    let longueur = entetes.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
    if longueur > MAX_CORPS {
        return Err(413);
    }
    let mut corps = tampon[fin + 4..].to_vec();
    while corps.len() < longueur {
        match s.read(&mut bloc) {
            Ok(0) | Err(_) => break,
            Ok(n) => corps.extend_from_slice(&bloc[..n]),
        }
    }
    corps.truncate(longueur);
    Ok(Requete { methode, chemin: chemin.to_string(), requete: requete.to_string(), entetes, corps })
}

/// Origin present et pas de l'extension Chrome : refuse. Host autre que localhost : refuse (anti DNS-rebinding).
fn refus(r: &Requete) -> Option<&'static str> {
    if let Some(o) = r.entete("origin") {
        if !o.is_empty() && !o.starts_with("chrome-extension://") {
            return Some("requêtes venant d'une page web refusées");
        }
    }
    let hote = r.entete("host").unwrap_or("");
    let hote = hote.rsplit_once(':').map(|(h, _)| h).unwrap_or(hote).to_lowercase();
    if !["127.0.0.1", "localhost", "[::1]"].contains(&hote.as_str()) {
        return Some("hôte refusé");
    }
    None
}

pub fn demarrer(ctx: Arc<Contexte>, port: u16) -> Result<(), String> {
    // le jeton des API locales existe des le demarrage (sa valeur n'est jamais journalisee)
    jarvis_registre::jeton::lire_ou_creer().map_err(|e| format!("jeton des API locales : {e}"))?;
    let ecoute = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port} indisponible : {e}"))?;
    info!("API locale : http://127.0.0.1:{port}");
    std::thread::spawn(move || {
        for flux in ecoute.incoming().flatten() {
            let ctx = ctx.clone();
            std::thread::spawn(move || connexion(ctx, flux));
        }
    });
    Ok(())
}

fn connexion(ctx: Arc<Contexte>, mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let r = match lire(&mut s) {
        Ok(r) => r,
        Err(code) => return repondre(&mut s, code, &json!({"ok": false, "erreur": if code == 413 { "corps trop gros" } else { "requête invalide" }})),
    };
    if let Some(motif) = refus(&r) {
        return repondre(&mut s, 403, &json!({"ok": false, "erreur": motif}));
    }
    // le jeton (en-tete X-Jarvis-Jeton) est exige partout, sauf : /extension (un navigateur ne peut pas mettre d'en-tete ; reserve
    // a l'Origin chrome-extension://) et /interne/* (qui a son propre jeton, plus bas)
    let publique = (r.methode == "GET" && r.chemin == "/extension") || r.chemin.starts_with("/interne/");
    if !publique && !jarvis_registre::jeton::verifier(r.entete("x-jarvis-jeton")) {
        return repondre(&mut s, 401, &json!({"ok": false, "erreur": "jeton manquant ou invalide"}));
    }
    if r.methode == "GET" && r.chemin == "/extension" {
        // le WebSocket de l'extension Chrome : reserve a l'extension
        if !r.entete("origin").unwrap_or("").starts_with("chrome-extension://") {
            return repondre(&mut s, 403, &json!({"ok": false, "erreur": "réservé à l'extension Chrome"}));
        }
        let Some(cle) = r.entete("sec-websocket-key").map(str::to_string) else {
            return repondre(&mut s, 400, &json!({"ok": false, "erreur": "WebSocket attendu"}));
        };
        let _ = s.set_read_timeout(None);
        return crate::extension::servir(s, &cle, ctx.moteur.clone());
    }
    let d: Value = serde_json::from_slice(&r.corps).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let (code, v) = gerer(&ctx, &r, &d);
    repondre(&mut s, code, &v);
}

fn gerer(ctx: &Arc<Contexte>, r: &Requete, d: &Value) -> Rep {
    let moteur = &ctx.moteur;
    let (methode, chemin) = (r.methode.as_str(), r.chemin.as_str());
    if let Some(nom) = chemin.strip_prefix("/api/").filter(|_| methode == "GET" || methode == "POST") {
        return moteur.api(nom, methode, &r.requete, d);
    }
    if let Some(quoi) = chemin.strip_prefix("/cerveau/").filter(|q| methode == "POST" || (methode == "GET" && *q == "outils")) {
        return moteur.cerveau(quoi, d);
    }
    if chemin.starts_with("/interne/") {
        if r.entete("x-jarvis-jeton") != Some(moteur.jeton.as_str()) {
            return (403, json!({"ok": false, "erreur": "réservé au Python de secours"}));
        }
        return match (methode, chemin) {
            ("GET", "/interne/extension") => (200, json!({"ok": true, "connecte": moteur.pont.connecte()})),
            ("POST", "/interne/extension") => {
                let delai = d["delai"].as_f64().unwrap_or(10.0).clamp(0.1, 120.0);
                let rep = moteur.pont.commande(d["donnees"].clone(), Duration::from_secs_f64(delai));
                (200, json!({"ok": true, "reponse": rep}))
            }
            ("GET", "/interne/selection") => (200, json!({"ok": true, "selection": moteur.hote.selection.lock().unwrap().clone()})),
            _ => (404, json!({"ok": false, "erreur": "route inconnue"})),
        };
    }
    match (methode, chemin) {
        ("GET", "/") => (200, json!({"ok": true, "nom": "Jarvis", "routes": [
            "GET /etat", "POST /demander", "POST /ecouter", "POST /micro", "POST /oublier", "POST /dire",
            "POST /quitter", "GET /extension (WebSocket)"]})),
        ("GET", "/etat") => {
            let (etat, texte) = ctx.partage.etat.lock().unwrap().clone();
            (200, json!({"ok": true, "nom": "Jarvis", "etat": etat, "micro": ctx.partage.micro.load(Ordering::SeqCst),
                "texte": texte, "extension": moteur.pont.connecte()}))
        }
        ("POST", "/ecouter") => {
            let _ = ctx.tx.send(Msg::EcouterMaintenant);
            (200, json!({"ok": true}))
        }
        ("POST", "/micro") => {
            let actif = d.get("actif").map(|v| v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0 || v.as_str().is_some_and(|s| !s.is_empty())))
                .unwrap_or_else(|| !ctx.partage.micro.load(Ordering::SeqCst));
            ctx.partage.micro.store(actif, Ordering::SeqCst); // tout de suite, avant que le worker ne traite le message
            let _ = ctx.tx.send(Msg::Micro(actif));
            (200, json!({"ok": true, "micro": actif}))
        }
        ("POST", "/oublier") => {
            moteur.oublier();
            (200, json!({"ok": true}))
        }
        ("POST", "/dire") => {
            let _ = ctx.tx.send(Msg::Dire(d["texte"].as_str().unwrap_or("").trim().to_string()));
            (200, json!({"ok": true}))
        }
        ("POST", "/demander") => demander(ctx, d),
        ("POST", "/selection") => {
            // l'ile dit ce que tu regardes (ex : un mail) : « fais-moi un resume » parlera de ca
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|x| x.as_secs_f64()).unwrap_or(0.0);
            *moteur.hote.selection.lock().unwrap() = d.get("type").filter(|v| !v.is_null() && v.as_str() != Some("")).map(|_| {
                let mut s = d.clone();
                s["t"] = json!(t);
                s
            });
            (200, json!({"ok": true}))
        }
        ("GET", "/voix") => (200, json!({"ok": true, "actuelle": ctx.partage.voix.lock().unwrap().clone(),
            "voix": CATALOGUE.iter().map(|v| json!({"nom": v.0, "titre": v.3})).collect::<Vec<_>>()})),
        ("POST", "/voix") => {
            let nom = d["nom"].as_str().unwrap_or("").to_string();
            if voix_du_catalogue(&nom).is_none() {
                return (400, json!({"ok": false, "erreur": format!("voix inconnue : {nom}")}));
            }
            match ctx.bouche.reconfigurer(&ctx.cfg.params_bouche(&nom)) {
                Ok(()) => {
                    *ctx.partage.voix.lock().unwrap() = nom.clone();
                    if d["annoncer"].as_bool().unwrap_or(false) {
                        let _ = ctx.tx.send(Msg::Dire("Voici ma nouvelle voix. Elle te plaît ?".into()));
                    }
                    (200, json!({"ok": true, "voix": nom}))
                }
                Err(e) => (500, json!({"ok": false, "erreur": e})),
            }
        }
        ("GET", "/micros") => {
            let mut micros = vec![json!({"valeur": "", "titre": "Celui de Windows"})];
            micros.extend(ctx.oreilles().liste_micros().into_iter().map(|m| json!({"valeur": m, "titre": m})));
            (200, json!({"ok": true, "micros": micros}))
        }
        ("POST", "/injecter") => {
            // test sans micro : un WAV passe dans le pipeline comme s'il venait du micro
            match ctx.oreilles().injecter_wav(std::path::Path::new(d["chemin"].as_str().unwrap_or(""))) {
                Ok(()) => (200, json!({"ok": true})),
                Err(e) => (500, json!({"ok": false, "erreur": e})),
            }
        }
        ("POST", "/micro-appareil") => {
            let nom = d["nom"].as_str().unwrap_or("").to_string();
            match crate::ouvrir_oreilles(&ctx.cfg, Some(&nom), ctx.tx.clone()) {
                Ok(nouvelles) => {
                    nouvelles.micro_actif(ctx.partage.micro.load(Ordering::SeqCst));
                    *ctx.oreilles.lock().unwrap() = nouvelles;
                    info!("Micro changé : « {nom} »");
                    (200, json!({"ok": true}))
                }
                Err(e) => (500, json!({"ok": false, "erreur": e})),
            }
        }
        ("POST", "/couper-voix") => {
            // « Couper l'IA » : la barre reste, Jarvis.exe se termine (code 4), le Python de secours part avec nous
            arreter_apres(ctx, SORTIE_COUPER_VOIX);
            (200, json!({"ok": true}))
        }
        ("POST", "/redemarrer") => {
            arreter_apres(ctx, SORTIE_REDEMARRER);
            (200, json!({"ok": true}))
        }
        ("POST", "/quitter") => {
            arreter_apres(ctx, crate::moteur::SORTIE_QUITTER);
            (200, json!({"ok": true}))
        }
        _ => {
            avert!("route inconnue : {} {}", methode, chemin);
            (404, json!({"ok": false, "erreur": "route inconnue"}))
        }
    }
}

/// Arrete JarvisVoix avec ce code de sortie, un instant apres (le temps que la reponse parte).
fn arreter_apres(ctx: &Arc<Contexte>, code: i32) {
    let hote = ctx.moteur.hote.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        hote.arreter(code);
    });
}

fn demander(ctx: &Arc<Contexte>, d: &Value) -> Rep {
    let texte = d["texte"].as_str().unwrap_or("").trim().to_string();
    if texte.is_empty() {
        return (400, json!({"ok": false, "erreur": "« texte » manquant"}));
    }
    let source = d["source"].as_str().unwrap_or("ile").to_string();
    if source == "voix" {
        // la meme orchestration que la voix, sans transcription : il reflechit, puis il le dit
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = ctx.tx.send(Msg::Demande { texte, reponse: tx });
        return match rx.recv_timeout(Duration::from_secs(420)) {
            Ok(rep) => (200, json!({"ok": true, "reponse": rep.texte, "attend_confirmation": rep.suivi})),
            Err(_) => (200, json!({"ok": false, "reponse": "Je n'ai pas de réponse pour l'instant."})),
        };
    }
    let rep = ctx.cerveau.repondre(&texte, &source, "", "", None, &Annulable::default(), &mut |_| {});
    let texte_rep = rep.texte.clone();
    if ctx.cfg.oui("annonces", "lire_reponses_ile") {
        let _ = ctx.tx.send(Msg::Dire(texte_rep.clone()));
    }
    (200, json!({"ok": true, "reponse": texte_rep, "attend_confirmation": rep.suivi}))
}
