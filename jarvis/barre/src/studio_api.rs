//! Client de l'« API Studio » v1 (Studio sert, la barre est cliente) : écouter au micro, faire tourner l'agent IA,
//! répondre à une demande d'accord. Studio écoute sur 127.0.0.1 (port 47811 à 47820) et écrit
//! %APPDATA%\Jarvis\studio\api.json = {"port":…,"jeton":"…","pid":…} ; chaque requête porte X-Studio-Jeton.
//! Tout est bloquant (/agent peut durer 180 s) : à appeler depuis un fil à part, jamais depuis le fil de l'interface.
//! api.json absent ou Studio qui ne répond pas : on lance Studio réduit, on attend jusqu'à 10 s, on réessaie une fois.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const ENTETE_JETON: &str = "X-Studio-Jeton";

#[derive(Debug, Clone, PartialEq)]
pub enum Erreur {
    /// api.json absent, ou Studio qui ne répond pas (connexion refusée).
    Absent(String),
    /// 401 : le jeton n'est pas le bon.
    Jeton,
    /// Studio a répondu {"ok":false,"erreur":"…"} ou un code d'erreur HTTP.
    Studio(String),
    /// Délai dépassé, réponse illisible…
    Reseau(String),
}

impl std::fmt::Display for Erreur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Erreur::Absent(d) => write!(f, "Jarvis Studio ne répond pas ({d})."),
            Erreur::Jeton => write!(f, "Jarvis Studio a refusé la connexion (jeton invalide)."),
            Erreur::Studio(m) => write!(f, "{m}"),
            Erreur::Reseau(m) => write!(f, "Échec de la communication avec Studio : {m}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Etape {
    pub outil: String,
    pub resume: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Accord {
    pub id: String,
    pub question: String,
}

/// Réponse de /agent et de /accord : soit un texte (court, fait pour l'oral), soit un accord à donner.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reponse {
    pub texte: Option<String>,
    pub etapes: Vec<Etape>,
    pub accord: Option<Accord>,
}

#[derive(Debug, Clone, PartialEq)]
struct Acces {
    port: u16,
    jeton: String,
}

pub fn chemin_api_json() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Jarvis").join("studio").join("api.json")
}

fn lire_acces(chemin: &Path) -> Result<Acces, Erreur> {
    let txt = std::fs::read_to_string(chemin).map_err(|_| Erreur::Absent("api.json absent".into()))?;
    let v: Value = serde_json::from_str(txt.trim_start_matches('\u{feff}')).map_err(|_| Erreur::Absent("api.json illisible".into()))?;
    let port = v["port"].as_u64().filter(|p| (1..=65535).contains(p)).ok_or_else(|| Erreur::Absent("api.json sans port".into()))? as u16;
    let jeton = v["jeton"].as_str().filter(|j| !j.is_empty()).ok_or_else(|| Erreur::Absent("api.json sans jeton".into()))?.to_string();
    Ok(Acces { port, jeton })
}

pub struct Client {
    chemin: PathBuf,
    lanceur: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    attente: Duration,
}

impl Client {
    /// Le vrai client : api.json dans %APPDATA%, Studio lancé réduit au besoin, 10 s d'attente.
    pub fn defaut() -> Client {
        Client::nouveau(chemin_api_json(), Box::new(crate::studio::ouvrir_studio_reduit), Duration::from_secs(10))
    }

    pub fn nouveau(chemin: PathBuf, lanceur: Box<dyn Fn() -> Result<(), String> + Send + Sync>, attente: Duration) -> Client {
        Client { chemin, lanceur, attente }
    }

