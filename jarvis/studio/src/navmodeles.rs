//! Navigateur de modèles, partie données : fiche riche d'un modèle (classification, prix, contexte), analyse des réponses de
//! chaque API, cache JSON, classement « Recommandé pour l'agent » et test « Bonjour ».
//! Tout ce qui est analyse est pur (testé sans réseau).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fournisseurs::{Flux, Fournisseur, Requete};
use crate::modeles::Format;
use crate::reflexion::Niveau;
use crate::stockage;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct InfoModele {
    pub id: String,
    pub nom: String,
    pub editeur: String,
    /// Modèle de discussion (faux : embedding, reranker, voix, image, modération…).
    pub chat: bool,
    pub raisonnement: bool,
    pub code: bool,
    pub vision: bool,
    pub outils: bool,
    pub gratuit: bool,
    /// Fenêtre de contexte en tokens (0 = inconnue).
    pub contexte: u64,
    /// Prix en dollars par million de tokens, quand l'API les donne.
    pub prix_entree: Option<f64>,
    pub prix_sortie: Option<f64>,
    /// Ligne de détail (Ollama : paramètres, quantification, taille).
    pub detail: String,
}

// ---------------------------------------------------------------- classification par l'identifiant

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Classes {
    pub chat: bool,
    pub raisonnement: bool,
    pub code: bool,
    pub vision: bool,
    pub outils: bool,
}

const NON_CHAT: [&str; 26] = [
    "embed", "rerank", "retriev", "whisper", "tts", "dall-e", "moderation", "guard", "clip", "reward", "speech", "transcri", "stable-diffusion", "-image", "imagen", "safety", "parse", "parakeet", "canary",
    "-bge", "bge-", "nv-rerank", "text-to-image", "-asr", "audio-", "sora",
];

/// Classification heuristique d'après l'identifiant seul (les métadonnées de l'API, quand il y en a, la corrigent ensuite).
pub fn classer(id: &str) -> Classes {
    let m = id.to_lowercase();
    let a = |l: &[&str]| l.iter().any(|x| m.contains(x));
    let chat = !a(&NON_CHAT);
    let vision = chat && (a(&["vision", "-vl", "vl-", "vila", "vlm", "llava", "pixtral", "paligemma", "neva", "kosmos", "gpt-4o", "gpt-4.1", "gpt-5", "claude", "gemini", "multimodal", "llama-4", "-omni", "mistral-small-3", "gemma-3", "gemma3", "gemma-4", "gemma4"]) || m.starts_with("gemma-3") );
    let code = chat && a(&["coder", "codestral", "code", "starcoder", "devstral", "codellama"]);
    let raisonnement = chat
        && (a(&["r1", "reason", "think", "qwq", "magistral", "gpt-oss", "deepseek-v4", "nemotron-3", "kimi-k", "glm-5", "gpt-5", "opus", "sonnet", "-pro"])
            || m.starts_with("o1")
            || m.starts_with("o3")
            || m.starts_with("o4")
            || m.contains("/o3")
            || m.contains("/o4"));
    let outils = chat
        && !a(&["base", "-vl", "vila", "neva", "paligemma", "kosmos", "ocr"])
        && a(&[
            "instruct", "chat", "gpt", "claude", "gemini", "qwen", "mistral", "llama-3.1", "llama-3.3", "llama-4", "llama3.1", "llama3.3", "deepseek", "nemotron", "kimi", "glm", "granite", "command", "devstral", "magistral", "phi4",
            "phi-4", "gemma4", "gemma-4",
        ]);
    Classes { chat, raisonnement, code, vision, outils }
}

