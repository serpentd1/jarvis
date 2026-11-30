#![cfg(feature = "ecoute-reelle")]
//! Test reel sans micro : un WAV « Hey Jarvis, quelle heure est-il » (System.Speech, voir WAV_TEST ou
//! %TEMP%\jv-wav\hey.wav) est injecte dans la vraie ecoute de JarvisVoix, passe par la fausse barre (47802)
//! et la bouche (reelle si `parole-reelle`, volume 0 ; sinon factice). Affiche la memoire privee de JarvisVoix.
//! Lancer : cargo test --release --features ecoute-reelle --test reel -- --nocapture

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn http(port: u16, methode: &str, chemin: &str, corps: &str) -> Option<(u16, String)> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
    // le jeton des API locales (celui de %APPDATA%\Jarvis, que JarvisVoix cree au demarrage)
    let jeton = jarvis_registre::jeton::lire().map(|j| format!("X-Jarvis-Jeton: {j}\r\n")).unwrap_or_default();
    write!(s, "{methode} {chemin} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{jeton}Content-Length: {}\r\nConnection: close\r\n\r\n{corps}", corps.len()).ok()?;
    let mut t = Vec::new();
    s.read_to_end(&mut t).ok()?;
    let t = String::from_utf8_lossy(&t).to_string();
    Some((t.split_whitespace().nth(1)?.parse().ok()?, t.split("\r\n\r\n").nth(1).unwrap_or("").to_string()))
}

fn attendre<F: FnMut() -> bool>(s: u64, mut f: F) -> bool {
    let fin = Instant::now() + Duration::from_secs(s);
    while Instant::now() < fin {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn ram_mo(pid: u32) -> String {
    let o = Command::new("powershell").args(["-NoProfile", "-Command", &format!("[math]::Round((Get-Process -Id {pid}).PrivateMemorySize64/1MB,1)")]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn wav_injecte_vers_la_barre_et_la_bouche() {
    let wav = PathBuf::from(std::env::var("WAV_TEST").unwrap_or_else(|_| format!("{}/jv-wav/hey.wav", std::env::temp_dir().display())));
    if !wav.is_file() || http(47802, "GET", "/etat", "").is_some() {
        eprintln!("test ignore : WAV absent ou port 47802 occupe");
        return;
    }
    let jarvis = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let tmp = std::env::temp_dir().join(format!("jv-reel-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let config = tmp.join("config.toml");
    std::fs::write(&config, "[general]\nphrase_demarrage = \"\"\n[voix]\nvolume = 0.0\n[micro]\nconversation = 0\nconversation_continue = false\nattente_debut = 3\n").unwrap();

    let recus: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let barre = tiny_http::Server::http("127.0.0.1:47802").unwrap();
    let r2 = recus.clone();
    std::thread::spawn(move || {
        for mut req in barre.incoming_requests() {
            let mut corps = String::new();
            let _ = req.as_reader().read_to_string(&mut corps);
            let url = req.url().to_string();
            r2.lock().unwrap().push((url.clone(), corps));
            if url == "/cerveau" {
                let flux = "{\"phrase\":\"Il est exactement midi, tout va bien.\"}\n{\"fin\":true,\"reponse\":\"Il est exactement midi, tout va bien.\",\"reste\":\"\",\"suivi\":false}\n";
                let _ = req.respond(tiny_http::Response::from_data(flux.as_bytes().to_vec()));
            } else {
                let _ = req.respond(tiny_http::Response::from_string("{\"ok\":true}"));
            }
        }
    });
    let mut voix = Command::new(env!("CARGO_BIN_EXE_JarvisVoix"))
        .arg("--dossier").arg(&jarvis)
        .env("JARVIS_CONFIG", &config)
        .env("JARVIS_SANS_MICRO", "1")
        .env("JARVIS_FACTICE_DIT", tmp.join("dit.txt"))
        .env("JARVIS_VOIX_LOG", tmp.join("voix.log"))
        .env("JARVIS_VOIX_INSTANCE", "-reel")
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().unwrap();
    let pid = voix.id();
    let resultat = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(attendre(60, || http(47801, "GET", "/etat", "").is_some()), "JarvisVoix ne demarre pas");
        std::thread::sleep(Duration::from_secs(3));
        println!("RAM privee JarvisVoix au repos : {} Mo", ram_mo(pid));
        let (code, r) = http(47801, "POST", "/injecter", &format!("{{\"chemin\":{}}}", serde_json::to_string(&wav.to_string_lossy()).unwrap())).unwrap();
        assert_eq!(code, 200, "{r}");
        assert!(attendre(60, || recus.lock().unwrap().iter().any(|(u, c)| u == "/cerveau" && c.to_lowercase().contains("quelle heure"))),
            "la barre n'a pas recu la phrase ; journal : {}", std::fs::read_to_string(tmp.join("voix.log")).unwrap_or_default());
        let c = recus.lock().unwrap().iter().find(|(u, _)| u == "/cerveau").unwrap().1.clone();
        println!("texte envoye a la barre : {}", serde_json::from_str::<serde_json::Value>(&c).unwrap()["texte"]);
        assert!(attendre(30, || recus.lock().unwrap().iter().any(|(u, c)| u == "/jarvis" && c.contains("\"parle\"") && c.contains("midi"))), "la bouche n'a pas parle");
        println!("RAM privee JarvisVoix pendant/apres la parole (STT charge) : {} Mo", ram_mo(pid));
        std::thread::sleep(Duration::from_secs(3));
        println!("RAM privee JarvisVoix, voix finie : {} Mo", ram_mo(pid));
    }));
    let _ = voix.kill();
    let log = std::fs::read_to_string(tmp.join("voix.log")).unwrap_or_default();
    println!("--- journal ---\n{log}");
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = resultat {
        std::panic::resume_unwind(e);
    }
}
