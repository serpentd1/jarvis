//! Appels aux outils de la barre (barre\src\pouvoirs.rs, API locale 47802) : ce que faisait `pc_rust.py`.
//! `POST /outil` {nom, args} -> `{ok, dire, pour_ia?, confirmer?}` ; `POST /outil/confirmer` {id, oui}.

use jarvis_registre::{Ctx, Resultat};
use serde_json::{Value, json};
use std::time::Duration;

/// Delai de reponse des outils de la barre (certains durent : PowerShell, rangement…), comme `timeout=330`.
pub const DELAI: Duration = Duration::from_secs(330);

/// `POST /outil` : la reponse JSON de la barre, ou None si elle ne repond pas.
pub fn appeler_brut(ctx: &Ctx, nom: &str, args: &Value) -> Option<Value> {
    ctx.barre().post_delai("/outil", &json!({"nom": nom, "args": args}), DELAI)
}

/// `POST /outil/confirmer` : la reponse JSON de la barre (oui ou non), ou None.
pub fn confirmer_brut(ctx: &Ctx, id: u64, oui: bool) -> Option<Value> {
    ctx.barre().post_delai("/outil/confirmer", &json!({"id": id, "oui": oui}), DELAI)
}

/// Un `{ok, dire, pour_ia, confirmer}` de la barre devient un [`Resultat`] (`_resultat` de pc_rust.py).
/// Si la barre pose une question, `annuler` est dit quand l'utilisateur repond « non ».
pub fn en_resultat(ctx: &Ctx, r: &Value, annuler: &str) -> Resultat {
    let ok = r["ok"].as_bool().unwrap_or(false);
    let dire = match r["dire"].as_str() {
        Some(d) if !d.is_empty() => d.to_string(),
        _ => if ok { "C'est fait." } else { "Ça n'a pas marché." }.to_string(),
    };
    if let Some(id) = r["confirmer"].as_u64().filter(|i| *i != 0) {
        let ctx = ctx.clone();
        return Resultat::question(dire, annuler, move || match confirmer_brut(&ctx, id, true) {
            Some(r) => en_resultat(&ctx, &r, "D'accord, je ne touche à rien."),
            None => Resultat::echec("La barre de Jarvis ne répond pas."),
        });
    }
    let mut res = if ok { Resultat::dire(dire) } else { Resultat::echec(dire) };
    if let Some(p) = r["pour_ia"].as_str().filter(|p| !p.is_empty()) {
        res = res.avec_pour_ia(p);
    }
    res
}

/// Appelle un outil de la barre et rend son resultat ; `absente` est dit si la barre ne repond pas.
pub fn appeler(ctx: &Ctx, nom: &str, args: &Value, absente: &str) -> Resultat {
    match appeler_brut(ctx, nom, args) {
        Some(r) => en_resultat(ctx, &r, "D'accord, je ne touche à rien."),
        None => Resultat::echec(absente),
    }
}

#[cfg(test)]
pub mod faux {
    //! Une fausse barre HTTP (127.0.0.1, ports 47820 a 47829 seulement) pour les tests : repond avec des JSON
    //! prepares et garde les requetes recues.
    use serde_json::Value;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    pub struct FausseBarre {
        pub requetes: Arc<Mutex<Vec<(String, Value)>>>,
    }

    /// `reponses` : (chemin, JSON rendu). Un chemin inconnu rend 404.
    pub fn demarrer(port: u16, reponses: Vec<(&'static str, Value)>) -> FausseBarre {
        let ecoute = TcpListener::bind(("127.0.0.1", port)).expect("port de test occupe");
        let requetes = Arc::new(Mutex::new(Vec::new()));
        let r2 = requetes.clone();
        std::thread::spawn(move || {
            for flux in ecoute.incoming() {
                let Ok(mut s) = flux else { break };
                let mut brut = Vec::new();
                let mut tampon = [0u8; 4096];
                loop {
                    let n = s.read(&mut tampon).unwrap_or(0);
                    brut.extend_from_slice(&tampon[..n]);
                    let t = String::from_utf8_lossy(&brut).to_string();
                    if let Some(i) = t.find("\r\n\r\n") {
                        let long: usize = t[..i].to_lowercase().split("content-length:").nth(1).and_then(|x| x.lines().next()).and_then(|x| x.trim().parse().ok()).unwrap_or(0);
                        if brut.len() >= i + 4 + long {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let t = String::from_utf8_lossy(&brut).to_string();
                let chemin = t.split_whitespace().nth(1).unwrap_or("").to_string();
                let corps: Value = t.split("\r\n\r\n").nth(1).and_then(|c| serde_json::from_str(c).ok()).unwrap_or(Value::Null);
                r2.lock().unwrap().push((chemin.clone(), corps));
                let (code, rep) = match reponses.iter().find(|(c, _)| *c == chemin) {
                    Some((_, v)) => (200, v.to_string()),
                    None => (404, "{}".to_string()),
                };
                let _ = s.write_all(format!("HTTP/1.0 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rep}", rep.len()).as_bytes());
            }
        });
        FausseBarre { requetes }
    }
}