/// Taille déduite de l'identifiant : « 550B », « 120B-A12B », « 70B »…
pub fn taille_params(id: &str) -> Option<String> {
    let m = id.to_lowercase();
    let c: Vec<char> = m.chars().collect();
    let mut trouve: Vec<String> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_digit() && (i == 0 || !c[i - 1].is_ascii_alphanumeric() || (i >= 1 && (c[i - 1] == 'a' || c[i - 1] == 'e') && (i < 2 || !c[i - 2].is_ascii_alphabetic()))) {
            let deb = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && c[i] == 'b' && (i + 1 == c.len() || !c[i + 1].is_ascii_alphabetic()) {
                let nombre: String = c[deb..i].iter().collect();
                let actif = deb >= 1 && c[deb - 1] == 'a' && (deb < 2 || !c[deb - 2].is_ascii_alphabetic());
                if actif {
                    if let Some(d) = trouve.last_mut() {
                        d.push_str(&format!("-A{nombre}B"));
                    }
                } else if nombre.parse::<f64>().map(|v| v >= 0.5).unwrap_or(false) {
                    trouve.push(format!("{nombre}B"));
                }
            }
            continue;
        }
        i += 1;
    }
    if trouve.is_empty() { None } else { Some(trouve.join("")) }
}

/// L'éditeur : préfixe de l'identifiant (« meta/… »), sinon déduit du nom, sinon `proprietaire`.
pub fn editeur_de(id: &str, proprietaire: &str) -> String {
    let m = id.to_lowercase();
    if let Some((p, _)) = m.split_once('/') {
        let nom = match p {
            "meta" | "meta-llama" => "Meta",
            "nvidia" => "NVIDIA",
            "mistralai" => "Mistral AI",
            "deepseek-ai" | "deepseek" => "DeepSeek",
            "qwen" => "Alibaba (Qwen)",
            "google" => "Google",
            "microsoft" => "Microsoft",
            "openai" => "OpenAI",
            "anthropic" => "Anthropic",
            "moonshotai" => "Moonshot AI",
            "z-ai" | "zai-org" => "Z.ai",
            "ibm" => "IBM",
            "x-ai" => "xAI",
            "cohere" => "Cohere",
            "ai21labs" => "AI21",
            "openrouter" => "OpenRouter",
            "" => "",
            autre => return autre.chars().next().map(|c| c.to_uppercase().collect::<String>() + &autre[c.len_utf8()..]).unwrap_or_default(),
        };
        if !nom.is_empty() {
            return nom.into();
        }
    }
    for (motif, nom) in [
        ("claude", "Anthropic"),
        ("gpt", "OpenAI"),
        ("o1", "OpenAI"),
        ("gemini", "Google"),
        ("gemma", "Google"),
        ("llama", "Meta"),
        ("qwen", "Alibaba (Qwen)"),
        ("mistral", "Mistral AI"),
        ("devstral", "Mistral AI"),
        ("codestral", "Mistral AI"),
        ("deepseek", "DeepSeek"),
        ("nemotron", "NVIDIA"),
        ("phi", "Microsoft"),
        ("granite", "IBM"),
        ("kimi", "Moonshot AI"),
        ("glm", "Z.ai"),
    ] {
        if m.starts_with(motif) || m.contains(&format!("/{motif}")) {
            return nom.into();
        }
    }
    proprietaire.to_string()
}

fn nom_lisible(id: &str) -> String {
    let fin = id.rsplit('/').next().unwrap_or(id);
    fin.to_string()
}

// ---------------------------------------------------------------- analyse des réponses des API

fn txt<'a>(m: &'a Value, champs: &[&str]) -> Option<&'a str> {
    champs.iter().find_map(|c| m.get(*c).and_then(|x| x.as_str()))
}

fn contient(v: Option<&Value>, mot: &str) -> bool {
    v.and_then(|x| x.as_array()).is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|s| s.to_lowercase().contains(mot))))
}