    /// Un seul essai, sans lancer Studio.
    fn essai(&self, post: bool, route: &str, corps: Value, secs: u64) -> Result<Value, Erreur> {
        let a = lire_acces(&self.chemin)?;
        let url = format!("http://127.0.0.1:{}{route}", a.port);
        let ag = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(2)).timeout(Duration::from_secs(secs)).build();
        let req = if post { ag.post(&url) } else { ag.get(&url) }.set(ENTETE_JETON, &a.jeton);
        let rep = if post { req.send_json(corps) } else { req.call() };
        match rep {
            Ok(r) => r.into_json::<Value>().map_err(|e| Erreur::Reseau(format!("réponse illisible ({e})"))),
            Err(ureq::Error::Status(401, _)) => Err(Erreur::Jeton),
            Err(ureq::Error::Status(code, r)) => {
                let detail = r.into_json::<Value>().ok().and_then(|v| v["erreur"].as_str().map(str::to_string));
                Err(Erreur::Studio(detail.unwrap_or_else(|| format!("Studio a répondu {code}."))))
            }
            Err(ureq::Error::Transport(t)) => match t.kind() {
                ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Dns => Err(Erreur::Absent("connexion refusée".into())),
                _ => Err(Erreur::Reseau(t.to_string())),
            },
        }
    }

    /// Attend que Studio réponde à /etat (api.json peut être celui d'un Studio mort : on attend le bon).
    fn attendre(&self) -> bool {
        let fin = Instant::now() + self.attente;
        while Instant::now() < fin {
            if self.essai(false, "/etat", Value::Null, 2).is_ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        false
    }

    fn appel(&self, post: bool, route: &str, corps: Value, secs: u64, lancer: bool) -> Result<Value, Erreur> {
        let v = match self.essai(post, route, corps.clone(), secs) {
            Err(Erreur::Absent(raison)) if lancer => {
                (self.lanceur)().map_err(Erreur::Studio)?;
                if !self.attendre() {
                    return Err(Erreur::Absent(format!("{raison} ; lancé, mais toujours pas de réponse après {} s", self.attente.as_secs())));
                }
                self.essai(post, route, corps, secs)?
            }
            r => r?,
        };
        if v["ok"].as_bool() == Some(false) {
            return Err(Erreur::Studio(v["erreur"].as_str().unwrap_or("Studio a refusé la demande.").to_string()));
        }
        Ok(v)
    }

    /// GET /etat → (occupé, écoute en cours). Ne lance pas Studio.
    #[allow(dead_code)]
    pub fn etat(&self) -> Result<(bool, bool), Erreur> {
        let v = self.appel(false, "/etat", Value::Null, 3, false)?;
        Ok((v["occupe"].as_bool().unwrap_or(false), v["ecoute"].as_bool().unwrap_or(false)))
    }

    /// POST /ecouter : le texte entendu (vide si rien).
    pub fn ecouter(&self, max_secondes: u32) -> Result<String, Erreur> {
        let v = self.appel(true, "/ecouter", json!({"max_secondes": max_secondes}), max_secondes as u64 + 20, true)?;
        Ok(v["texte"].as_str().unwrap_or("").trim().to_string())
    }

    /// POST /ecouter/arreter : la requête /ecouter en cours renvoie ce qui a été entendu. Ne lance pas Studio.
    pub fn arreter_ecoute(&self) -> Result<(), Erreur> {
        self.appel(true, "/ecouter/arreter", json!({}), 5, false).map(|_| ())
    }

    /// POST /agent : l'agent travaille (jusqu'à 180 s).
    pub fn agent(&self, texte: &str) -> Result<Reponse, Erreur> {
        let v = self.appel(true, "/agent", json!({"texte": texte, "source": "ile"}), 190, true)?;
        Ok(lire_reponse(&v))
    }

    /// POST /accord : la boucle de l'agent continue (même format de réponse que /agent).
    pub fn accord(&self, id: &str, oui: bool) -> Result<Reponse, Erreur> {
        let v = self.appel(true, "/accord", json!({"id": id, "reponse": if oui { "oui" } else { "non" }}), 190, true)?;
        Ok(lire_reponse(&v))
    }

    /// POST /arreter : arrête l'agent. Ne lance pas Studio.
    pub fn arreter(&self) -> Result<(), Erreur> {
        self.appel(true, "/arreter", json!({}), 5, false).map(|_| ())
    }
}

