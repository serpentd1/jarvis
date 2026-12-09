//! Listes de modèles : récupérées chez chaque fournisseur, mises en cache (modeles.json), avec une liste statique de secours.
//!
//! - compatibles OpenAI (NVIDIA, OpenAI, Groq, Mistral, DeepSeek, OpenRouter, GitHub Models, LM Studio) : `GET /models` ;
//! - Anthropic : `GET /v1/models` ; Gemini : `GET /v1beta/models` ; Ollama : `GET /api/tags`.
//! L'analyse des réponses (fonctions `analyser_*`) est pure : elle est testée sans réseau.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::stockage;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    OpenAi,
    Anthropic,
    Gemini,
    Ollama,
}

pub fn format_pour(id: &str) -> Format {
    match id {
        "anthropic" => Format::Anthropic,
        "gemini" => Format::Gemini,
        "ollama" => Format::Ollama,
        _ => Format::OpenAi,
    }
}

/// L'adresse de la liste, d'après l'adresse de base du fournisseur.
pub fn url_liste(id: &str, base: &str, url_modeles: &str) -> String {
    if !url_modeles.is_empty() {
        return url_modeles.to_string();
    }
    let base = base.trim_end_matches('/');
    match format_pour(id) {
        Format::Anthropic => format!("{base}/models?limit=1000"),
        Format::Gemini => "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000".to_string(),
        Format::Ollama => format!("{}/api/tags", base.trim_end_matches("/v1")),
        Format::OpenAi => format!("{base}/models"),
    }
}

fn texte_de<'a>(m: &'a Value, champs: &[&str]) -> Option<&'a str> {
    champs.iter().find_map(|c| m.get(*c).and_then(|x| x.as_str()))
}

/// OpenAI et compatibles : `{"data":[{"id":…}]}` (ou un tableau direct, comme le catalogue de GitHub Models).
pub fn analyser_openai(v: &Value) -> Vec<String> {
    let liste = v.get("data").or_else(|| v.get("models")).unwrap_or(v);
    liste.as_array().map(|a| a.iter().filter_map(|m| texte_de(m, &["id", "name"])).map(|s| s.trim_start_matches("models/").to_string()).collect()).unwrap_or_default()
}

/// Anthropic : `{"data":[{"id":"claude-…","display_name":…}]}`.
pub fn analyser_anthropic(v: &Value) -> Vec<String> {
    v.get("data").and_then(|d| d.as_array()).map(|a| a.iter().filter_map(|m| texte_de(m, &["id"])).map(String::from).collect()).unwrap_or_default()
}