fn prix(v: Option<&Value>) -> Option<f64> {
    let p = match v? {
        Value::String(s) => s.parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    if p < 0.0 { None } else { Some(p * 1_000_000.0) }
}

/// Une entrée de liste, quel que soit le fournisseur : classification par l'identifiant, puis métadonnées de l'API.
pub fn analyser_entree(fid: &str, m: &Value) -> Option<InfoModele> {
    let brut = txt(m, &["id", "name", "model"])?;
    let id = brut.trim_start_matches("models/").to_string();
    let cl = classer(&id);
    let mut i = InfoModele { id: id.clone(), chat: cl.chat, raisonnement: cl.raisonnement, code: cl.code, vision: cl.vision, outils: cl.outils, ..Default::default() };
    i.nom = txt(m, &["display_name", "displayName"]).map(String::from).or_else(|| if fid == "openrouter" || fid == "github" { txt(m, &["name"]).map(String::from) } else { None }).unwrap_or_else(|| nom_lisible(&id));
    let proprio = txt(m, &["owned_by", "publisher"]).unwrap_or("");
    i.editeur = editeur_de(&id, proprio);
    // contexte
    for p in ["/context_length", "/context_window", "/max_context_length", "/inputTokenLimit", "/limits/max_input_tokens", "/top_provider/context_length"] {
        if let Some(n) = m.pointer(p).and_then(|x| x.as_u64()) {
            i.contexte = n;
            break;
        }
    }
    // prix (OpenRouter : par token, en chaînes)
    if let Some(p) = m.get("pricing") {
        i.prix_entree = prix(p.get("prompt"));
        i.prix_sortie = prix(p.get("completion"));
        if i.prix_entree == Some(0.0) && i.prix_sortie == Some(0.0) {
            i.gratuit = true;
        }
    }
    if id.ends_with(":free") {
        i.gratuit = true;
    }
    // capacités annoncées : elles priment
    if let Some(sp) = m.get("supported_parameters") {
        i.outils = contient(Some(sp), "tools");
        if contient(Some(sp), "reasoning") {
            i.raisonnement = true;
        }
    }
    if let Some(arch) = m.get("architecture") {
        if arch.get("input_modalities").is_some() {
            i.vision = contient(arch.get("input_modalities"), "image");
        }
    }
    if let Some(c) = m.get("capabilities") {
        if let Some(o) = c.as_object() {
            if let Some(b) = o.get("function_calling").and_then(|x| x.as_bool()) {
                i.outils = b;
            }
            if let Some(b) = o.get("vision").and_then(|x| x.as_bool()) {
                i.vision = b;
            }
            if let Some(b) = o.get("completion_chat").and_then(|x| x.as_bool()) {
                i.chat = b;
            }
        } else if c.is_array() {
            i.outils = contient(Some(c), "tool");
            if contient(Some(c), "reasoning") {
                i.raisonnement = true;
            }
        }
    }
    if m.get("supported_input_modalities").is_some() {
        i.vision = contient(m.get("supported_input_modalities"), "image");
    }
    if contient(m.get("tags"), "reasoning") {
        i.raisonnement = true;
    }
    if let Some(methodes) = m.get("supportedGenerationMethods") {
        i.chat = contient(Some(methodes), "generatecontent") && cl.chat;
        i.outils = i.chat;
    }
    if m.get("thinking").and_then(|x| x.as_bool()) == Some(true) {
        i.raisonnement = true;
    }
    if m.get("type").and_then(|x| x.as_str()).is_some_and(|t| t == "embeddings" || t == "embedding") {
        i.chat = false;
    }
    // Ollama : détails
    if let Some(d) = m.get("details") {
        let mut p: Vec<String> = Vec::new();
        if let Some(x) = d.get("parameter_size").and_then(|x| x.as_str()) {
            p.push(x.to_string());
        }
        if let Some(x) = d.get("quantization_level").and_then(|x| x.as_str()) {
            p.push(x.to_string());
        }
        if let Some(t) = m.get("size").and_then(|x| x.as_u64()) {
            p.push(format!("{:.1} Go", t as f64 / 1e9));
        }
        i.detail = p.join(" · ");
        if i.editeur.is_empty() {
            i.editeur = d.get("family").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
    }
    if !i.chat {
        i.outils = false;
        i.raisonnement = false;
        i.code = false;
        i.vision = false;
    }
    Some(i)
}

/// Toute la liste d'une réponse (tableau `data`, `models` ou tableau direct). Rien n'est écarté ici : le filtrage est affaire d'affichage.
pub fn analyser_riche(fid: &str, f: Format, v: &Value) -> Vec<InfoModele> {
    let liste = v.get("data").or_else(|| v.get("models")).unwrap_or(v);
    let mut out: Vec<InfoModele> = liste.as_array().map(|a| a.iter().filter_map(|m| analyser_entree(fid, m)).collect()).unwrap_or_default();
    // Gemini : seuls les modèles qui savent generateContent
    if f == Format::Gemini {
        out.retain(|m| m.chat);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

// ---------------------------------------------------------------- filtres d'affichage

#[derive(Clone, Copy, Default)]
pub struct Filtres {
    pub chat: bool,
    pub raisonnement: bool,
    pub code: bool,
    pub vision: bool,
    pub outils: bool,
    pub gratuit: bool,
    /// Afficher aussi les embeddings, rerankers et autres modèles qui ne discutent pas.
    pub autres: bool,
}

pub fn passe(m: &InfoModele, f: &Filtres, recherche: &str) -> bool {
    if !m.chat && !f.autres {
        return false;
    }
    if (f.chat && !m.chat) || (f.raisonnement && !m.raisonnement) || (f.code && !m.code) || (f.vision && !m.vision) || (f.outils && !m.outils) || (f.gratuit && !m.gratuit) {
        return false;
    }
    let r = recherche.trim().to_lowercase();
    r.is_empty() || r.split_whitespace().all(|mot| m.id.to_lowercase().contains(mot) || m.nom.to_lowercase().contains(mot) || m.editeur.to_lowercase().contains(mot))
}

// ---------------------------------------------------------------- classement « Recommandé pour l'agent »

#[derive(Deserialize, Default)]
struct Regle {
    fournisseur: String,
    motif: String,
    score: u32,
    #[serde(default)]
    sauf: Vec<String>,
}

#[derive(Deserialize, Default)]
struct Classement {
    #[serde(default)]
    seuil: u32,
    #[serde(default)]
    max_par_fournisseur: usize,
    #[serde(default)]
    regles: Vec<Regle>,
}

fn classement() -> &'static Classement {
    static C: OnceLock<Classement> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("classement.json")).unwrap_or_default())
}

/// Le score d'un modèle pour l'agent (0 = pas dans le classement). Les modèles qui ne discutent pas n'en ont jamais.
pub fn score_agent(fid: &str, m: &InfoModele) -> u32 {
    if !m.chat {
        return 0;
    }
    let id = m.id.to_lowercase();
    classement()
        .regles
        .iter()
        .filter(|r| (r.fournisseur == fid || r.fournisseur == "*") && id.contains(&r.motif.to_lowercase()) && !r.sauf.iter().any(|s| id.contains(&s.to_lowercase())))
        .map(|r| r.score)
        .max()
        .unwrap_or(0)
}

/// Les indices des modèles recommandés, du meilleur au moins bon : seulement parmi les modèles RÉELLEMENT listés.
pub fn recommandes(fid: &str, liste: &[InfoModele]) -> Vec<usize> {
    let c = classement();
    let mut v: Vec<(u32, usize)> = liste.iter().enumerate().map(|(i, m)| (score_agent(fid, m), i)).filter(|(s, _)| *s >= c.seuil.max(1)).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    v.truncate(if c.max_par_fournisseur == 0 { 3 } else { c.max_par_fournisseur });
    v.into_iter().map(|(_, i)| i).collect()
}

/// Le meilleur modèle réellement disponible d'après le classement.
pub fn meilleur_disponible<'a>(fid: &str, liste: &'a [InfoModele]) -> Option<&'a InfoModele> {
    recommandes(fid, liste).first().map(|i| &liste[*i])
}

