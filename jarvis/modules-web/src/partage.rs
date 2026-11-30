//! Ce que les modules de ce lot se partagent (en Python : des attributs posés sur `ctx`), et quelques
//! passerelles vers le reste de Jarvis.

use jarvis_registre::{Ctx, Resultat, normaliser};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `ctx.concentration_jusqua` : fin du mode concentration (secondes depuis 1970), 0 = pas de concentration.
/// Écrit par concentration.rs, lu par annonces.rs.
static CONCENTRATION_JUSQUA: Mutex<f64> = Mutex::new(0.0);

pub fn concentration_jusqua() -> f64 {
    *CONCENTRATION_JUSQUA.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn definir_concentration_jusqua(t: f64) {
    *CONCENTRATION_JUSQUA.lock().unwrap_or_else(|e| e.into_inner()) = t;
}

/// `time.time()`
pub fn maintenant_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Un JSON de réponse est-il « vrai » comme en Python (objet non vide, texte non vide, nombre non nul…) ?
/// La barre répond `{"ok": true, ...}` quand elle a fait l'action ; `None` quand elle est absente.
pub fn vrai(v: &Option<Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Appelle un outil par l'hôte (`POST /cerveau/outil` sur `[serveur] port`) : c'est le `reg.executer` du Python
/// pour un outil d'un AUTRE module (fermer_application, lancer_application…), Rust ou Python de secours.
/// None : l'hôte ne répond pas. Sinon `{ok, dire, confirmer?, ...}`.
pub fn outil_hote(ctx: &Ctx, nom: &str, args: Value, delai: Duration) -> Option<Value> {
    let port = match ctx.cfg_num("serveur", "port") {
        p if p >= 1.0 => p as u16,
        _ => 47801,
    };
    match jarvis_registre::http::requete("POST", port, "/cerveau/outil", Some(&json!({"nom": nom, "args": args})), &[], delai) {
        Ok((200, v)) if v.is_object() => Some(v),
        _ => None,
    }
}

/// Le `Resultat` d'un outil appelé par [`outil_hote`] (`ok`, `dire` ; `confirmer` devient une question).
pub fn resultat_de(v: &Value) -> (bool, String, bool) {
    (v["ok"].as_bool().unwrap_or(false), v["dire"].as_str().unwrap_or("").to_string(), v.get("confirmer").is_some_and(|c| !c.is_null()))
}

const MOTS_INUTILES: &[&str] = &[
    "le", "la", "les", "l", "l'", "un", "une", "application", "appli", "app", "logiciel", "jeu", "programme", "moi", "mon", "ma",
    "mes", "stp", "svp", "s'il", "te", "plait", "vous", "pour",
];
const PAS_UNE_APPLI: &[&str] = &[
    "mail", "mails", "courrier", "boite mail", "pronote", "devoirs", "notes", "emploi du temps", "agenda", "minuteur", "chrono",
    "chronometre", "alarme", "son", "volume", "video", "musique", "pause", "lecture", "meteo", "messages", "message", "conversation",

];

/// `ctx.index_applis.chercher(demande)` de applis.py : est-ce une application installée ? On lit le cache
/// `%APPDATA%\Jarvis\applis.json` que applis.py tient à jour (noms exacts ou contenus, surnoms de `[applis]`) ;
/// la recherche « floue » (difflib) du Python n'est pas reprise.
pub fn est_application(ctx: &Ctx, demande: &str) -> bool {
    let mut mots: Vec<String> = normaliser(demande).split_whitespace().map(str::to_string).collect();
    let inutile = |m: &str| MOTS_INUTILES.contains(&m);
    while mots.first().is_some_and(|m| inutile(m)) {
        mots.remove(0);
    }
    while mots.last().is_some_and(|m| inutile(m)) {
        mots.pop();
    }
    let cle = mots.join(" ");
    if cle.is_empty() || PAS_UNE_APPLI.contains(&cle.as_str()) {
        return false;
    }
    let cle = match ctx.config().get("applis").and_then(Value::as_object) {
        Some(alias) => alias.iter().find(|(k, _)| normaliser(k) == cle).and_then(|(_, v)| v.as_str()).map(normaliser).unwrap_or(cle),
        None => cle,
    };
    let Some(liste) = std::fs::read_to_string(ctx.dossier_donnees().join("applis.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
        return false;
    };
    liste.as_array().is_some_and(|l| {
        l.iter().filter_map(|a| a["nom"].as_str()).map(normaliser).any(|n| {
            !(n.starts_with("desinstaller") || n.starts_with("uninstall"))
                && (n == cle || n.starts_with(&format!("{cle} ")) || format!(" {n} ").contains(&format!(" {cle} ")) || n.replace(' ', "") == cle.replace(' ', ""))
        })
    })
}

#[allow(dead_code)]
pub fn echec_generique() -> Resultat {
    Resultat::echec("Désolé, ça n'a pas marché.")
}

#[cfg(test)]
pub mod faux {
    //! Un faux serveur HTTP local (barre ou hôte) pour les tests : répond le même JSON à tout et garde les requêtes.
    use serde_json::Value;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub type Journal = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// `reponse(methode, chemin, corps)` -> JSON. Le fil tourne jusqu'à la fin du processus de test.
    pub fn demarrer(port: u16, reponse: impl Fn(&str, &str, &Value) -> Value + Send + Sync + 'static) -> Journal {
        let journal: Journal = Arc::new(Mutex::new(Vec::new()));
        let j = journal.clone();
        let ecoute = TcpListener::bind(("127.0.0.1", port)).expect("port de test occupé");
        std::thread::spawn(move || {
            for flux in ecoute.incoming().flatten() {
                let mut flux = flux;
                let mut brut = Vec::new();
                let mut tampon = [0u8; 4096];
                loop {
                    let Ok(n) = flux.read(&mut tampon) else { break };
                    if n == 0 {
                        break;
                    }
                    brut.extend_from_slice(&tampon[..n]);
                    let texte = String::from_utf8_lossy(&brut).to_string();
                    if let Some(fin) = texte.find("\r\n\r\n") {
                        let longueur = texte[..fin].lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        if brut.len() >= fin + 4 + longueur {
                            break;
                        }
                    }
                }
                let texte = String::from_utf8_lossy(&brut).to_string();
                let mut ligne = texte.lines().next().unwrap_or("").split_whitespace();
                let (methode, chemin) = (ligne.next().unwrap_or("").to_string(), ligne.next().unwrap_or("").to_string());
                let corps: Value = texte.split("\r\n\r\n").nth(1).and_then(|c| serde_json::from_str(c).ok()).unwrap_or(Value::Null);
                let rep = reponse(&methode, &chemin, &corps);
                j.lock().unwrap().push((methode, chemin, corps));
                let c = rep.to_string();
                let _ = flux.write_all(format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{c}", c.len()).as_bytes());
            }
        });
        journal
    }
}

/// Pendant les tests : ce qui aurait été ouvert ou lancé (rien ne l'est pour de vrai).
#[cfg(test)]
pub static OUVERTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Verrou des tests qui touchent au mode concentration (état partagé du processus).
#[cfg(test)]
pub static VERROU_CONCENTRATION: Mutex<()> = Mutex::new(());

/// `os.startfile(cible)` : ouvre une adresse ou un fichier avec le programme par défaut de Windows.
pub fn ouvrir_systeme(cible: &str) {
    #[cfg(test)]
    {
        OUVERTS.lock().unwrap().push(format!("startfile {cible}"));
    }
    #[cfg(not(test))]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let large = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        unsafe {
            ShellExecuteW(std::ptr::null_mut(), large("open").as_ptr(), large(cible).as_ptr(), std::ptr::null(), std::ptr::null(), 1);
        }
    }
}

/// `subprocess.Popen([programme, *arguments])`, sans attendre.
pub fn lancer_processus(programme: &str, arguments: &[&str]) {
    #[cfg(test)]
    {
        OUVERTS.lock().unwrap().push(format!("lancer {programme} {}", arguments.join(" ")));
    }
    #[cfg(not(test))]
    {
        let _ = std::process::Command::new(programme).args(arguments).spawn();
    }
}