fn lire_reponse(v: &Value) -> Reponse {
    let texte = v["texte"].as_str().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let etapes = v["etapes"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| Etape { outil: e["outil"].as_str().unwrap_or("").to_string(), resume: e["resume"].as_str().unwrap_or("").to_string() })
                .collect()
        })
        .unwrap_or_default();
    let accord = v["accord"].as_object().and_then(|_| {
        let id = v["accord"]["id"].as_str()?.to_string();
        Some(Accord { id, question: v["accord"]["question"].as_str().unwrap_or("").to_string() })
    });
    Reponse { texte, etapes, accord }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Ce que le faux serveur a reçu : (méthode, chemin, jeton, corps).
    type Recu = Arc<Mutex<Vec<(String, String, Option<String>, String)>>>;

    /// Faux Studio : répond à chaque requête avec `repondre(chemin, corps) -> (code, json)`.
    fn faux_serveur(jeton_attendu: &'static str, repondre: impl Fn(&str, &Value) -> (u16, String) + Send + 'static) -> (u16, Recu) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let recu: Recu = Arc::new(Mutex::new(Vec::new()));
        let r2 = recu.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                let mut buf = Vec::new();
                let mut tmp = [0u8; 2048];
                let (tete, mut corps) = loop {
                    let n = s.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break (String::from_utf8_lossy(&buf).to_string(), Vec::new());
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let long = tete.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                while corps.len() < long {
                    let n = s.read(&mut tmp).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    corps.extend_from_slice(&tmp[..n]);
                }
                let mut l0 = tete.lines().next().unwrap_or("").split_whitespace();
                let (methode, chemin) = (l0.next().unwrap_or("").to_string(), l0.next().unwrap_or("").to_string());
                let jeton = tete.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case(ENTETE_JETON).then(|| v.trim().to_string())
                });
                let corps_txt = String::from_utf8_lossy(&corps).to_string();
                r2.lock().unwrap().push((methode, chemin.clone(), jeton.clone(), corps_txt.clone()));
                let (code, rep) = if jeton.as_deref() != Some(jeton_attendu) {
                    (401, r#"{"ok":false,"erreur":"jeton"}"#.to_string())
                } else {
                    repondre(&chemin, &serde_json::from_str(&corps_txt).unwrap_or(Value::Null))
                };
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rep}", rep.len());
            }
        });
        (port, recu)
    }

    fn api_json(nom: &str, port: u16, jeton: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("studio_api_test_{nom}_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("api.json");
        std::fs::write(&p, json!({"port": port, "jeton": jeton, "pid": 1}).to_string()).unwrap();
        p
    }

    fn client(p: PathBuf) -> Client {
        Client::nouveau(p, Box::new(|| Err("pas de Studio dans les tests".into())), Duration::from_millis(300))
    }

    #[test]
    fn jeton_envoye_et_etat() {
        let (port, recu) = faux_serveur("abc123", |_, _| (200, r#"{"ok":true,"occupe":false,"ecoute":true}"#.into()));
        let c = client(api_json("etat", port, "abc123"));
        assert_eq!(c.etat().unwrap(), (false, true));
        let r = recu.lock().unwrap();
        assert_eq!((r[0].0.as_str(), r[0].1.as_str()), ("GET", "/etat"));
        assert_eq!(r[0].2.as_deref(), Some("abc123"));
    }

    #[test]
    fn ecouter_envoie_max_secondes_et_rend_le_texte() {
        let (port, recu) = faux_serveur("j", |_, _| (200, r#"{"ok":true,"texte":"  ouvre YouTube é "}"#.into()));
        let c = client(api_json("ecouter", port, "j"));
        assert_eq!(c.ecouter(30).unwrap(), "ouvre YouTube é");
        let r = recu.lock().unwrap();
        assert_eq!(r[0].1, "/ecouter");
        assert_eq!(serde_json::from_str::<Value>(&r[0].3).unwrap(), json!({"max_secondes": 30}));
    }

    #[test]
    fn ecouter_ok_faux_donne_l_erreur_de_studio() {
        let (port, _) = faux_serveur("j", |_, _| (200, r#"{"ok":false,"erreur":"micro occupé"}"#.into()));
        let c = client(api_json("okfaux", port, "j"));
        assert_eq!(c.ecouter(5), Err(Erreur::Studio("micro occupé".into())));
    }

    #[test]
    fn agent_envoie_texte_et_source() {
        let (port, recu) = faux_serveur("j", |_, _| {
            (200, r#"{"ok":true,"texte":"C'est fait.","etapes":[{"outil":"web","resume":"ouvert"}],"accord":null}"#.into())
        });
        let c = client(api_json("agent", port, "j"));
        let r = c.agent("ouvre le site").unwrap();
        assert_eq!(r.texte.as_deref(), Some("C'est fait."));
        assert_eq!(r.etapes, vec![Etape { outil: "web".into(), resume: "ouvert".into() }]);
        assert!(r.accord.is_none());
        let corps: Value = serde_json::from_str(&recu.lock().unwrap()[0].3).unwrap();
        assert_eq!(corps, json!({"texte": "ouvre le site", "source": "ile"}));
    }

    fn faux_accord() -> impl Fn(&str, &Value) -> (u16, String) + Send + 'static {
        |chemin, corps| match chemin {
            "/agent" => (200, r#"{"ok":true,"texte":null,"etapes":[],"accord":{"id":"a1","question":"Supprimer le fichier ?"}}"#.into()),
            "/accord" if corps["reponse"] == "oui" => (200, r#"{"ok":true,"texte":"Supprimé.","etapes":[],"accord":null}"#.into()),
            "/accord" => (200, r#"{"ok":true,"texte":"D'accord, je n'y touche pas.","etapes":[],"accord":null}"#.into()),
            _ => (404, "{}".into()),
        }
    }

    #[test]
    fn parcours_accord_oui_et_non() {
        for (oui, attendu) in [(true, "Supprimé."), (false, "D'accord, je n'y touche pas.")] {
            let (port, recu) = faux_serveur("j", faux_accord());
            let c = client(api_json(if oui { "oui" } else { "non" }, port, "j"));
            let r = c.agent("supprime le fichier").unwrap();
            assert!(r.texte.is_none());
            let a = r.accord.unwrap();
            assert_eq!((a.id.as_str(), a.question.as_str()), ("a1", "Supprimer le fichier ?"));
            let r2 = c.accord(&a.id, oui).unwrap();
            assert_eq!(r2.texte.as_deref(), Some(attendu));
            let corps: Value = serde_json::from_str(&recu.lock().unwrap()[1].3).unwrap();
            assert_eq!(corps, json!({"id": "a1", "reponse": if oui { "oui" } else { "non" }}));
        }
    }

    #[test]
    fn arrets_vont_sur_les_bonnes_routes() {
        let (port, recu) = faux_serveur("j", |_, _| (200, r#"{"ok":true}"#.into()));
        let c = client(api_json("arrets", port, "j"));
        c.arreter_ecoute().unwrap();
        c.arreter().unwrap();
        let r = recu.lock().unwrap();
        assert_eq!(r[0].1, "/ecouter/arreter");
        assert_eq!(r[1].1, "/arreter");
    }

    #[test]
    fn mauvais_jeton_donne_401() {
        let (port, recu) = faux_serveur("bon", |_, _| (200, "{}".into()));
        let c = client(api_json("401", port, "mauvais"));
        assert_eq!(c.agent("salut"), Err(Erreur::Jeton));
        assert_eq!(recu.lock().unwrap().len(), 1, "401 : pas de nouvel essai");
    }

    #[test]
    fn serveur_absent_sans_api_json() {
        let c = client(std::env::temp_dir().join("studio_api_test_inexistant").join("api.json"));
        assert!(matches!(c.etat(), Err(Erreur::Absent(_))));
        // avec lancement : le lanceur est appelé une fois, puis l'erreur est claire
        let appels = Arc::new(Mutex::new(0));
        let a2 = appels.clone();
        let c = Client::nouveau(
            std::env::temp_dir().join("studio_api_test_inexistant").join("api.json"),
            Box::new(move || {
                *a2.lock().unwrap() += 1;
                Ok(())
            }),
            Duration::from_millis(300),
        );
        let e = c.ecouter(5).unwrap_err();
        assert!(matches!(e, Erreur::Absent(_)), "{e:?}");
        assert!(e.to_string().contains("ne répond pas"));
        assert_eq!(*appels.lock().unwrap(), 1);
    }

    #[test]
    fn serveur_mort_port_ferme() {
        // api.json d'un Studio mort : le port est fermé
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let c = client(api_json("mort", port, "j"));
        assert!(matches!(c.agent("x"), Err(Erreur::Studio(_))), "lanceur en échec = erreur de lancement claire");
        assert!(matches!(c.etat(), Err(Erreur::Absent(_))));
    }

    #[test]
    fn studio_lance_puis_reessai() {
        let chemin = std::env::temp_dir().join(format!("studio_api_test_lance_{}", std::process::id())).join("api.json");
        let _ = std::fs::remove_dir_all(chemin.parent().unwrap());
        let (port, recu) = faux_serveur("j", |_, _| (200, r#"{"ok":true,"texte":"bonjour"}"#.into()));
        let ch = chemin.clone();
        let c = Client::nouveau(
            chemin.clone(),
            Box::new(move || {
                // « Studio démarre » : api.json apparaît
                std::fs::create_dir_all(ch.parent().unwrap()).unwrap();
                std::fs::write(&ch, json!({"port": port, "jeton": "j", "pid": 2}).to_string()).map_err(|e| e.to_string())
            }),
            Duration::from_secs(3),
        );
        assert_eq!(c.ecouter(5).unwrap(), "bonjour");
        let r = recu.lock().unwrap();
        assert_eq!(r.last().unwrap().1, "/ecouter");
        assert!(r.iter().any(|x| x.1 == "/etat"), "on attend /etat avant de réessayer");
    }
}