// ---------------------------------------------------------------- cache JSON (modeles_riches.json)

const FICHIER: &str = "modeles_riches.json";

fn cache() -> &'static Mutex<HashMap<String, Vec<InfoModele>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<InfoModele>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(stockage::charger_json::<HashMap<String, Vec<InfoModele>>>(FICHIER).unwrap_or_default()))
}

pub fn en_cache(id: &str) -> Option<Vec<InfoModele>> {
    cache().lock().ok().and_then(|c| c.get(id).cloned()).filter(|l| !l.is_empty())
}

pub fn enregistrer_cache(id: &str, liste: &[InfoModele]) {
    if let Ok(mut c) = cache().lock() {
        c.insert(id.to_string(), liste.to_vec());
        stockage::enregistrer_json(FICHIER, &*c);
    }
}

/// Le meilleur modèle du classement parmi la liste en cache d'un fournisseur (pour le choix par défaut).
pub fn meilleur_en_cache(fid: &str) -> Option<String> {
    let l = en_cache(fid)?;
    meilleur_disponible(fid, &l).filter(|m| crate::modeles::est_defaut_possible(&m.id)).map(|m| m.id.clone())
}

// ---------------------------------------------------------------- bouton « Tester »

#[derive(Clone)]
pub enum EtatTest {
    EnCours,
    Ok { ms_total: u128, ms_premier: u128, extrait: String },
    Ko(String),
}