/// Gemini : `{"models":[{"name":"models/gemini-…","supportedGenerationMethods":["generateContent",…]}]}`.
pub fn analyser_gemini(v: &Value) -> Vec<String> {
    v.get("models")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .filter(|m| m.get("supportedGenerationMethods").and_then(|s| s.as_array()).is_none_or(|s| s.iter().any(|x| x.as_str() == Some("generateContent"))))
                .filter_map(|m| texte_de(m, &["name"]))
                .map(|s| s.trim_start_matches("models/").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Ollama : `{"models":[{"name":"llama3.2:3b"}]}`.
pub fn analyser_ollama(v: &Value) -> Vec<String> {
    v.get("models").and_then(|d| d.as_array()).map(|a| a.iter().filter_map(|m| texte_de(m, &["name", "model"])).map(String::from).collect()).unwrap_or_default()
}

pub fn analyser(f: Format, v: &Value) -> Vec<String> {
    let mut ids = match f {
        Format::OpenAi => analyser_openai(v),
        Format::Anthropic => analyser_anthropic(v),
        Format::Gemini => analyser_gemini(v),
        Format::Ollama => analyser_ollama(v),
    };
    if f != Format::Anthropic {
        ids.sort();
    }
    ids.dedup();
    ids
}

const NON_CHAT: [&str; 17] =
    ["embed", "rerank", "whisper", "tts", "dall-e", "moderation", "guard", "clip", "reward", "speech", "transcri", "stable-diffusion", "-image", "imagen", "retriev", "safety", "parse"];

/// Faux pour les modèles qui ne sont pas des modèles de discussion (embeddings, voix, images, modération…).
pub fn est_chat(id: &str) -> bool {
    let m = id.to_lowercase();
    !NON_CHAT.iter().any(|x| m.contains(x))
}

/// Pour le choix d'un modèle PAR DÉFAUT : en plus, pas de modèle de vision / multimodal spécialisé.
pub fn est_defaut_possible(id: &str) -> bool {
    let m = id.to_lowercase();
    est_chat(id) && !["vision", "-vl", "vlm", "vila", "paligemma", "kosmos", "neva", "fuyu", "deplot", "ocr", "-audio", "omni", "-code-", "starcoder", "calibration"].iter().any(|x| m.contains(x))
}

/// Les modèles de discussion d'une liste brute.
pub fn filtrer_chat(liste: &[String]) -> Vec<String> {
    liste.iter().filter(|m| est_chat(m)).cloned().collect()
}

/// Choisit le modèle par défaut parmi les modèles RÉELLEMENT listés : un modèle de chat « instruct », jamais d'embedding ni de vision.
/// `statique` : le modèle par défaut codé en dur (gardé s'il est dans la liste).
pub fn choisir_defaut(id: &str, liste: &[String], statique: &str) -> Option<String> {
    let candidats: Vec<&String> = liste.iter().filter(|m| est_defaut_possible(m)).collect();
    if candidats.is_empty() {
        return None;
    }
    if !statique.is_empty() && candidats.iter().any(|m| m.as_str() == statique) {
        return Some(statique.to_string());
    }
    let preferes: &[&str] = match id {
        "nvidia" => &["llama-3.3-70b-instruct", "llama-3.1-70b-instruct", "llama-3.1-405b-instruct", "nemotron-70b-instruct", "mistral-large", "qwen2.5-72b-instruct", "llama-3.1-8b-instruct"],
        "anthropic" => &["sonnet", "haiku", "opus"],
        "gemini" => &["gemini-2.0-flash", "flash", "pro"],
        _ => &[],
    };
    for p in preferes {
        if let Some(m) = candidats.iter().find(|m| m.to_lowercase().contains(p)) {
            return Some((*m).clone());
        }
    }
    // à défaut : un modèle « instruct » / « chat », puis le premier
    candidats
        .iter()
        .find(|m| {
            let l = m.to_lowercase();
            l.contains("instruct") || l.contains("-chat") || l.ends_with("chat")
        })
        .or(candidats.first())
        .map(|m| (*m).clone())
}

/// Liste statique de secours quand le fournisseur ne répond pas et qu'aucun cache n'existe.
pub fn statique(id: &str) -> Vec<String> {
    let l: &[&str] = match id {
        "nvidia" => &["meta/llama-3.3-70b-instruct", "meta/llama-3.1-70b-instruct", "meta/llama-3.1-8b-instruct", "mistralai/mistral-large-2-instruct", "nvidia/llama-3.1-nemotron-70b-instruct"],
        "anthropic" => &["claude-sonnet-4-5", "claude-haiku-4-5", "claude-opus-4-1"],
        "openai" => &["gpt-4o-mini", "gpt-4o", "gpt-4.1-mini", "gpt-4.1"],
        "gemini" => &["gemini-2.0-flash", "gemini-2.5-flash", "gemini-2.5-pro"],
        "groq" => &["llama-3.3-70b-versatile", "llama-3.1-8b-instant"],
        "mistral" => &["mistral-small-latest", "mistral-large-latest"],
        "deepseek" => &["deepseek-chat", "deepseek-reasoner"],
        "openrouter" => &["openrouter/auto"],
        "github" => &["openai/gpt-4.1-mini", "openai/gpt-4.1"],
        _ => &[],
    };
    l.iter().map(|s| s.to_string()).collect()
}

// ---------------------------------------------------------------- cache JSON

const FICHIER: &str = "modeles.json";

fn cache() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(stockage::charger_json::<HashMap<String, Vec<String>>>(FICHIER).unwrap_or_default()))
}

/// La liste en cache d'un fournisseur (aucune requête).
pub fn en_cache(id: &str) -> Option<Vec<String>> {
    cache().lock().ok().and_then(|c| c.get(id).cloned()).filter(|l| !l.is_empty())
}

