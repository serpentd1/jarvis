#![cfg(not(feature = "ecoute-reelle"))]
//! Test d'integration (implementations factices) : JarvisVoix lance SEUL (JARVIS_SANS_MICRO=1), une fausse barre,
//! et le Python de secours (main.py --modules) lance automatiquement par JarvisVoix.
//! Verifie : /cerveau/outils = la liste du Python seul ; un outil Python a travers le secours ; l'outil Rust
//! (dire_heure) gagne le doublon ; /api, /etat, /demander ; un client WebSocket factice sur /extension recoit la
//! commande d'un module Python (via /interne/extension) et sa reponse revient ; filtres Host/Origin ;
//! /couper-voix arrete tout (code 4), Python de secours compris.
//! Python : JARVIS_PYTHON, sinon le .venv de Jarvis installe ; sans lui le test est ignore. Ports 47811 a 47814
//! (pas ceux de Jarvis : l'utilisateur peut s'en servir) ; APPDATA est redirige vers un dossier temporaire.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const API: u16 = 47811;
const BARRE: u16 = 47812;
const SECOURS: u16 = 47813;
const SEUL: u16 = 47814;
const JETON: &str = "jeton-de-test";

/// Le fichier du jeton des API locales (celui que lisent JarvisVoix et le Python : APPDATA est redirige vers tmp).
static JETON_API: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Comme `http_brut`, avec le jeton des API locales (sauf si `en_tetes` en porte deja un : jeton interne, faux jeton).
fn http(port: u16, methode: &str, chemin: &str, corps: &str, en_tetes: &str) -> Option<(u16, String)> {
    let jeton = JETON_API.get().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let mut en_tetes = en_tetes.to_string();
    if !en_tetes.to_lowercase().contains("x-jarvis-jeton") {
        en_tetes.push_str(&format!("X-Jarvis-Jeton: {}\r\n", jeton.trim()));
    }
    http_brut(port, methode, chemin, corps, &en_tetes)
}

fn http_brut(port: u16, methode: &str, chemin: &str, corps: &str, en_tetes: &str) -> Option<(u16, String)> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(120))).ok()?;
    write!(s, "{methode} {chemin} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n{en_tetes}Content-Length: {}\r\nConnection: close\r\n\r\n{corps}", corps.len()).ok()?;
    let mut t = Vec::new();
    let _ = s.read_to_end(&mut t);
    let t = String::from_utf8_lossy(&t).to_string();
    let code = t.split_whitespace().nth(1)?.parse().ok()?;
    Some((code, t.split("\r\n\r\n").nth(1).unwrap_or("").to_string()))
}

fn json(r: Option<(u16, String)>) -> serde_json::Value {
    serde_json::from_str(&r.expect("pas de reponse").1).expect("JSON attendu")
}

