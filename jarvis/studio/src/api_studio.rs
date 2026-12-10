//! « API Studio » v1 : le petit serveur HTTP local que la barre de Jarvis (bouton « Agent ») appelle.
//!
//! - n'écoute QUE sur 127.0.0.1, port 47811 (ou le suivant jusqu'à 47820) ;
//! - `api.json` (port, jeton, pid) est écrit dans %APPDATA%\Jarvis\studio au démarrage, supprimé à la fermeture ;
//! - chaque requête porte `X-Studio-Jeton` (401 sinon) ; 403 si un en-tête `Origin` est présent ou si `Host` n'est pas
//!   `127.0.0.1:port` / `localhost:port` ; corps limité à 64 Ko (413) ; aucune en-tête CORS ;
//! - un fil par connexion : `/ecouter/arreter` et `/arreter` répondent pendant qu'un `/ecouter` ou un `/agent` dure.
//!
//! Le serveur ne connaît ni l'agent ni le micro : il parle à deux traits (`Agent`, `Oreille`), injectables dans les tests.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};

pub const PORT_DEBUT: u16 = 47811;
pub const PORT_FIN: u16 = 47820;
pub const TAILLE_MAX_CORPS: usize = 64 * 1024;
const TAILLE_MAX_ENTETES: usize = 16 * 1024;
const CONNEXIONS_MAX: usize = 32;

/// Une étape visible de l'agent (outil utilisé + résumé court).
#[derive(Clone, Debug, PartialEq)]
pub struct Etape {
    pub outil: String,
    pub resume: String,
}

/// Réponse de l'agent à `/agent` ou `/accord`.
#[derive(Clone, Debug, PartialEq)]
pub enum ReponseAgent {
    Fini { texte: String, etapes: Vec<Etape> },
    Accord { id: String, question: String, etapes: Vec<Etape> },
    Occupe,
    Erreur(String),
}

fn etapes_json(e: &[Etape]) -> Value {
    Value::Array(e.iter().map(|x| json!({"outil": x.outil, "resume": x.resume})).collect())
}

impl ReponseAgent {
    pub fn json(&self) -> Value {
        match self {
            ReponseAgent::Fini { texte, etapes } => json!({"ok": true, "texte": texte, "etapes": etapes_json(etapes), "accord": null}),
            ReponseAgent::Accord { id, question, etapes } => {
                json!({"ok": true, "texte": null, "etapes": etapes_json(etapes), "accord": {"id": id, "question": question}})
            }
            ReponseAgent::Occupe => json!({"ok": false, "erreur": "Je suis déjà occupé."}),
            ReponseAgent::Erreur(e) => json!({"ok": false, "erreur": e}),
        }
    }
}

/// L'agent de Studio (la même boucle que le chat).
pub trait Agent: Send + Sync + 'static {
    /// Fait tourner l'agent ; bloque jusqu'à la réponse (ou jusqu'à un accord à donner).
    fn agent(&self, texte: &str, source: &str) -> ReponseAgent;
    /// Répond à une demande d'accord ; la boucle continue.
    fn accord(&self, id: &str, oui: bool) -> ReponseAgent;
    fn arreter(&self);
    fn occupe(&self) -> bool;
}

/// Le micro + la transcription locale.
pub trait Oreille: Send + Sync + 'static {
    /// Enregistre jusqu'au silence (ou `max_secondes`), transcrit, renvoie le texte. Bloque.
    fn ecouter(&self, max_secondes: u32) -> Result<String, String>;
    /// Arrête l'écoute : l'`ecouter` en cours renvoie ce qui a été entendu.
    fn arreter(&self);
    fn ecoute(&self) -> bool;
}

struct Ctx {
    agent: Arc<dyn Agent>,
    oreille: Arc<dyn Oreille>,
    jeton: String,
    port: u16,
    connexions: AtomicUsize,
}

pub struct Serveur {
    pub port: u16,
    pub jeton: String,
    stop: Arc<AtomicBool>,
    fil: Option<JoinHandle<()>>,
}

impl Serveur {
    pub fn arreter(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(f) = self.fil.take() {
            let _ = f.join();
        }
    }
}

impl Drop for Serveur {
    fn drop(&mut self) {
        self.arreter();
    }
}

