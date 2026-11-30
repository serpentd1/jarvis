//! Le lien avec l'IA (equivalent de `core/ollama.py`) : Jarvis demande a la barre (`POST /ia/discuter`, 47802) ;
//! si la barre ne repond pas, retombe sur Ollama directement (secours). Prive au crate.

use jarvis_registre::{Ctx, http};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Une reponse peut prendre du temps (modele lent, reseau) : 130 s comme `BARRE_DELAI` en Python.
const BARRE_DELAI: Duration = Duration::from_secs(130);

/// Le port de la barre, lu dans `[givre] url` (defaut 47802), comme `Ctx`.
pub fn port_barre(ctx: &Ctx) -> u16 {
    ctx.cfg_txt("givre", "url").rsplit(':').next().and_then(|p| p.trim_matches('/').parse().ok()).unwrap_or(47802)
}

fn think() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?s)<think>.*?</think>").unwrap())
}

/// Retire les blocs `<think>` et les blancs ; None si rien ne reste.
pub fn nettoyer_reflexion(texte: &str) -> Option<String> {
    let t = think().replace_all(texte, "");
    let t = t.trim();
    if t.is_empty() { None } else { Some(t.to_string()) }
}

/// Une question simple a l'IA, sans outils (resumes, explications, lecture d'image). `messages` : les messages au
/// format Ollama ; les images vont dans `{"images": [base64]}`. Renvoie le texte, ou None.
pub fn discuter(ctx: &Ctx, messages: &[Value], temperature: f64, max_mots: i64, json_seulement: bool) -> Option<String> {
    let corps = json!({"messages": messages, "temperature": temperature, "max_mots": max_mots, "json": json_seulement, "outils": []});
    let debut = Instant::now();
    match http::requete("POST", port_barre(ctx), "/ia/discuter", Some(&corps), &[], BARRE_DELAI) {
        Ok((404, _)) => {
            ctx.avert("La barre ne connait pas encore /ia/discuter (version trop ancienne ?) : Ollama en secours.");
            discuter_ollama(ctx, messages, temperature, max_mots, json_seulement)
        }
        Ok((_, j)) => {
            if j.is_null() {
                ctx.erreur("La barre a renvoye une reponse illisible.");
                return None;
            }
            if j["ok"].as_bool().unwrap_or(false) || j["ok"].as_i64().unwrap_or(0) != 0 {
                return nettoyer_reflexion(j["texte"].as_str().unwrap_or(""));
            }
            ctx.avert(&format!("IA (barre) : {}", j["erreur"].as_str().unwrap_or("pas de reponse")));
            None
        }
        Err(e) => {
            let coupee = matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::NotConnected)
                || (e.kind() == ErrorKind::TimedOut && debut.elapsed() < Duration::from_secs(2));
            if coupee {
                ctx.info("La barre ne repond pas : j'interroge Ollama directement.");
                discuter_ollama(ctx, messages, temperature, max_mots, json_seulement)
            } else {
                ctx.erreur("La barre (discuter) n'a pas repondu a temps");
                None
            }
        }
    }
}

/// Secours : Ollama directement (ancien comportement).
fn discuter_ollama(ctx: &Ctx, messages: &[Value], temperature: f64, max_mots: i64, json_seulement: bool) -> Option<String> {
    let url = ctx.cfg_txt("cerveau", "ollama_url");
    if url.is_empty() {
        return None;
    }
    let mut corps = json!({
        "model": ctx.cfg_txt("cerveau", "modele"), "messages": messages, "stream": false, "think": false,
        "keep_alive": ctx.cfg("cerveau", "garder_en_memoire").cloned().unwrap_or(Value::Null),
        "options": {"temperature": temperature, "num_ctx": ctx.cfg_num("cerveau", "contexte") as i64, "num_predict": max_mots}});
    if json_seulement {
        corps["format"] = json!("json");
    }
    let rep = ureq::post(&format!("{}/api/chat", url.trim_end_matches('/'))).timeout(Duration::from_secs(120)).send_json(corps);
    match rep.ok().and_then(|r| r.into_json::<Value>().ok()) {
        Some(j) => nettoyer_reflexion(j["message"]["content"].as_str().unwrap_or("")),
        None => {
            ctx.erreur("Ollama (discuter) : pas de reponse");
            None
        }
    }
}

/// `GET /ia/etat` de la barre : le mode « ultra performant » (cle NVIDIA) est-il actif ?
pub fn mode_puissant(ctx: &Ctx) -> bool {
    http::requete("GET", port_barre(ctx), "/ia/etat", None, &[], Duration::from_secs(2)).ok().is_some_and(|(_, j)| j["puissant"].as_bool().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retire_la_reflexion() {
        assert_eq!(nettoyer_reflexion("<think>hmm\nbof</think>  Salut ").as_deref(), Some("Salut"));
        assert_eq!(nettoyer_reflexion("<think>x</think>"), None);
    }
}