fn attendre<F: FnMut() -> bool>(secondes: u64, mut f: F) -> bool {
    let fin = Instant::now() + Duration::from_secs(secondes);
    while Instant::now() < fin {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn sortie_de(e: &mut Child, secondes: u64) -> Option<Option<i32>> {
    let fin = Instant::now() + Duration::from_secs(secondes);
    while Instant::now() < fin {
        if let Ok(Some(s)) = e.try_wait() {
            return Some(s.code());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn memoire_privee_mo(pid: u32) -> String {
    let o = Command::new("powershell").args(["-NoProfile", "-Command", &format!("[math]::Round((Get-Process -Id {pid}).PrivateMemorySize64/1MB,1)")]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Tue les processus a la fin du test, meme sur un echec.
struct Garde(Vec<u32>);
impl Drop for Garde {
    fn drop(&mut self) {
        for pid in &self.0 {
            let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

#[test]
fn registre_rust_et_secours_python() {
    let python = PathBuf::from(std::env::var("JARVIS_PYTHON").unwrap_or_else(|_| {
        format!("{}\\Programs\\Jarvis\\.venv\\Scripts\\python.exe", std::env::var("LOCALAPPDATA").unwrap_or_default())
    }));
    let jarvis = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    if !python.is_file() || !jarvis.join("main.py").is_file() {
        eprintln!("test ignore : Python introuvable ({})", python.display());
        return;
    }
    if [API, BARRE, SECOURS, SEUL].iter().any(|p| http(*p, "GET", "/etat", "", "").is_some()) {
        eprintln!("test ignore : les ports {API} a {SEUL} sont occupes");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("jarvis-voix-test-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("appdata")).unwrap();
    std::fs::create_dir_all(tmp.join("appdata").join("Jarvis")).unwrap();
    let fichier_jeton = tmp.join("appdata").join("Jarvis").join("jeton-api");
    std::fs::write(&fichier_jeton, "jeton-api-de-test").unwrap();
    let _ = JETON_API.set(fichier_jeton);
    let config = tmp.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[general]\nlancer_givre = false\nphrase_demarrage = \"\"\n[micro]\nconversation = 0\nconversation_continue = false\n\
             [serveur]\nport = {API}\nport_modules = {SECOURS}\nsecours_au_demarrage = false\nsecours_inactif_s = 600\n[givre]\nurl = \"http://127.0.0.1:{BARRE}\"\n"
        ),
    )
    .unwrap();
    let dit = tmp.join("dit.txt");

    // la barre simulee
    let recus: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let barre = tiny_http::Server::http(("127.0.0.1", BARRE)).unwrap();
    let r2 = recus.clone();
    std::thread::spawn(move || {
        for mut req in barre.incoming_requests() {
            let mut corps = String::new();
            let _ = req.as_reader().read_to_string(&mut corps);
            let url = req.url().to_string();
            r2.lock().unwrap().push((url.clone(), corps));
            if url == "/cerveau" {
                let flux = "{\"phrase\":\"Bonjour, tout marche très bien ici.\"}\n{\"fin\":true,\"reponse\":\"Bonjour, tout marche très bien ici.\",\"reste\":\"\",\"suivi\":false}\n";
                let _ = req.respond(tiny_http::Response::from_data(flux.as_bytes().to_vec()).with_chunked_threshold(1));
            } else {
                let _ = req.respond(tiny_http::Response::from_string("{\"ok\":true}"));
            }
        }
    });

    let env_commun = |c: &mut Command| {
        c.env("JARVIS_CONFIG", &config).env("APPDATA", tmp.join("appdata")).env("PYTHONIOENCODING", "utf-8").stdout(Stdio::null()).stderr(Stdio::null());
    };

    // reference : le registre du Python seul (main.py --modules sur un autre port, sans JarvisVoix)
    let mut seul = Command::new(&python);
    seul.args(["main.py", "--service", "--modules", "--inactif", "0", "--port", &SEUL.to_string()]).current_dir(&jarvis);
    env_commun(&mut seul);
    let mut seul = seul.spawn().unwrap();
    let mut garde = Garde(vec![seul.id()]);
    assert!(attendre(90, || http(SEUL, "POST", "/cerveau/outils", "{}", "").is_some_and(|r| r.0 == 200)), "le Python seul ne demarre pas");
    let reference = json(http(SEUL, "POST", "/cerveau/outils", "{}", ""));
    let outils_python = reference["outils"].as_array().unwrap().len();
    assert!(outils_python > 30, "{outils_python} outils Python");
    let avant_reference = json(http(SEUL, "POST", "/cerveau/avant", "{\"texte\":\"quelle heure est il\"}", ""));
    let _ = seul.kill();

    // JarvisVoix, seul : il lance le Python de secours quand il en a besoin
    let mut voix = Command::new(env!("CARGO_BIN_EXE_JarvisVoix"));
    voix.arg("--dossier").arg(&jarvis);
    env_commun(&mut voix);
    let mut voix = voix
        .env("JARVIS_PYTHON", &python)
        .env("JARVIS_JETON", JETON)
        .env("JARVIS_SANS_MICRO", "1")
        .env("JARVIS_FACTICE_DIT", &dit)
        .env("JARVIS_VOIX_LOG", tmp.join("voix.log"))
        .env("JARVIS_VOIX_INSTANCE", "-test")
        .spawn()
        .unwrap();
    garde.0.push(voix.id());
    assert!(attendre(30, || http(API, "GET", "/etat", "", "").is_some()), "JarvisVoix ne demarre pas");
    std::thread::sleep(Duration::from_secs(2));
    println!("memoire privee JarvisVoix SANS Python de secours : {} Mo (factice)", memoire_privee_mo(voix.id()));
    assert!(http(SECOURS, "GET", "/interne/ping", "", &format!("X-Jarvis-Jeton: {JETON}\r\n")).is_none(), "le Python de secours ne doit pas tourner avant d'etre demande");

    // /etat et la page d'accueil : servis en Rust, sans le Python
    let etat = json(http(API, "GET", "/etat", "", ""));
    assert_eq!((etat["ok"].clone(), etat["nom"].clone(), etat["extension"].clone()), (true.into(), "Jarvis".into(), false.into()), "{etat}");
    assert!(etat["etat"].is_string() && etat["micro"].is_boolean() && etat["texte"].is_string());
    assert!(json(http(API, "GET", "/", "", ""))["routes"].is_array());
    assert!(http(SECOURS, "GET", "/interne/ping", "", "").is_none(), "/etat ne doit pas lancer le Python");

    // /cerveau/outils : meme liste que le Python seul (dire_heure vient maintenant de Rust, a l'identique)
    let (code, corps) = http(API, "GET", "/cerveau/outils", "", "").unwrap();
    assert_eq!(code, 200);
    let fusion: serde_json::Value = serde_json::from_str(&corps).unwrap();
    assert_eq!(fusion["ok"], true);
    assert_eq!(fusion["outils"], reference["outils"], "la liste fusionnee doit etre celle du Python seul");
    let fusion_post = json(http(API, "POST", "/cerveau/outils", "{}", ""));
    assert_eq!(fusion_post, fusion);
    let ping = |_: ()| json(http(SECOURS, "GET", "/interne/ping", "", &format!("X-Jarvis-Jeton: {JETON}\r\n")));
    assert_eq!(ping(())["pret"], true, "le Python de secours a ete lance par JarvisVoix");
    std::thread::sleep(Duration::from_secs(2));
    println!("memoire privee JarvisVoix AVEC Python de secours lance : {} Mo (factice)", memoire_privee_mo(voix.id()));
    // sans le jeton, le Python de secours refuse
    assert_eq!(http(SECOURS, "GET", "/interne/ping", "", "").unwrap().0, 403);

    // /cerveau/avant : la regle Rust (priorite 5) et la meme reponse que le Python seul
    let avant = json(http(API, "POST", "/cerveau/avant", "{\"texte\":\"quelle heure est il\"}", ""));
    assert_eq!(avant["appels"], avant_reference["appels"], "{avant}");
    assert!(avant.get("priorite").is_none());
    assert_eq!(json(http(API, "POST", "/cerveau/avant", "{\"texte\":\"oublie tout\"}", "")), serde_json::json!({"ok": true, "oubli": true}));
    let contexte = json(http(API, "POST", "/cerveau/contexte", "{\"question\":\"salut\"}", ""));
    assert_eq!(contexte["ok"], true);
    assert_eq!(json(http(API, "POST", "/cerveau/fin", "{}", ""))["ok"], true);
    assert_eq!(http(API, "POST", "/cerveau/nimporte", "{}", "").unwrap().0, 404);

    // un outil Rust gagne le doublon : le Python n'est pas appele
    let avant_n = ping(())["outils_executes"].as_u64().unwrap();
    let heure = json(http(API, "POST", "/cerveau/outil", "{\"nom\":\"dire_heure\",\"args\":{}}", ""));
    assert!(heure["dire"].as_str().unwrap().starts_with("Il est "), "{heure}");
    assert_eq!(ping(())["outils_executes"].as_u64().unwrap(), avant_n, "dire_heure doit etre execute par Rust");
    // dire_date est porte en Rust lui aussi : le Python de secours n'est pas appele
    let date = json(http(API, "POST", "/cerveau/outil", "{\"nom\":\"dire_date\",\"args\":{}}", ""));
    assert!(date["dire"].as_str().unwrap().starts_with("Nous sommes le "), "{date}");
    assert_eq!(ping(())["outils_executes"].as_u64().unwrap(), avant_n, "dire_date doit etre execute par Rust");
    // outil inconnu : meme phrase que le Python
    let inconnu = json(http(API, "POST", "/cerveau/outil", "{\"nom\":\"nexiste_pas\"}", ""));
    assert_eq!((inconnu["ok"].clone(), inconnu["dire"].clone()), (false.into(), "Je ne sais pas encore faire ça.".into()));
    // confirmation d'un outil Rust (« eteindre_jarvis » pose la question ; on ne confirme pas) : l'identifiant de confirmation
    // vient du registre Rust (CONFIRMER_BASE + n, au-dessus de 1_000_000_000), pas du Python
    let q = json(http(API, "POST", "/cerveau/outil", "{\"nom\":\"eteindre_jarvis\",\"args\":{}}", ""));
    assert_eq!(q["dire"], "Tu veux vraiment que je m'éteigne ?", "{q}");
    assert!(q["confirmer"].as_u64().unwrap() > 1_000_000_000, "{q}");

    // /api/{nom} (Python) et /demander (barre simulee)
    let api = http(API, "GET", "/api/rappels", "", "").unwrap();
    assert_eq!(api.0, 200, "{}", api.1);
    assert_eq!(http(API, "GET", "/api/nexiste_pas", "", "").unwrap().0, 404);
    let rep = json(http(API, "POST", "/demander", "{\"texte\":\"bonjour jarvis\",\"source\":\"ile\"}", ""));
    assert!(rep["reponse"].as_str().unwrap().contains("tout marche tr"), "{rep}");
    assert!(recus.lock().unwrap().iter().any(|(u, c)| u == "/cerveau" && c.contains("bonjour jarvis")));
    assert_eq!(http(API, "POST", "/demander", "{}", "").unwrap().0, 400);

    // filtres Host / Origin
    let mut s = TcpStream::connect(("127.0.0.1", API)).unwrap();
    write!(s, "GET /etat HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n").unwrap();
    let mut t = String::new();
    let _ = s.read_to_string(&mut t);
    assert!(t.contains("403"), "{t}");
    assert_eq!(http(API, "GET", "/etat", "", "Origin: https://evil.example\r\n").unwrap().0, 403);
    // le jeton des API locales : sans lui ou avec un faux, 401 ; /extension et /interne ont leurs propres gardes
    assert_eq!(http_brut(API, "GET", "/etat", "", "").unwrap().0, 401, "/etat sans jeton");
    assert_eq!(http_brut(API, "POST", "/quitter", "{}", "").unwrap().0, 401, "/quitter sans jeton");
    assert_eq!(http_brut(API, "POST", "/dire", "{}", "X-Jarvis-Jeton: faux\r\n").unwrap().0, 401, "faux jeton");
    assert_eq!(http_brut(API, "GET", "/etat", "", "X-Jarvis-Jeton: jeton-api-de-test\r\n").unwrap().0, 200, "bon jeton");
    assert_eq!(http(API, "GET", "/extension", "", "").unwrap().0, 403, "/extension sans Origin chrome-extension");
    assert_eq!(http(API, "GET", "/interne/selection", "", "").unwrap().0, 403, "/interne sans jeton");

    // /selection : lue par le Python (ctx.etat.selection)
    assert_eq!(json(http(API, "POST", "/selection", "{\"type\":\"mail\",\"n\":2}", ""))["ok"], true);
    let sel = json(http(API, "GET", "/interne/selection", "", &format!("X-Jarvis-Jeton: {JETON}\r\n")));
    assert_eq!(sel["selection"]["n"], 2);

    // WebSocket de l'extension : un client factice ; le module Python « media » lui envoie une commande
    let flux = TcpStream::connect(("127.0.0.1", API)).unwrap();
    let mut requete = tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{API}/extension")).unwrap();
    requete.headers_mut().insert("Origin", "chrome-extension://abcdef".parse().unwrap());
    let (mut ws, reponse) = tungstenite::client(requete, flux).expect("poignee de main WebSocket");
    assert_eq!(reponse.status().as_u16(), 101);
    let commandes: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
    let c2 = commandes.clone();
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(50)));
    ws.send(tungstenite::Message::text("{\"type\":\"bonjour\",\"version\":\"test\"}")).unwrap();
    let fil = std::thread::spawn(move || {
        let fin = Instant::now() + Duration::from_secs(40);
        while Instant::now() < fin {
            match ws.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    eprintln!("CLIENT recu {t}");
                    let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
                    if v["commande"].is_string() {
                        c2.lock().unwrap().push(v.clone());
                        let _ = ws.send(tungstenite::Message::text(serde_json::json!({"type": "reponse", "id": v["id"], "ok": true}).to_string()));
                        return;
                    }
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => {
                    eprintln!("CLIENT erreur {e}");
                    return;
                }
            }
        }
    });
    assert!(attendre(5, || json(http(API, "GET", "/etat", "", ""))["extension"] == true), "l'extension doit apparaitre connectee");
    let av = json(http(API, "POST", "/cerveau/outil", "{\"nom\":\"media\",\"args\":{\"action\":\"avancer\",\"valeur\":10}}", ""));
    assert!(av["dire"].as_str().unwrap().contains("J'avance de 10 secondes"), "la reponse de l'extension doit revenir : {av}");
    fil.join().unwrap();
    let c = commandes.lock().unwrap().clone();
    assert_eq!(c.len(), 1);
    assert_eq!((c[0]["commande"].clone(), c[0]["action"].clone()), ("video".into(), "avancer".into()), "{:?}", c);

    // /couper-voix : JarvisVoix s'arrete (code 4) et le Python de secours avec lui
    assert!(http(API, "POST", "/couper-voix", "{}", "").is_some_and(|r| r.0 == 200));
    let code = sortie_de(&mut voix, 20);
    assert_eq!(code, Some(Some(4)), "JarvisVoix doit sortir avec 4");
    assert!(attendre(15, || http(SECOURS, "GET", "/interne/ping", "", "").is_none()), "le Python de secours doit s'arreter avec JarvisVoix");
    drop(garde);
    let _ = std::fs::remove_dir_all(&tmp);
}