/// Envoie « Bonjour » et mesure la latence (premier morceau, puis réponse complète).
pub fn tester(f: &dyn Fournisseur, modele: &str) -> EtatTest {
    let req = Requete { systeme: String::new(), messages: vec![("user".into(), "Bonjour".into())], modele: modele.to_string(), reflexion: Niveau::Bas };
    let stop = AtomicBool::new(false);
    let debut = Instant::now();
    let mut premier: Option<u128> = None;
    let mut texte = String::new();
    let r = f.discuter(&req, &stop, &mut |flux| {
        if let Flux::Texte(t) = flux {
            if premier.is_none() {
                premier = Some(debut.elapsed().as_millis());
            }
            if texte.len() < 80 {
                texte.push_str(t);
            }
        }
    });
    match r {
        Ok(()) => EtatTest::Ok { ms_total: debut.elapsed().as_millis(), ms_premier: premier.unwrap_or(debut.elapsed().as_millis()), extrait: texte.trim().chars().take(60).collect() },
        Err(e) => EtatTest::Ko(e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classification_par_identifiant() {
        assert!(!classer("nvidia/nv-embedqa-e5-v5").chat);
        assert!(!classer("nvidia/llama-3.2-nv-rerankqa-1b-v2").chat);
        assert!(!classer("nvidia/nv-retriever-x").chat);
        assert!(classer("meta/llama-3.2-11b-vision-instruct").vision);
        assert!(classer("nvidia/vila").vision);
        assert!(classer("qwen/qwen2.5-coder-32b-instruct").code);
        assert!(classer("deepseek-ai/deepseek-r1").raisonnement);
        assert!(classer("qwen/qwq-32b").raisonnement);
        let c = classer("meta/llama-3.3-70b-instruct");
        assert!(c.chat && c.outils && !c.vision && !c.code);
        assert!(!classer("whisper-large-v3").chat);
    }

    #[test]
    fn les_metadonnees_de_l_api_priment() {
        // OpenRouter : prix, :free, outils et vision venus de l'API
        let m = json!({"id": "vendor/modele-x:free", "name": "Vendor: Modèle X", "context_length": 131072,
            "pricing": {"prompt": "0", "completion": "0"}, "architecture": {"input_modalities": ["text", "image"]}, "supported_parameters": ["tools", "reasoning"]});
        let i = analyser_entree("openrouter", &m).unwrap();
        assert!(i.gratuit && i.vision && i.outils && i.raisonnement && i.chat);
        assert_eq!(i.contexte, 131072);
        assert_eq!(i.nom, "Vendor: Modèle X");
        let m2 = json!({"id": "gpt-x-instruct", "pricing": {"prompt": "0.000003", "completion": "0.000015"}, "supported_parameters": ["temperature"]});
        let i2 = analyser_entree("openrouter", &m2).unwrap();
        assert!(!i2.outils, "l'API dit : pas d'outils, malgré le nom");
        assert!((i2.prix_entree.unwrap() - 3.0).abs() < 1e-6 && (i2.prix_sortie.unwrap() - 15.0).abs() < 1e-6);
        // Mistral : capacités
        let mi = json!({"id": "mistral-large-latest", "max_context_length": 128000, "capabilities": {"completion_chat": true, "function_calling": true, "vision": false}});
        let i3 = analyser_entree("mistral", &mi).unwrap();
        assert!(i3.outils && !i3.vision && i3.contexte == 128000);
        // une API qui dit « pas du chat » l'emporte
        let e = json!({"id": "gros-modele", "capabilities": {"completion_chat": false}});
        assert!(!analyser_entree("mistral", &e).unwrap().chat);
    }

    #[test]
    fn gemini_garde_generate_content() {
        let g = json!({"models": [{"name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro", "inputTokenLimit": 1048576, "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"]}]});
        let l = analyser_riche("gemini", Format::Gemini, &g);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].contexte, 1048576);
    }

    #[test]
    fn tailles_deduites() {
        assert_eq!(taille_params("nvidia/nemotron-3-ultra-550b").as_deref(), Some("550B"));
        assert_eq!(taille_params("nvidia/nemotron-3.5-super-120b-a12b").as_deref(), Some("120B-A12B"));
        assert_eq!(taille_params("meta/llama-3.3-70b-instruct").as_deref(), Some("70B"));
        assert_eq!(taille_params("openai/gpt-4o"), None);
    }

    #[test]
    fn filtres_et_recherche() {
        let a = analyser_entree("nvidia", &json!({"id": "nvidia/nv-embedqa-e5-v5"})).unwrap();
        let b = analyser_entree("nvidia", &json!({"id": "meta/llama-3.3-70b-instruct"})).unwrap();
        let mut f = Filtres::default();
        assert!(!passe(&a, &f, ""));
        assert!(passe(&b, &f, "llama 70b"));
        assert!(!passe(&b, &f, "qwen"));
        f.autres = true;
        assert!(passe(&a, &f, ""));
        f.vision = true;
        assert!(!passe(&b, &f, ""));
    }

    fn liste(ids: &[&str]) -> Vec<InfoModele> {
        ids.iter().map(|i| analyser_entree("nvidia", &json!({"id": i})).unwrap()).collect()
    }

    #[test]
    fn recommandations_seulement_parmi_les_modeles_listes() {
        // la liste réelle ne contient ni nemotron-3-ultra ni kimi-k3 : ils ne sont jamais proposés
        let l = liste(&["nvidia/nemotron-3.5-super-120b-a12b", "meta/llama-3.1-8b-instruct", "z-ai/glm-5.1", "nvidia/nemotron-3.5-bolt", "nvidia/nv-embedqa-e5-v5"]);
        let r = recommandes("nvidia", &l);
        let ids: Vec<&str> = r.iter().map(|i| l[*i].id.as_str()).collect();
        assert_eq!(ids, vec!["nvidia/nemotron-3.5-super-120b-a12b", "z-ai/glm-5.1", "nvidia/nemotron-3.5-bolt"]);
        assert!(!ids.iter().any(|i| i.contains("ultra") || i.contains("kimi")));
    }

    #[test]
    fn meilleur_disponible_suit_l_ordre() {
        let l = liste(&["z-ai/glm-5.1", "nvidia/nemotron-3-ultra-550b", "mistralai/mistral-large-4-instruct"]);
        assert_eq!(meilleur_disponible("nvidia", &l).unwrap().id, "nvidia/nemotron-3-ultra-550b");
        let l2 = liste(&["mistralai/mistral-large-4-instruct", "z-ai/glm-5.1"]);
        assert_eq!(meilleur_disponible("nvidia", &l2).unwrap().id, "mistralai/mistral-large-4-instruct");
        assert!(meilleur_disponible("nvidia", &liste(&["meta/llama-3.1-8b-instruct"])).is_none());
        assert!(meilleur_disponible("nvidia", &[]).is_none());
    }
}