/// Lie le premier port libre de `ports` sur 127.0.0.1 et lance le fil d'écoute.
pub fn demarrer(agent: Arc<dyn Agent>, oreille: Arc<dyn Oreille>, jeton: String, ports: RangeInclusive<u16>) -> std::io::Result<Serveur> {
    let mut derniere = None;
    let mut ecouteur = None;
    for p in ports {
        match TcpListener::bind(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, p))) {
            Ok(l) => {
                ecouteur = Some(l);
                break;
            }
            Err(e) => derniere = Some(e),
        }
    }
    let ecouteur = ecouteur.ok_or_else(|| derniere.unwrap_or_else(|| std::io::Error::other("aucun port")))?;
    let port = ecouteur.local_addr()?.port();
    ecouteur.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Arc::new(Ctx { agent, oreille, jeton: jeton.clone(), port, connexions: AtomicUsize::new(0) });
    let s2 = stop.clone();
    let fil = std::thread::Builder::new().name("api-studio".into()).spawn(move || {
        while !s2.load(Ordering::SeqCst) {
            match ecouteur.accept() {
                Ok((flux, _)) => {
                    if ctx.connexions.load(Ordering::SeqCst) >= CONNEXIONS_MAX {
                        continue; // trop de connexions : on la laisse tomber
                    }
                    ctx.connexions.fetch_add(1, Ordering::SeqCst);
                    let c = ctx.clone();
                    let _ = std::thread::Builder::new().name("api-studio-conn".into()).spawn(move || {
                        servir(flux, &c);
                        c.connexions.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(15)),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    })?;
    Ok(Serveur { port, jeton, stop, fil: Some(fil) })
}

// ---------------------------------------------------------------------------------------------------- HTTP

struct Requete {
    methode: String,
    chemin: String,
    entetes: Vec<(String, String)>,
    corps: Vec<u8>,
    trop_gros: bool,
}

impl Requete {
    fn entete(&self, nom: &str) -> Option<&str> {
        self.entetes.iter().find(|(n, _)| n == nom).map(|(_, v)| v.as_str())
    }
}

struct Rep {
    code: u16,
    corps: Value,
}

fn rep(code: u16, corps: Value) -> Rep {
    Rep { code, corps }
}

fn erreur(code: u16, msg: &str) -> Rep {
    rep(code, json!({"ok": false, "erreur": msg}))
}

fn libelle(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Error",
    }
}

fn lire_requete(flux: &mut TcpStream) -> Result<Requete, Rep> {
    let mut tampon: Vec<u8> = Vec::with_capacity(2048);
    let mut bloc = [0u8; 4096];
    let fin_entetes = loop {
        if let Some(p) = tampon.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if tampon.len() > TAILLE_MAX_ENTETES {
            return Err(erreur(400, "En-têtes trop gros."));
        }
        match flux.read(&mut bloc) {
            Ok(0) | Err(_) => return Err(erreur(400, "Requête incomplète.")),
            Ok(n) => tampon.extend_from_slice(&bloc[..n]),
        }
    };
    let tete = String::from_utf8_lossy(&tampon[..fin_entetes]).to_string();
    let mut lignes = tete.split("\r\n");
    let premiere = lignes.next().unwrap_or("");
    let mut mots = premiere.split_whitespace();
    let (Some(methode), Some(chemin)) = (mots.next(), mots.next()) else { return Err(erreur(400, "Requête illisible.")) };
    let mut entetes = Vec::new();
    for l in lignes {
        if let Some((n, v)) = l.split_once(':') {
            entetes.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let mut req = Requete { methode: methode.to_ascii_uppercase(), chemin: chemin.split('?').next().unwrap_or("").to_string(), entetes, corps: Vec::new(), trop_gros: false };
    if req.entete("transfer-encoding").is_some() {
        return Err(erreur(400, "Corps en morceaux non pris en charge."));
    }
    let longueur: usize = match req.entete("content-length") {
        None => 0,
        Some(v) => v.parse().map_err(|_| erreur(400, "Content-Length invalide."))?,
    };
    if longueur > TAILLE_MAX_CORPS {
        // le corps n'est pas lu ; les contrôles d'accès passent avant le 413
        req.trop_gros = true;
        return Ok(req);
    }
    let mut corps = tampon[fin_entetes + 4..].to_vec();
    // PowerShell 5.1 (Invoke-RestMethod) envoie « Expect: 100-continue » et attend le feu vert avant le corps
    if corps.len() < longueur && req.entete("expect").is_some_and(|v| v.eq_ignore_ascii_case("100-continue")) {
        let _ = flux.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    while corps.len() < longueur {
        match flux.read(&mut bloc) {
            Ok(0) | Err(_) => return Err(erreur(400, "Corps incomplet.")),
            Ok(n) => corps.extend_from_slice(&bloc[..n]),
        }
    }
    corps.truncate(longueur);
    req.corps = corps;
    Ok(req)
}

fn comparer_constant(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() != b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

fn servir(mut flux: TcpStream, ctx: &Arc<Ctx>) {
    let _ = flux.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = flux.set_nodelay(true);
    let r = match lire_requete(&mut flux) {
        Ok(req) => router(&req, ctx),
        Err(r) => r,
    };
    let corps = r.corps.to_string();
    let tete = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        r.code,
        libelle(r.code),
        corps.len()
    );
    let _ = flux.write_all(tete.as_bytes());
    let _ = flux.write_all(corps.as_bytes());
    let _ = flux.flush();
    // on vide ce que le client envoie encore, pour que la réponse ne soit pas perdue par une réinitialisation de la connexion
    let _ = flux.shutdown(std::net::Shutdown::Write);
    let _ = flux.set_read_timeout(Some(Duration::from_millis(300)));
    let mut poubelle = [0u8; 8192];
    let mut total = 0usize;
    while let Ok(n) = flux.read(&mut poubelle) {
        total += n;
        if n == 0 || total > 512 * 1024 {
            break;
        }
    }
}

fn corps_json(req: &Requete) -> Result<Value, Rep> {
    if req.corps.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(&req.corps).map_err(|_| erreur(400, "JSON invalide."))
}

fn router(req: &Requete, ctx: &Ctx) -> Rep {
    // 1. navigateurs et usurpation de nom d'hôte : jamais
    if req.entete("origin").is_some() {
        return erreur(403, "Interdit.");
    }
    let host_ok = req.entete("host").map(|h| h.to_ascii_lowercase()).is_some_and(|h| h == format!("127.0.0.1:{}", ctx.port) || h == format!("localhost:{}", ctx.port));
    if !host_ok {
        return erreur(403, "Interdit.");
    }
    // 2. jeton
    if !req.entete("x-studio-jeton").is_some_and(|j| comparer_constant(j, &ctx.jeton)) {
        return erreur(401, "Jeton manquant ou invalide.");
    }
    // 3. corps trop gros (vu plus haut : la longueur annoncée dépasse la limite)
    if req.trop_gros {
        return erreur(413, "Corps trop gros (64 Ko maximum).");
    }
    let (methode, chemin) = (req.methode.as_str(), req.chemin.as_str());
    match (methode, chemin) {
        ("GET", "/etat") => rep(200, json!({"ok": true, "occupe": ctx.agent.occupe(), "ecoute": ctx.oreille.ecoute()})),
        ("POST", "/ecouter") => {
            let c = match corps_json(req) {
                Ok(c) => c,
                Err(r) => return r,
            };
            let max = c.get("max_secondes").and_then(Value::as_u64).unwrap_or(30).clamp(1, 120) as u32;
            match ctx.oreille.ecouter(max) {
                Ok(t) => rep(200, json!({"ok": true, "texte": t})),
                Err(e) => rep(200, json!({"ok": false, "erreur": e})),
            }
        }
        ("POST", "/ecouter/arreter") => {
            ctx.oreille.arreter();
            rep(200, json!({"ok": true}))
        }
        ("POST", "/agent") => {
            let c = match corps_json(req) {
                Ok(c) => c,
                Err(r) => return r,
            };
            let texte = c.get("texte").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if texte.is_empty() {
                return erreur(400, "Champ « texte » manquant.");
            }
            let source = c.get("source").and_then(Value::as_str).unwrap_or("");
            rep(200, ctx.agent.agent(&texte, source).json())
        }
        ("POST", "/accord") => {
            let c = match corps_json(req) {
                Ok(c) => c,
                Err(r) => return r,
            };
            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
            let oui = c.get("reponse").and_then(Value::as_str).is_some_and(|r| r.eq_ignore_ascii_case("oui"));
            rep(200, ctx.agent.accord(id, oui).json())
        }
        ("POST", "/arreter") => {
            ctx.agent.arreter();
            rep(200, json!({"ok": true}))
        }
        (_, "/etat" | "/ecouter" | "/ecouter/arreter" | "/agent" | "/accord" | "/arreter") => erreur(405, "Méthode non autorisée."),
        _ => erreur(404, "Inconnu."),
    }
}

// ---------------------------------------------------------------------------------------------------- jeton et api.json

/// 32 octets d'une source cryptographique (BCryptGenRandom), en hexadécimal (64 caractères).
pub fn nouveau_jeton() -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut o = [0u8; 32];
    // SAFETY : tampon valide de 32 octets ; BCRYPT_USE_SYSTEM_PREFERRED_RNG permet un algorithme nul.
    let st = unsafe { BCryptGenRandom(std::ptr::null_mut(), o.as_mut_ptr(), o.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if st != 0 {
        return Err(format!("BCryptGenRandom a échoué ({st:#x})"));
    }
    Ok(o.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn chemin_api_json(dossier: &Path) -> PathBuf {
    dossier.join("api.json")
}

pub fn ecrire_api_json(dossier: &Path, port: u16, jeton: &str) -> std::io::Result<()> {
    let contenu = json!({"port": port, "jeton": jeton, "pid": std::process::id()}).to_string();
    crate::stockage::ecrire_atomique(&chemin_api_json(dossier), contenu)
}

/// Supprime api.json s'il est bien le nôtre (même pid).
pub fn supprimer_api_json(dossier: &Path) {
    let f = chemin_api_json(dossier);
    let nous = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v.get("pid").and_then(Value::as_u64)).is_some_and(|p| p == std::process::id() as u64);
    if nous {
        let _ = std::fs::remove_file(f);
    }
}

/// Vrai si c'est la première instance de Studio (pour ce dossier de données) : seule elle lance le serveur et touche à api.json.
pub fn premiere_instance(dossier: &Path) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    // le nom dépend du dossier de données : deux Studio avec des données différentes ne se gênent pas
    let mut h: u64 = 0xcbf29ce484222325;
    for b in dossier.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let nom: Vec<u16> = format!("Local\\JarvisStudioApi-{h:016x}\0").encode_utf16().collect();
    // SAFETY : nom terminé par un zéro ; le handle est volontairement gardé jusqu'à la fin du processus.
    unsafe {
        let m = CreateMutexW(std::ptr::null(), 0, nom.as_ptr());
        if m.is_null() {
            return false;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

// ---------------------------------------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    struct FauxAgent {
        reponses: Mutex<Vec<ReponseAgent>>,
        occupe: AtomicBool,
        arret: AtomicBool,
        lent: bool,
    }
    impl FauxAgent {
        fn new(r: Vec<ReponseAgent>) -> Arc<FauxAgent> {
            Arc::new(FauxAgent { reponses: Mutex::new(r), occupe: AtomicBool::new(false), arret: AtomicBool::new(false), lent: false })
        }
    }
    impl Agent for FauxAgent {
        fn agent(&self, texte: &str, source: &str) -> ReponseAgent {
            if self.lent {
                self.occupe.store(true, Ordering::SeqCst);
                let t = Instant::now();
                while !self.arret.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(10) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                self.occupe.store(false, Ordering::SeqCst);
                return ReponseAgent::Fini { texte: "(arrêté)".into(), etapes: vec![] };
            }
            let mut r = self.reponses.lock().unwrap();
            if r.is_empty() {
                return ReponseAgent::Fini { texte: format!("{texte}|{source}"), etapes: vec![] };
            }
            r.remove(0)
        }
        fn accord(&self, id: &str, oui: bool) -> ReponseAgent {
            assert_eq!(id, "a1");
            ReponseAgent::Fini { texte: if oui { "C'est fait.".into() } else { "D'accord, je n'y touche pas.".into() }, etapes: vec![] }
        }
        fn arreter(&self) {
            self.arret.store(true, Ordering::SeqCst);
        }
        fn occupe(&self) -> bool {
            self.occupe.load(Ordering::SeqCst)
        }
    }

    struct FausseOreille {
        arret: AtomicBool,
        ecoute: AtomicBool,
    }
    impl FausseOreille {
        fn new() -> Arc<FausseOreille> {
            Arc::new(FausseOreille { arret: AtomicBool::new(false), ecoute: AtomicBool::new(false) })
        }
    }
    impl Oreille for FausseOreille {
        fn ecouter(&self, _max: u32) -> Result<String, String> {
            self.ecoute.store(true, Ordering::SeqCst);
            let t = Instant::now();
            while !self.arret.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.ecoute.store(false, Ordering::SeqCst);
            Ok("bonjour jarvis".into())
        }
        fn arreter(&self) {
            self.arret.store(true, Ordering::SeqCst);
        }
        fn ecoute(&self) -> bool {
            self.ecoute.load(Ordering::SeqCst)
        }
    }

    fn lancer(agent: Arc<dyn Agent>, oreille: Arc<dyn Oreille>) -> Serveur {
        demarrer(agent, oreille, "abc123".into(), 0..=0).unwrap()
    }

    /// (code, corps JSON)
    fn appel(port: u16, methode: &str, chemin: &str, entetes: &[(&str, &str)], corps: &[u8]) -> (u16, Value) {
        let mut flux = TcpStream::connect(("127.0.0.1", port)).unwrap();
        flux.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let mut req = format!("{methode} {chemin} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", corps.len());
        if !entetes.iter().any(|(n, _)| n.eq_ignore_ascii_case("host")) {
            req += &format!("Host: 127.0.0.1:{port}\r\n");
        }
        for (n, v) in entetes {
            req += &format!("{n}: {v}\r\n");
        }
        req += "\r\n";
        flux.write_all(req.as_bytes()).unwrap();
        let _ = flux.write_all(corps);
        let mut s = Vec::new();
        let _ = flux.read_to_end(&mut s);
        let s = String::from_utf8_lossy(&s).to_string();
        let code: u16 = s.split_whitespace().nth(1).unwrap().parse().unwrap();
        let corps = s.split("\r\n\r\n").nth(1).unwrap_or("");
        assert!(!s.to_lowercase().contains("access-control"), "aucune en-tête CORS : {s}");
        (code, serde_json::from_str(corps).unwrap_or(Value::Null))
    }

    const J: (&str, &str) = ("X-Studio-Jeton", "abc123");

    #[test]
    fn sans_jeton_ou_mauvais_jeton_401() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        assert_eq!(appel(s.port, "GET", "/etat", &[], b"").0, 401);
        assert_eq!(appel(s.port, "GET", "/etat", &[("X-Studio-Jeton", "abc124")], b"").0, 401);
        assert_eq!(appel(s.port, "GET", "/etat", &[("X-Studio-Jeton", "")], b"").0, 401);
        assert_eq!(appel(s.port, "GET", "/etat", &[J], b"").0, 200);
    }

    #[test]
    fn origin_et_host_etrangers_403() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        assert_eq!(appel(s.port, "GET", "/etat", &[J, ("Origin", "http://evil.example")], b"").0, 403);
        assert_eq!(appel(s.port, "GET", "/etat", &[J, ("Host", "evil.example:80")], b"").0, 403);
        assert_eq!(appel(s.port, "GET", "/etat", &[J, ("Host", "127.0.0.1")], b"").0, 403);
        let h = format!("localhost:{}", s.port);
        assert_eq!(appel(s.port, "GET", "/etat", &[J, ("Host", &h)], b"").0, 200);
    }

    #[test]
    fn etat() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        let (c, v) = appel(s.port, "GET", "/etat", &[J], b"");
        assert_eq!((c, v), (200, json!({"ok": true, "occupe": false, "ecoute": false})));
    }

    #[test]
    fn agent_repond_un_texte() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        let (c, v) = appel(s.port, "POST", "/agent", &[J], br#"{"texte":"Quelle heure est-il ?","source":"ile"}"#);
        assert_eq!(c, 200);
        assert_eq!(v["ok"], true);
        assert_eq!(v["texte"], "Quelle heure est-il ?|ile");
        assert!(v["accord"].is_null());
        assert!(v["etapes"].is_array());
    }

    #[test]
    fn accord_oui_puis_accord_non() {
        let accord = ReponseAgent::Accord { id: "a1".into(), question: "Je peux ouvrir le navigateur ?".into(), etapes: vec![Etape { outil: "pc".into(), resume: "demande".into() }] };
        let s = lancer(FauxAgent::new(vec![accord.clone(), accord]), FausseOreille::new());
        for (rep_, attendu) in [("oui", "C'est fait."), ("non", "D'accord, je n'y touche pas.")] {
            let (_, v) = appel(s.port, "POST", "/agent", &[J], br#"{"texte":"ouvre le navigateur","source":"ile"}"#);
            assert!(v["texte"].is_null());
            assert_eq!(v["accord"], json!({"id": "a1", "question": "Je peux ouvrir le navigateur ?"}));
            assert_eq!(v["etapes"][0]["outil"], "pc");
            let corps = json!({"id": "a1", "reponse": rep_}).to_string();
            let (_, v) = appel(s.port, "POST", "/accord", &[J], corps.as_bytes());
            assert_eq!(v["texte"], attendu);
            assert!(v["accord"].is_null());
        }
    }

    #[test]
    fn occupe() {
        let s = lancer(FauxAgent::new(vec![ReponseAgent::Occupe]), FausseOreille::new());
        let (_, v) = appel(s.port, "POST", "/agent", &[J], br#"{"texte":"x"}"#);
        assert_eq!(v, json!({"ok": false, "erreur": "Je suis déjà occupé."}));
    }

    #[test]
    fn corps_trop_gros_413() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        let gros = vec![b'a'; TAILLE_MAX_CORPS + 10];
        assert_eq!(appel(s.port, "POST", "/agent", &[J], &gros).0, 413);
        let ok = format!(r#"{{"texte":"{}"}}"#, "a".repeat(60_000));
        assert_eq!(appel(s.port, "POST", "/agent", &[J], ok.as_bytes()).0, 200);
    }

    #[test]
    fn mauvais_json_et_routes() {
        let s = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        assert_eq!(appel(s.port, "POST", "/agent", &[J], b"{pas du json").0, 400);
        assert_eq!(appel(s.port, "GET", "/nimporte", &[J], b"").0, 404);
        assert_eq!(appel(s.port, "GET", "/agent", &[J], b"").0, 405);
    }

    #[test]
    fn ecouter_puis_arreter_pendant_l_ecoute() {
        let o = FausseOreille::new();
        let s = lancer(FauxAgent::new(vec![]), o.clone());
        let port = s.port;
        let fil = std::thread::spawn(move || appel(port, "POST", "/ecouter", &[J], br#"{"max_secondes":30}"#));
        let t = Instant::now();
        while !o.ecoute() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(appel(port, "GET", "/etat", &[J], b"").1["ecoute"], true);
        let t = Instant::now();
        let (c, _) = appel(port, "POST", "/ecouter/arreter", &[J], b"{}");
        assert_eq!(c, 200);
        assert!(t.elapsed() < Duration::from_secs(1), "l'arrêt doit répondre tout de suite");
        let (c, v) = fil.join().unwrap();
        assert_eq!((c, v["texte"].as_str()), (200, Some("bonjour jarvis")));
    }

    #[test]
    fn arreter_pendant_que_l_agent_travaille() {
        let a = Arc::new(FauxAgent { reponses: Mutex::new(vec![]), occupe: AtomicBool::new(false), arret: AtomicBool::new(false), lent: true });
        let s = lancer(a.clone(), FausseOreille::new());
        let port = s.port;
        let fil = std::thread::spawn(move || appel(port, "POST", "/agent", &[J], br#"{"texte":"une longue tache","source":"ile"}"#));
        let t = Instant::now();
        while !a.occupe() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(appel(port, "GET", "/etat", &[J], b"").1["occupe"], true);
        let t = Instant::now();
        assert_eq!(appel(port, "POST", "/arreter", &[J], b"{}").0, 200);
        assert!(t.elapsed() < Duration::from_secs(1));
        let (c, v) = fil.join().unwrap();
        assert_eq!((c, v["texte"].as_str()), (200, Some("(arrêté)")));
    }

    #[test]
    fn api_json_ecrit_puis_supprime() {
        let d = std::env::temp_dir().join(format!("studio-apijson-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        ecrire_api_json(&d, 47811, "deadbeef").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(chemin_api_json(&d)).unwrap()).unwrap();
        assert_eq!(v, json!({"port": 47811, "jeton": "deadbeef", "pid": std::process::id()}));
        supprimer_api_json(&d);
        assert!(!chemin_api_json(&d).exists());
        // un api.json d'une autre instance n'est pas touché
        std::fs::write(chemin_api_json(&d), r#"{"port":1,"jeton":"x","pid":1}"#).unwrap();
        supprimer_api_json(&d);
        assert!(chemin_api_json(&d).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn jeton_aleatoire_de_64_hex_et_instance_unique() {
        let (a, b) = (nouveau_jeton().unwrap(), nouveau_jeton().unwrap());
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        let d = std::env::temp_dir().join(format!("studio-instance-{}", std::process::id()));
        assert!(premiere_instance(&d));
        assert!(!premiere_instance(&d), "la 2e instance ne doit pas lancer de serveur");
    }

    #[test]
    fn port_occupe_passe_au_suivant() {
        let s1 = lancer(FauxAgent::new(vec![]), FausseOreille::new());
        let p = s1.port;
        let r = demarrer(FauxAgent::new(vec![]), FausseOreille::new(), "x".into(), p..=p);
        assert!(r.is_err());
    }
}