pub fn enregistrer_cache(id: &str, liste: &[String]) {
    if let Ok(mut c) = cache().lock() {
        c.insert(id.to_string(), liste.to_vec());
        stockage::enregistrer_json(FICHIER, &*c);
    }
}

/// La liste à afficher : cache, sinon liste statique.
pub fn liste_ou_secours(id: &str) -> Vec<String> {
    en_cache(id).unwrap_or_else(|| statique(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn analyse_openai_et_catalogue_github() {
        let v = json!({"data": [{"id": "gpt-4o"}, {"id": "gpt-4o-mini"}, {"id": "text-embedding-3-small"}]});
        let l = analyser(Format::OpenAi, &v);
        assert_eq!(l, vec!["gpt-4o", "gpt-4o-mini", "text-embedding-3-small"]);
        assert_eq!(filtrer_chat(&l), vec!["gpt-4o", "gpt-4o-mini"]);
        let gh = json!([{"id": "openai/gpt-4.1"}, {"id": "meta/llama-3.3"}]);
        assert_eq!(analyser_openai(&gh).len(), 2);
    }

    #[test]
    fn analyse_anthropic_gemini_ollama() {
        let a = json!({"data": [{"id": "claude-sonnet-4-5", "display_name": "x"}, {"id": "claude-haiku-4-5"}]});
        assert_eq!(analyser(Format::Anthropic, &a), vec!["claude-sonnet-4-5", "claude-haiku-4-5"]);
        let g = json!({"models": [{"name": "models/gemini-2.0-flash", "supportedGenerationMethods": ["generateContent"]}, {"name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"]}]});
        assert_eq!(analyser(Format::Gemini, &g), vec!["gemini-2.0-flash"]);
        let o = json!({"models": [{"name": "llama3.2:3b"}, {"name": "nomic-embed-text:latest"}]});
        let l = analyser(Format::Ollama, &o);
        assert_eq!(l.len(), 2);
        assert_eq!(filtrer_chat(&l), vec!["llama3.2:3b"]);
        assert!(analyser(Format::OpenAi, &json!({"erreur": 1})).is_empty());
    }

    #[test]
    fn adresses_des_listes() {
        assert_eq!(url_liste("ollama", "http://127.0.0.1:11434/v1", ""), "http://127.0.0.1:11434/api/tags");
        assert_eq!(url_liste("nvidia", "https://integrate.api.nvidia.com/v1", ""), "https://integrate.api.nvidia.com/v1/models");
        assert!(url_liste("gemini", "x", "").contains("/v1beta/models"));
        assert_eq!(url_liste("github", "x", "https://models.github.ai/catalog/models"), "https://models.github.ai/catalog/models");
    }

    #[test]
    fn defaut_nvidia_est_un_modele_de_chat_instruct() {
        let l: Vec<String> = [
            "nvidia/nv-embedqa-e5-v5",
            "nvidia/llama-3.2-nv-embedqa-1b-v2",
            "meta/llama-3.2-11b-vision-instruct",
            "nvidia/vila",
            "microsoft/phi-3-vision-128k-instruct",
            "meta/llama-3.1-8b-instruct",
            "meta/llama-3.3-70b-instruct",
            "nvidia/nemotron-4-340b-reward",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(choisir_defaut("nvidia", &l, "").as_deref(), Some("meta/llama-3.3-70b-instruct"));
        // un défaut statique présent dans la liste est conservé, mais pas s'il s'agit d'un modèle de vision
        assert_eq!(choisir_defaut("nvidia", &l, "meta/llama-3.1-8b-instruct").as_deref(), Some("meta/llama-3.1-8b-instruct"));
        assert_ne!(choisir_defaut("nvidia", &l, "meta/llama-3.2-11b-vision-instruct").as_deref(), Some("meta/llama-3.2-11b-vision-instruct"));
        // que des embeddings et de la vision : aucun défaut
        let mauvais: Vec<String> = ["nvidia/nv-embedqa-e5-v5", "nvidia/vila"].iter().map(|s| s.to_string()).collect();
        assert_eq!(choisir_defaut("nvidia", &mauvais, ""), None);
    }

    #[test]
    fn secours_statique() {
        assert!(statique("nvidia").iter().all(|m| est_defaut_possible(m)));
        assert!(statique("ollama").is_empty());
    }
}
