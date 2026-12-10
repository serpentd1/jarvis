//! Les fournisseurs d'IA de Studio, derrière une interface commune : le trait `Fournisseur`.
//!
//! Presque tous parlent le protocole « compatible OpenAI » (`OpenAiCompat`) ; Anthropic a le sien.
//! Pour ajouter un service : une ligne dans `CATALOGUE` (ou, pour un protocole nouveau, une structure
//! qui implémente `Fournisseur`).

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::cles::Coffre;
use crate::reflexion::Niveau;
use crate::stockage::Reglages;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Protocole {
    OpenAi,
    Anthropic,
}

/// La fiche d'un fournisseur connu.
pub struct Def {
    pub id: &'static str,
    pub nom: &'static str,
    pub description: &'static str,
    pub url: &'static str,
    pub protocole: Protocole,
    pub local: bool,
    pub cle_requise: bool,
    pub modele_defaut: &'static str,
    /// Adresse de la liste des modèles, si elle diffère de « {url}/models ».
    pub url_modeles: &'static str,
    pub mis_en_avant: bool,
    /// Service fermé par son éditeur : masqué, jamais utilisé.
    pub retire: bool,
}

const fn def(
    id: &'static str,
    nom: &'static str,
    description: &'static str,
    url: &'static str,
    protocole: Protocole,
    local: bool,
    modele_defaut: &'static str,
) -> Def {
    Def { id, nom, description, url, protocole, local, cle_requise: !local, modele_defaut, url_modeles: "", mis_en_avant: false, retire: false }
}

pub const ID_PERSO: &str = "perso";
pub const ID_BONSAI: &str = "bonsai";

/// Dans l'ordre de préférence du mode Auto (cloud d'abord, puis les serveurs locaux).
pub fn catalogue() -> Vec<Def> {
    use Protocole::*;
    let mut v = vec![
        Def {
            mis_en_avant: true,
            ..def("nvidia", "NVIDIA", "build.nvidia.com : crédits gratuits, gros modèles", "https://integrate.api.nvidia.com/v1", OpenAi, false, "meta/llama-3.3-70b-instruct")
        },
        def("anthropic", "Anthropic", "Claude", "https://api.anthropic.com/v1", Anthropic, false, ""),
        def("openai", "OpenAI", "GPT", "https://api.openai.com/v1", OpenAi, false, "gpt-4o-mini"),
        def("gemini", "Google Gemini", "Gemini (gratuit avec limites)", "https://generativelanguage.googleapis.com/v1beta/openai", OpenAi, false, "gemini-2.0-flash"),
        def("groq", "Groq", "Très rapide, offre gratuite", "https://api.groq.com/openai/v1", OpenAi, false, "llama-3.3-70b-versatile"),
        def("mistral", "Mistral", "Mistral AI", "https://api.mistral.ai/v1", OpenAi, false, "mistral-small-latest"),
        Def {
            url_modeles: "https://api.deepseek.com/models",
            ..def("deepseek", "DeepSeek", "DeepSeek", "https://api.deepseek.com/v1", OpenAi, false, "deepseek-chat")
        },
        def("openrouter", "OpenRouter", "Des centaines de modèles, une seule clé", "https://openrouter.ai/api/v1", OpenAi, false, "openrouter/auto"),
        Def {
            url_modeles: "https://models.github.ai/catalog/models",
            retire: true,
            ..def("github", "GitHub Models", "Retiré par GitHub (juillet 2026)", "https://models.github.ai/inference", OpenAi, false, "openai/gpt-4.1-mini")
        },
        def(ID_PERSO, "Compatible OpenAI personnalisé", "Bifrost, Cloud Router, ou toute passerelle (URL + clé + modèle)", "", OpenAi, false, ""),
        def("ollama", "Ollama", "Modèles sur ce PC", "http://127.0.0.1:11434/v1", OpenAi, true, ""),
        def("lmstudio", "LM Studio", "Modèles sur ce PC", "http://127.0.0.1:1234/v1", OpenAi, true, ""),
        def(ID_BONSAI, "Bonsai (local)", "Modèle 1-bit PrismML via un serveur local compatible OpenAI (llama-server…)", "http://127.0.0.1:8080/v1", OpenAi, true, ""),
    ];
    // La clé d'un serveur personnalisé est facultative (beaucoup de passerelles locales n'en veulent pas).
    for d in v.iter_mut().filter(|d| d.id == ID_PERSO) {
        d.cle_requise = false;
    }
    v
}

// ---------------------------------------------------------------- interface commune

pub struct Requete {
    pub systeme: String,
    /// (rôle, contenu) avec rôle « user » ou « assistant ».
    pub messages: Vec<(String, String)>,
    pub modele: String,
    /// Niveau de réflexion déjà résolu (jamais Auto).
    pub reflexion: Niveau,
}

/// Ce que le fournisseur renvoie au fil de l'eau.
pub enum Flux<'a> {
    Texte(&'a str),
    /// Texte de réflexion (champs thinking / reasoning_content des API).
    Reflexion(&'a str),
    /// Une remarque pour le journal des décisions (ex. « le modèle ne gère pas la réflexion »).
    Note(String),
}

pub struct ErreurIa {
    pub message: String,
    /// Code HTTP quand l'erreur vient d'une réponse du service (0 sinon). Le 400 déclenche le repli en protocole texte.
    pub code: u16,
}

impl ErreurIa {
    fn new(m: impl Into<String>) -> Self {
        ErreurIa { message: m.into(), code: 0 }
    }
    fn http(e: ureq::Error) -> Self {
        let code = if let ureq::Error::Status(c, _) = &e { *c } else { 0 };
        ErreurIa { message: erreur_http(e), code }
    }
}

// ---------------------------------------------------------------- appels d'outils natifs

/// Un outil proposé au modèle (déclaration JSON Schema).
#[derive(Clone)]
pub struct OutilDecl {
    pub nom: String,
    pub description: String,
    pub schema: Value,
}

/// Un appel d'outil demandé par le modèle.
#[derive(Clone)]
pub struct Appel {
    pub id: String,
    pub nom: String,
    pub args: Value,
}

/// L'historique d'une conversation avec outils, indépendant du fournisseur.
#[derive(Clone)]
pub enum Msg {
    Utilisateur(String),
    /// `brut` : le contenu natif du tour (blocs Anthropic avec leurs signatures, parties Gemini) à renvoyer tel quel.
    Assistant { texte: String, appels: Vec<Appel>, brut: Option<Value> },
    Resultat { id: String, nom: String, contenu: String },
}

pub struct TourNatif {
    pub texte: String,
    pub appels: Vec<Appel>,
    pub brut: Option<Value>,
    /// Réponse coupée par la limite de sortie (finish_reason « length » / max_tokens).
    pub fin_longueur: bool,
}

pub trait Fournisseur: Send + Sync {
    fn id(&self) -> &str;
    fn nom(&self) -> &str;
    fn local(&self) -> bool;
    /// Une clé est présente (ou aucune n'est nécessaire).
    fn configure(&self) -> bool;
    /// Possède une vraie clé (sert à décider du mode « Cloud » ou « Local »).
    fn a_une_cle(&self) -> bool;
    fn modele_defaut(&self) -> String;
    /// Le serveur répond-il ? (rapide : sert au choix automatique)
    fn joignable(&self) -> bool;
    fn modeles(&self) -> Result<Vec<String>, String>;
    /// La liste COMPLÈTE avec les métadonnées de l'API (navigateur de modèles). NVIDIA : essaie sans clé si la clé est refusée.
    fn modeles_riches(&self) -> Result<Vec<crate::navmodeles::InfoModele>, String>;
    /// Envoie la conversation et appelle `sortie` à chaque morceau. Doit s'arrêter si `stop` passe à vrai.
    fn discuter(&self, req: &Requete, stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<(), ErreurIa>;
    /// Le service sait-il appeler des outils nativement ? (faux pour les modèles locaux : protocole texte)
    fn gere_outils(&self) -> bool {
        false
    }
    /// Un tour de conversation avec outils natifs : le texte est envoyé au fil de l'eau, les appels d'outils sont renvoyés.
    fn discuter_natif(&self, _req: &Requete, _outils: &[OutilDecl], _hist: &[Msg], _stop: &AtomicBool, _sortie: &mut dyn FnMut(Flux)) -> Result<TourNatif, ErreurIa> {
        Err(ErreurIa::new("appels d'outils natifs non gérés"))
    }
}

/// Taille de la fenêtre de contexte (en tokens) d'un modèle : sert à la jauge et au compactage.
/// Tokens de sortie demandés au modèle (assez pour ne pas couper une réponse d agent).
pub const MAX_SORTIE: u32 = 8_192;

pub fn fenetre_contexte(modele: &str, local: bool) -> u32 {
    let m = modele.to_lowercase();
    if m.contains("claude") {
        200_000
    } else if m.contains("gemini") {
        1_000_000
    } else if m.contains("nemotron") || m.contains("qwen") || m.contains("glm") || m.contains("kimi") || m.contains("gpt-oss") || m.contains("gpt-5") || m.contains("llama-4") {
        128_000
    } else if m.contains("gpt-4o") || m.contains("gpt-4.1") || m.contains("llama-3.3") || m.contains("llama-3.1") || m.contains("deepseek") || m.contains("mistral") {
        128_000
    } else if local {
        8_192
    } else {
        32_000
    }
}

/// Construit tous les fournisseurs d'après les réglages et le coffre de clés.
pub fn construire(r: &Reglages, coffre: &Coffre) -> Vec<Box<dyn Fournisseur>> {
    let mut out: Vec<Box<dyn Fournisseur>> = Vec::new();
    for d in catalogue() {
        if d.retire {
            continue;
        }
        let mut url = r.urls.get(d.id).cloned().unwrap_or_default();
        if url.trim().is_empty() {
            url = d.url.to_string();
        }
        let mut nom = d.nom.to_string();
        if d.id == ID_PERSO {
            url = r.perso.url.clone();
            if !r.perso.nom.trim().is_empty() {
                nom = r.perso.nom.trim().to_string();
            }
        }
        let cle = coffre.cle(d.id).map(|(c, _)| c).unwrap_or_default();
        let modele = if d.id == ID_PERSO { r.perso.modele.clone() } else { r.modeles.get(d.id).cloned().unwrap_or_default() };
        // pas de choix de l'utilisateur : un modèle choisi parmi ceux réellement listés (cache), sinon le défaut statique
        let modele = if !modele.trim().is_empty() {
            modele
        } else {
            (if d.local { None } else { crate::navmodeles::meilleur_en_cache(d.id).or_else(|| crate::modeles::en_cache(d.id).and_then(|l| crate::modeles::choisir_defaut(d.id, &l, d.modele_defaut))) }).unwrap_or_else(|| d.modele_defaut.to_string())
        };
        let base = Base {
            id: d.id.to_string(),
            nom,
            url: url.trim().trim_end_matches('/').to_string(),
            url_modeles: d.url_modeles.to_string(),
            cle,
            local: d.local,
            cle_requise: d.cle_requise,
            modele,
        };
        match d.protocole {
            Protocole::OpenAi => out.push(Box::new(OpenAiCompat(base))),
            Protocole::Anthropic => out.push(Box::new(AnthropicApi(base))),
        }
    }
    out
}

struct Base {
    id: String,
    nom: String,
    url: String,
    url_modeles: String,
    cle: String,
    local: bool,
    cle_requise: bool,
    modele: String,
}

impl Base {
    fn configure(&self) -> bool {
        !self.url.is_empty() && (!self.cle_requise || !self.cle.is_empty())
    }

    fn agent(&self, delai: u64) -> ureq::Agent {
        ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(delai)).build()
    }

    fn joignable(&self) -> bool {
        if self.url.is_empty() {
            return false;
        }
        let a = ureq::AgentBuilder::new().timeout(Duration::from_millis(1500)).build();
        // n'importe quelle réponse HTTP (même 401) prouve que le serveur est là
        match a.get(&format!("{}/models", self.url)).call() {
            Ok(_) | Err(ureq::Error::Status(..)) => true,
            Err(_) => false,
        }
    }

    /// Demande la liste au fournisseur (format selon `modeles::format_pour`), garde les modèles de chat et la met en cache JSON.
    /// L'échec est renvoyé tel quel (il sert au test de connexion) ; l'interface affiche alors `modeles::liste_ou_secours`.
    fn lire_modeles(&self, _anthropic: bool) -> Result<Vec<String>, String> {
        let l = self.lire_modeles_reseau()?;
        crate::modeles::enregistrer_cache(&self.id, &l);
        Ok(l)
    }

    fn json_liste(&self, url: &str, avec_cle: bool) -> Result<Value, (u16, String)> {
        use crate::modeles::Format;
        let mut req = self.agent(20).get(url);
        let cle = if avec_cle { self.cle.as_str() } else { "" };
        match crate::modeles::format_pour(&self.id) {
            Format::Anthropic => req = req.set("x-api-key", cle).set("anthropic-version", "2023-06-01"),
            Format::Gemini => req = req.set("x-goog-api-key", cle),
            _ if !cle.is_empty() => req = req.set("Authorization", &format!("Bearer {cle}")),
            _ => {}
        }
        match req.call() {
            Ok(r) => r.into_json::<Value>().map_err(|e| (0, e.to_string())),
            Err(ureq::Error::Status(c, r)) => Err((c, erreur_http(ureq::Error::Status(c, r)))),
            Err(e) => Err((0, erreur_http(e))),
        }
    }

    /// La liste riche (avec pagination Anthropic), mise en cache JSON. NVIDIA : si la clé est refusée (401/403) ou absente, la liste publique est tentée sans clé.
    fn lire_riche(&self) -> Result<Vec<crate::navmodeles::InfoModele>, String> {
        use crate::modeles::{self, Format};
        if self.url.is_empty() {
            return Err("adresse non renseignée".into());
        }
        let format = modeles::format_pour(&self.id);
        let base = modeles::url_liste(&self.id, &self.url, &self.url_modeles);
        let mut suivant = base.clone();
        let mut tout = Vec::new();
        for _ in 0..8 {
            let v = match self.json_liste(&suivant, true) {
                Ok(v) => v,
                Err((c, _)) if (c == 401 || c == 403) && self.id == "nvidia" && !self.cle.is_empty() => self.json_liste(&suivant, false).map_err(|e| e.1)?,
                Err(e) => return Err(e.1),
            };
            tout.extend(crate::navmodeles::analyser_riche(&self.id, format, &v));
            let dernier = v.get("last_id").and_then(|x| x.as_str());
            if format == Format::Anthropic && v.get("has_more").and_then(|x| x.as_bool()) == Some(true) && dernier.is_some() {
                suivant = format!("{base}&after_id={}", dernier.unwrap_or_default());
            } else {
                break;
            }
        }
        tout.sort_by(|a, b| a.id.cmp(&b.id));
        tout.dedup_by(|a, b| a.id == b.id);
        crate::navmodeles::enregistrer_cache(&self.id, &tout);
        let ids: Vec<String> = tout.iter().filter(|m| m.chat).map(|m| m.id.clone()).collect();
        crate::modeles::enregistrer_cache(&self.id, &ids);
        Ok(tout)
    }

    fn lire_modeles_reseau(&self) -> Result<Vec<String>, String> {
        use crate::modeles::{self, Format};
        if self.url.is_empty() {
            return Err("adresse non renseignée".into());
        }
        let format = modeles::format_pour(&self.id);
        let url = modeles::url_liste(&self.id, &self.url, &self.url_modeles);
        let mut req = self.agent(15).get(&url);
        match format {
            Format::Anthropic => req = req.set("x-api-key", &self.cle).set("anthropic-version", "2023-06-01"),
            Format::Gemini => req = req.set("x-goog-api-key", &self.cle),
            _ if !self.cle.is_empty() => req = req.set("Authorization", &format!("Bearer {}", self.cle)),
            _ => {}
        }
        let v: Value = req.call().map_err(erreur_http).and_then(|r| r.into_json().map_err(|e| e.to_string()))?;
        Ok(modeles::filtrer_chat(&modeles::analyser(format, &v)))
    }
}

/// Message d'erreur lisible, sans jamais inclure de clé.
fn erreur_http(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, r) => {
            let mut corps = String::new();
            let _ = r.into_reader().take(2000).read_to_string(&mut corps);
            let detail = serde_json::from_str::<Value>(&corps)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message").or_else(|| v.get("message")).or_else(|| v.get("detail")).and_then(|x| x.as_str()).map(String::from)
                })
                .unwrap_or_else(|| corps.chars().take(200).collect());
            let aide = match code {
                401 | 403 => " (clé refusée)",
                404 => " (modèle ou adresse introuvable)",
                429 => " (trop de demandes ou quota atteint)",
                _ => "",
            };
            format!("HTTP {code}{aide} {detail}").trim().to_string()
        }
        ureq::Error::Transport(t) => format!("connexion impossible : {t}"),
    }
}

// ---------------------------------------------------------------- compatible OpenAI

pub struct OpenAiCompat(Base);

impl OpenAiCompat {
    /// Traduit le niveau de réflexion pour ce fournisseur et ce modèle. Renvoie (champs à ajouter, préfixe système, suffixe utilisateur, note).
    fn reflexion(&self, req: &Requete) -> (Value, &'static str, &'static str, Option<String>) {
        let m = req.modele.to_lowercase();
        let n = req.reflexion;
        let id = self.0.id.as_str();
        let mut extra = json!({});
        let (mut prefixe, mut suffixe) = ("", "");
        let mut note = None;
        let raisonneur_openai = m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") || m.contains("gpt-5") || m.contains("gpt-oss");
        if (id == "openai" || id == "groq" || id == "openrouter" || id == "github") && raisonneur_openai {
            extra["reasoning_effort"] = json!(n.effort());
        } else if id == "gemini" && (m.contains("2.5") || m.contains("gemini-3")) {
            extra["extra_body"] = json!({"google": {"thinking_config": {"thinking_budget": n.budget_gemini(), "include_thoughts": true}}});
        } else if m.contains("nemotron") {
            prefixe = if n == Niveau::Bas { "detailed thinking off" } else { "detailed thinking on" };
        } else if m.contains("qwen3") || m.contains("qwen-3") {
            suffixe = if n == Niveau::Bas { " /no_think" } else { " /think" };
        } else if m.contains("deepseek-r1") || m.contains("deepseek-reasoner") || m.contains("qwq") || m.contains("-thinking") {
            // ces modèles réfléchissent toujours : rien à régler
        } else if n != Niveau::Bas {
            note = Some(format!("Le modèle {} ne gère pas le niveau de réflexion « {} » : option ignorée.", req.modele, n.libelle()));
        }
        (extra, prefixe, suffixe, note)
    }
}

impl OpenAiCompat {
    /// Gemini en natif : `functionDeclarations` / `functionCall` / `functionResponse` (API generateContent en flux).
    fn natif_gemini(&self, req: &Requete, outils: &[OutilDecl], hist: &[Msg], stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<TourNatif, ErreurIa> {
        let b = &self.0;
        let base = b.url.trim_end_matches("/openai").to_string();
        let mut contenus: Vec<Value> = Vec::new();
        for m in hist {
            match m {
                Msg::Utilisateur(c) => contenus.push(json!({"role": "user", "parts": [{"text": c}]})),
                Msg::Assistant { texte, appels, brut } => {
                    let parts = match brut {
                        Some(p) => p.clone(),
                        None => {
                            let mut p = Vec::new();
                            if !texte.trim().is_empty() {
                                p.push(json!({"text": texte}));
                            }
                            for a in appels {
                                p.push(json!({"functionCall": {"name": a.nom, "args": a.args}}));
                            }
                            json!(p)
                        }
                    };
                    contenus.push(json!({"role": "model", "parts": parts}));
                }
                Msg::Resultat { nom, contenu, .. } => {
                    let part = json!({"functionResponse": {"name": nom, "response": {"result": contenu}}});
                    if let Some(d) = contenus.last_mut().filter(|d| d["role"] == "user" && d["parts"].as_array().is_some_and(|a| a.first().is_some_and(|x| x.get("functionResponse").is_some()))) {
                        if let Some(a) = d["parts"].as_array_mut() {
                            a.push(part);
                        }
                    } else {
                        contenus.push(json!({"role": "user", "parts": [part]}));
                    }
                }
            }
        }
        let mut corps = json!({"contents": contenus});
        if !req.systeme.trim().is_empty() {
            corps["systemInstruction"] = json!({"parts": [{"text": req.systeme}]});
        }
        if !outils.is_empty() {
            let decl: Vec<Value> = outils
                .iter()
                .map(|o| {
                    let mut d = json!({"name": o.nom, "description": o.description});
                    // Gemini refuse un objet sans propriété : on omet alors les paramètres
                    if o.schema["properties"].as_object().is_some_and(|p| !p.is_empty()) {
                        let mut s = o.schema.clone();
                        if let Some(m) = s.as_object_mut() {
                            m.remove("description");
                        }
                        d["parameters"] = s;
                    }
                    d
                })
                .collect();
            corps["tools"] = json!([{"functionDeclarations": decl}]);
        }
        let url = format!("{base}/models/{}:streamGenerateContent?alt=sse", req.modele);
        let rep = b.agent(180).post(&url).set("x-goog-api-key", &b.cle).send_json(corps).map_err(ErreurIa::http)?;
        let mut parts: Vec<Value> = Vec::new();
        lire_sse(
            rep.into_reader(),
            stop,
            |v, sortie| {
                let mut recu = false;
                if let Some(liste) = v.pointer("/candidates/0/content/parts").and_then(|x| x.as_array()) {
                    for p in liste {
                        recu = true;
                        if let Some(t) = p["text"].as_str() {
                            if p["thought"] == true {
                                sortie(Flux::Reflexion(t));
                            } else if !t.is_empty() {
                                sortie(Flux::Texte(t));
                            }
                        }
                        parts.push(p.clone());
                    }
                }
                recu
            },
            sortie,
        )?;
        let texte: String = parts.iter().filter(|p| p["thought"] != true).filter_map(|p| p["text"].as_str()).collect();
        let appels: Vec<Appel> = parts
            .iter()
            .filter(|p| p.get("functionCall").is_some())
            .enumerate()
            .map(|(i, p)| Appel { id: format!("gemini_{i}"), nom: p["functionCall"]["name"].as_str().unwrap_or("").to_string(), args: p["functionCall"]["args"].clone() })
            .map(|mut a| {
                if a.args.is_null() {
                    a.args = json!({});
                }
                a
            })
            .collect();
        Ok(TourNatif { texte, appels, brut: Some(json!(parts)), fin_longueur: false })
    }
}

impl Fournisseur for OpenAiCompat {
    fn id(&self) -> &str {
        &self.0.id
    }
    fn nom(&self) -> &str {
        &self.0.nom
    }
    fn local(&self) -> bool {
        self.0.local
    }
    fn configure(&self) -> bool {
        self.0.configure()
    }
    fn a_une_cle(&self) -> bool {
        !self.0.cle.is_empty()
    }
    fn modele_defaut(&self) -> String {
        self.0.modele.clone()
    }
    fn joignable(&self) -> bool {
        self.0.joignable()
    }
    fn modeles(&self) -> Result<Vec<String>, String> {
        self.0.lire_modeles(false)
    }
    fn modeles_riches(&self) -> Result<Vec<crate::navmodeles::InfoModele>, String> {
        self.0.lire_riche()
    }

    fn gere_outils(&self) -> bool {
        !self.0.local
    }

    /// Format OpenAI `tools` / `tool_calls` (NVIDIA, OpenAI, Groq, Mistral, DeepSeek, OpenRouter, GitHub Models, personnalisés) ;
    /// Gemini passe par ses `functionDeclarations`.
    fn discuter_natif(&self, req: &Requete, outils: &[OutilDecl], hist: &[Msg], stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<TourNatif, ErreurIa> {
        if self.0.id == "gemini" {
            return self.natif_gemini(req, outils, hist, stop, sortie);
        }
        let b = &self.0;
        let (extra, prefixe, suffixe, note) = self.reflexion(req);
        if let Some(n) = note {
            sortie(Flux::Note(n));
        }
        let dernier_user = hist.iter().rposition(|m| matches!(m, Msg::Utilisateur(_)));
        let construire = |avec_extra: bool| {
            let mut messages = Vec::new();
            let mut systeme = req.systeme.clone();
            if avec_extra && !prefixe.is_empty() {
                systeme = format!("{prefixe}\n{systeme}");
            }
            if !systeme.trim().is_empty() {
                messages.push(json!({"role": "system", "content": systeme}));
            }
            for (i, m) in hist.iter().enumerate() {
                match m {
                    Msg::Utilisateur(c) => {
                        let mut c = c.clone();
                        if avec_extra && Some(i) == dernier_user {
                            c.push_str(suffixe);
                        }
                        messages.push(json!({"role": "user", "content": c}));
                    }
                    Msg::Assistant { texte, appels, .. } => {
                        let mut o = json!({"role": "assistant", "content": texte});
                        if !appels.is_empty() {
                            o["tool_calls"] = json!(appels
                                .iter()
                                .map(|a| json!({"id": a.id, "type": "function", "function": {"name": a.nom, "arguments": a.args.to_string()}}))
                                .collect::<Vec<_>>());
                        }
                        messages.push(o);
                    }
                    Msg::Resultat { id, contenu, .. } => messages.push(json!({"role": "tool", "tool_call_id": id, "content": contenu})),
                }
            }
            let mut corps = json!({"model": req.modele, "messages": messages, "stream": true, "max_tokens": MAX_SORTIE});
            if !outils.is_empty() {
                corps["tools"] = json!(outils
                    .iter()
                    .map(|o| json!({"type": "function", "function": {"name": o.nom, "description": o.description, "parameters": o.schema}}))
                    .collect::<Vec<_>>());
            }
            if avec_extra {
                if let (Some(c), Some(e)) = (corps.as_object_mut(), extra.as_object()) {
                    for (k, v) in e {
                        c.insert(k.clone(), v.clone());
                    }
                }
            }
            corps
        };
        let envoyer = |corps: Value| {
            let mut rq = b.agent(180).post(&format!("{}/chat/completions", b.url)).set("Accept", "text/event-stream");
            if !b.cle.is_empty() {
                rq = rq.set("Authorization", &format!("Bearer {}", b.cle));
            }
            rq.send_json(corps)
        };
        let a_des_extras = !extra.as_object().map(|o| o.is_empty()).unwrap_or(true);
        let rep = match envoyer(construire(true)) {
            Ok(r) => r,
            Err(ureq::Error::Status(400, _)) if a_des_extras => {
                sortie(Flux::Note(format!("{} a refusé le réglage de réflexion : relance sans.", b.nom)));
                envoyer(construire(false)).map_err(ErreurIa::http)?
            }
            Err(e) => return Err(ErreurIa::http(e)),
        };
        let mut texte = String::new();
        let mut appels: Vec<(String, String, String)> = Vec::new(); // (id, nom, arguments en texte)
        let mut longueur = false;
        lire_sse(
            rep.into_reader(),
            stop,
            |v, sortie| {
                let mut recu = false;
                for chemin in ["/choices/0/delta/reasoning_content", "/choices/0/delta/reasoning"] {
                    if let Some(t) = v.pointer(chemin).and_then(|x| x.as_str()).filter(|t| !t.is_empty()) {
                        sortie(Flux::Reflexion(t));
                        recu = true;
                    }
                }
                if let Some(t) = v.pointer("/choices/0/delta/content").and_then(|x| x.as_str()).filter(|t| !t.is_empty()) {
                    texte.push_str(t);
                    sortie(Flux::Texte(t));
                    recu = true;
                }
                if v.pointer("/choices/0/finish_reason").and_then(|x| x.as_str()) == Some("length") {
                    longueur = true;
                }
                if let Some(liste) = v.pointer("/choices/0/delta/tool_calls").and_then(|x| x.as_array()) {
                    for (pos, tc) in liste.iter().enumerate() {
                        let idx = tc["index"].as_u64().map(|i| i as usize).unwrap_or(pos);
                        while appels.len() <= idx {
                            appels.push((String::new(), String::new(), String::new()));
                        }
                        let e = &mut appels[idx];
                        if let Some(id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                            e.0 = id.to_string();
                        }
                        if let Some(n) = tc.pointer("/function/name").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                            e.1.push_str(n);
                        }
                        if let Some(a) = tc.pointer("/function/arguments").and_then(|x| x.as_str()) {
                            e.2.push_str(a);
                        }
                        recu = true;
                    }
                }
                recu
            },
            sortie,
        )?;
        let appels = appels
            .into_iter()
            .enumerate()
            .filter(|(_, (_, n, _))| !n.is_empty())
            .map(|(i, (id, nom, a))| Appel {
                id: if id.is_empty() { format!("call_{i}") } else { id },
                nom,
                args: serde_json::from_str(if a.trim().is_empty() { "{}" } else { &a }).unwrap_or_else(|_| json!({})),
            })
            .collect();
        Ok(TourNatif { texte, appels, brut: None, fin_longueur: longueur })
    }

    fn discuter(&self, req: &Requete, stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<(), ErreurIa> {
        let b = &self.0;
        let (extra, prefixe, suffixe, note) = self.reflexion(req);
        if let Some(n) = note {
            sortie(Flux::Note(n));
        } else if !extra.as_object().map(|o| o.is_empty()).unwrap_or(true) || !prefixe.is_empty() || !suffixe.is_empty() {
            sortie(Flux::Note(format!("Réflexion « {} » transmise à {}.", req.reflexion.libelle(), b.nom)));
        }
        let construire = |avec_extra: bool| {
            let mut messages = Vec::new();
            let mut systeme = req.systeme.clone();
            if avec_extra && !prefixe.is_empty() {
                systeme = format!("{prefixe}\n{systeme}");
            }
            if !systeme.trim().is_empty() {
                messages.push(json!({"role": "system", "content": systeme}));
            }
            let n = req.messages.len();
            for (i, (r, c)) in req.messages.iter().enumerate() {
                let mut c = c.clone();
                if avec_extra && i + 1 == n && r == "user" {
                    c.push_str(suffixe);
                }
                messages.push(json!({"role": r, "content": c}));
            }
            let mut corps = json!({"model": req.modele, "messages": messages, "stream": true});
            if avec_extra {
                if let (Some(c), Some(e)) = (corps.as_object_mut(), extra.as_object()) {
                    for (k, v) in e {
                        c.insert(k.clone(), v.clone());
                    }
                }
            }
            corps
        };
        let envoyer = |corps: Value| {
            let mut rq = b.agent(180).post(&format!("{}/chat/completions", b.url)).set("Accept", "text/event-stream");
            if !b.cle.is_empty() {
                rq = rq.set("Authorization", &format!("Bearer {}", b.cle));
            }
            rq.send_json(corps)
        };
        let a_des_extras = !extra.as_object().map(|o| o.is_empty()).unwrap_or(true);
        let rep = match envoyer(construire(true)) {
            Ok(r) => r,
            Err(ureq::Error::Status(400, _)) if a_des_extras => {
                // le service refuse le réglage de réflexion : on réessaie sans
                sortie(Flux::Note(format!("{} a refusé le réglage de réflexion : relance sans.", b.nom)));
                envoyer(construire(false)).map_err(|e| ErreurIa::new(erreur_http(e)))?
            }
            Err(e) => return Err(ErreurIa::new(erreur_http(e))),
        };
        lire_sse(
            rep.into_reader(),
            stop,
            |v, sortie| {
                let mut recu = false;
                for chemin in ["/choices/0/delta/reasoning_content", "/choices/0/delta/reasoning"] {
                    if let Some(t) = v.pointer(chemin).and_then(|x| x.as_str()).filter(|t| !t.is_empty()) {
                        sortie(Flux::Reflexion(t));
                        recu = true;
                    }
                }
                if let Some(t) = v.pointer("/choices/0/delta/content").and_then(|x| x.as_str()).filter(|t| !t.is_empty()) {
                    sortie(Flux::Texte(t));
                    recu = true;
                }
                recu
            },
            sortie,
        )
    }
}

/// Lit un flux SSE ligne à ligne ; `extraire` envoie le contenu d'un événement JSON et dit s'il y avait quelque chose.
fn lire_sse(
    lecteur: impl Read,
    stop: &AtomicBool,
    mut extraire: impl FnMut(&Value, &mut dyn FnMut(Flux)) -> bool,
    sortie: &mut dyn FnMut(Flux),
) -> Result<(), ErreurIa> {
    let mut recu = false;
    for ligne in BufReader::new(lecteur).lines() {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let ligne = ligne.map_err(|e| ErreurIa::new(format!("flux interrompu : {e}")))?;
        let Some(data) = ligne.strip_prefix("data:") else { continue };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
        if let Some(msg) = v.pointer("/error/message").and_then(|x| x.as_str()) {
            return Err(ErreurIa::new(msg.to_string()));
        }
        if extraire(&v, sortie) {
            recu = true;
        }
    }
    if recu || stop.load(Ordering::Relaxed) { Ok(()) } else { Err(ErreurIa::new("réponse vide du serveur")) }
}

// ---------------------------------------------------------------- Anthropic

pub struct AnthropicApi(Base);

impl Fournisseur for AnthropicApi {
    fn id(&self) -> &str {
        &self.0.id
    }
    fn nom(&self) -> &str {
        &self.0.nom
    }
    fn local(&self) -> bool {
        false
    }
    fn configure(&self) -> bool {
        self.0.configure()
    }
    fn a_une_cle(&self) -> bool {
        !self.0.cle.is_empty()
    }
    fn modele_defaut(&self) -> String {
        self.0.modele.clone()
    }
    fn joignable(&self) -> bool {
        self.0.configure()
    }
    fn modeles(&self) -> Result<Vec<String>, String> {
        self.0.lire_modeles(true)
    }
    fn modeles_riches(&self) -> Result<Vec<crate::navmodeles::InfoModele>, String> {
        self.0.lire_riche()
    }

    fn gere_outils(&self) -> bool {
        true
    }

    /// Anthropic : `tools`, blocs `tool_use` et `tool_result` ; les blocs de réflexion sont renvoyés tels quels.
    fn discuter_natif(&self, req: &Requete, outils: &[OutilDecl], hist: &[Msg], stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<TourNatif, ErreurIa> {
        let b = &self.0;
        let modele = if req.modele.trim().is_empty() {
            self.modeles().ok().and_then(|m| m.into_iter().find(|x| x.contains("sonnet"))).unwrap_or_default()
        } else {
            req.modele.clone()
        };
        if modele.is_empty() {
            return Err(ErreurIa::new("aucun modèle Anthropic choisi (ouvre les réglages et actualise la liste)"));
        }
        let mut messages: Vec<Value> = Vec::new();
        for m in hist {
            match m {
                Msg::Utilisateur(c) => messages.push(json!({"role": "user", "content": c})),
                Msg::Assistant { texte, appels, brut } => {
                    let contenu = match brut {
                        Some(b) => b.clone(),
                        None => {
                            let mut blocs = Vec::new();
                            if !texte.trim().is_empty() {
                                blocs.push(json!({"type": "text", "text": texte}));
                            }
                            for a in appels {
                                blocs.push(json!({"type": "tool_use", "id": a.id, "name": a.nom, "input": a.args}));
                            }
                            json!(blocs)
                        }
                    };
                    messages.push(json!({"role": "assistant", "content": contenu}));
                }
                Msg::Resultat { id, contenu, .. } => {
                    let bloc = json!({"type": "tool_result", "tool_use_id": id, "content": contenu});
                    // les résultats d'un même tour vont dans un seul message
                    if let Some(dernier) = messages.last_mut().filter(|d| d["role"] == "user" && d["content"].as_array().is_some_and(|a| a.first().is_some_and(|x| x["type"] == "tool_result"))) {
                        if let Some(a) = dernier["content"].as_array_mut() {
                            a.push(bloc);
                        }
                    } else {
                        messages.push(json!({"role": "user", "content": [bloc]}));
                    }
                }
            }
        }
        let budget = req.reflexion.budget_anthropic();
        let ancien = modele.contains("claude-2") || modele.contains("claude-3-5") || modele.contains("claude-3-haiku") || modele.contains("claude-3-opus");
        let reflechit = budget > 0 && !ancien;
        let mut corps = json!({"model": modele, "max_tokens": MAX_SORTIE, "stream": true, "messages": messages});
        if reflechit {
            corps["max_tokens"] = json!(budget + MAX_SORTIE);
            corps["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
        }
        if !req.systeme.trim().is_empty() {
            corps["system"] = json!(req.systeme);
        }
        if !outils.is_empty() {
            corps["tools"] = json!(outils.iter().map(|o| json!({"name": o.nom, "description": o.description, "input_schema": o.schema})).collect::<Vec<_>>());
        }
        let envoyer = |corps: &Value| b.agent(300).post(&format!("{}/messages", b.url)).set("x-api-key", &b.cle).set("anthropic-version", "2023-06-01").send_json(corps.clone());
        let rep = match envoyer(&corps) {
            Ok(r) => r,
            Err(ureq::Error::Status(400, _)) if reflechit => {
                sortie(Flux::Note("Anthropic a refusé le mode réflexion pour ce modèle : relance sans.".into()));
                let o = corps.as_object_mut().unwrap();
                o.remove("thinking");
                o.insert("max_tokens".into(), json!(MAX_SORTIE));
                // sans réflexion, les anciens blocs thinking ne doivent plus être renvoyés
                if let Some(ms) = o.get_mut("messages").and_then(|m| m.as_array_mut()) {
                    for m in ms {
                        if let Some(a) = m["content"].as_array_mut() {
                            a.retain(|x| x["type"] != "thinking" && x["type"] != "redacted_thinking");
                        }
                    }
                }
                envoyer(&corps).map_err(ErreurIa::http)?
            }
            Err(e) => return Err(ErreurIa::http(e)),
        };
        let mut longueur = false;
        let mut blocs: Vec<Value> = Vec::new();
        let mut json_partiel: std::collections::HashMap<usize, String> = Default::default();
        lire_sse(
            rep.into_reader(),
            stop,
            |v, sortie| {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                match v.get("type").and_then(|t| t.as_str()) {
                    Some("content_block_start") => {
                        let mut bloc = v["content_block"].clone();
                        if bloc["type"] == "tool_use" {
                            bloc["input"] = json!({});
                        }
                        while blocs.len() <= idx {
                            blocs.push(json!({}));
                        }
                        blocs[idx] = bloc;
                        true
                    }
                    Some("content_block_delta") => {
                        let Some(bloc) = blocs.get_mut(idx) else { return false };
                        let d = &v["delta"];
                        if let Some(t) = d["thinking"].as_str() {
                            let cur = bloc["thinking"].as_str().unwrap_or("").to_string();
                            bloc["thinking"] = json!(cur + t);
                            sortie(Flux::Reflexion(t));
                        } else if let Some(t) = d["text"].as_str() {
                            let cur = bloc["text"].as_str().unwrap_or("").to_string();
                            bloc["text"] = json!(cur + t);
                            sortie(Flux::Texte(t));
                        } else if let Some(p) = d["partial_json"].as_str() {
                            json_partiel.entry(idx).or_default().push_str(p);
                        } else if let Some(s) = d["signature"].as_str() {
                            let cur = bloc["signature"].as_str().unwrap_or("").to_string();
                            bloc["signature"] = json!(cur + s);
                        } else {
                            return false;
                        }
                        true
                    }
                    Some("message_delta") => {
                        if v.pointer("/delta/stop_reason").and_then(|x| x.as_str()) == Some("max_tokens") {
                            longueur = true;
                        }
                        false
                    }
                    Some("content_block_stop") => {
                        if let (Some(p), Some(bloc)) = (json_partiel.remove(&idx), blocs.get_mut(idx)) {
                            bloc["input"] = serde_json::from_str(if p.trim().is_empty() { "{}" } else { &p }).unwrap_or_else(|_| json!({}));
                        }
                        false
                    }
                    _ => false,
                }
            },
            sortie,
        )?;
        blocs.retain(|x| x.get("type").is_some() && !(x["type"] == "text" && x["text"].as_str().unwrap_or("").is_empty()));
        let texte: String = blocs.iter().filter(|x| x["type"] == "text").filter_map(|x| x["text"].as_str()).collect();
        let appels: Vec<Appel> = blocs
            .iter()
            .filter(|x| x["type"] == "tool_use")
            .map(|x| Appel { id: x["id"].as_str().unwrap_or("").to_string(), nom: x["name"].as_str().unwrap_or("").to_string(), args: x["input"].clone() })
            .collect();
        Ok(TourNatif { texte, appels, brut: Some(json!(blocs)), fin_longueur: longueur })
    }

    fn discuter(&self, req: &Requete, stop: &AtomicBool, sortie: &mut dyn FnMut(Flux)) -> Result<(), ErreurIa> {
        let b = &self.0;
        let modele = if req.modele.trim().is_empty() {
            self.modeles().ok().and_then(|m| m.into_iter().find(|x| x.contains("sonnet"))).unwrap_or_default()
        } else {
            req.modele.clone()
        };
        if modele.is_empty() {
            return Err(ErreurIa::new("aucun modèle Anthropic choisi (ouvre les réglages et actualise la liste)"));
        }
        let messages: Vec<Value> = req.messages.iter().map(|(r, c)| json!({"role": r, "content": c})).collect();
        let budget = req.reflexion.budget_anthropic();
        let ancien = modele.contains("claude-2") || modele.contains("claude-3-5") || modele.contains("claude-3-haiku") || modele.contains("claude-3-opus");
        let reflechit = budget > 0 && !ancien;
        if budget > 0 && ancien {
            sortie(Flux::Note(format!("Le modèle {modele} n'a pas de mode réflexion : option ignorée.")));
        }
        let mut corps = json!({"model": modele, "max_tokens": 4096, "stream": true, "messages": messages});
        if reflechit {
            corps["max_tokens"] = json!(budget + 4096);
            corps["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
            sortie(Flux::Note(format!("Réflexion « {} » : thinking avec budget de {budget} tokens.", req.reflexion.libelle())));
        }
        if !req.systeme.trim().is_empty() {
            corps["system"] = json!(req.systeme);
        }
        let envoyer = |corps: &Value| {
            b.agent(300)
                .post(&format!("{}/messages", b.url))
                .set("x-api-key", &b.cle)
                .set("anthropic-version", "2023-06-01")
                .send_json(corps.clone())
        };
        let rep = match envoyer(&corps) {
            Ok(r) => r,
            Err(ureq::Error::Status(400, _)) if reflechit => {
                sortie(Flux::Note("Anthropic a refusé le mode réflexion pour ce modèle : relance sans.".into()));
                let o = corps.as_object_mut().unwrap();
                o.remove("thinking");
                o.insert("max_tokens".into(), json!(MAX_SORTIE));
                envoyer(&corps).map_err(|e| ErreurIa::new(erreur_http(e)))?
            }
            Err(e) => return Err(ErreurIa::new(erreur_http(e))),
        };
        lire_sse(
            rep.into_reader(),
            stop,
            |v, sortie| {
                if v.get("type").and_then(|t| t.as_str()) != Some("content_block_delta") {
                    return false;
                }
                if let Some(t) = v.pointer("/delta/thinking").and_then(|x| x.as_str()) {
                    sortie(Flux::Reflexion(t));
                    return true;
                }
                if let Some(t) = v.pointer("/delta/text").and_then(|x| x.as_str()) {
                    sortie(Flux::Texte(t));
                    return true;
                }
                false
            },
            sortie,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Un faux serveur : répond une fois avec ce flux SSE ; renvoie (adresse, corps de la requête reçue).
    fn faux_serveur(sse: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut tampon = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).unwrap();
                tampon.extend_from_slice(&buf[..n]);
                let txt = String::from_utf8_lossy(&tampon).to_string();
                if let Some(p) = txt.find("\r\n\r\n") {
                    let long = txt.to_lowercase().split("content-length:").nth(1).and_then(|x| x.split("\r\n").next()).and_then(|x| x.trim().parse::<usize>().ok()).unwrap_or(0);
                    if tampon.len() >= p + 4 + long {
                        break;
                    }
                }
            }
            let corps = String::from_utf8_lossy(&tampon).to_string();
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse}");
            corps
        });
        (url, h)
    }

    fn base(id: &str, url: &str) -> Base {
        Base { id: id.into(), nom: id.into(), url: url.into(), url_modeles: String::new(), cle: "cle-de-test".into(), local: false, cle_requise: true, modele: "m".into() }
    }

    fn requete() -> Requete {
        Requete { systeme: "sys".into(), messages: vec![], modele: "m".into(), reflexion: Niveau::Bas }
    }

    fn outils() -> Vec<OutilDecl> {
        vec![OutilDecl { nom: "web_recherche".into(), description: "cherche".into(), schema: json!({"type": "object", "properties": {"requete": {"type": "string"}}}) }]
    }

    #[test]
    fn appels_natifs_openai() {
        let (url, h) = faux_serveur(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Je cherche. \"}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"web_recherche\",\"arguments\":\"{\\\"requ\"}}]}}]}\n\n\
data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ete\\\":\\\"rust\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n",
        );
        let f = OpenAiCompat(base("nvidia", &url));
        let hist = vec![Msg::Utilisateur("salut".into()), Msg::Assistant { texte: String::new(), appels: vec![Appel { id: "x".into(), nom: "web_recherche".into(), args: json!({"requete": "a"}) }], brut: None }, Msg::Resultat { id: "x".into(), nom: "web_recherche".into(), contenu: "ok".into() }];
        let mut texte = String::new();
        let r = f.discuter_natif(&requete(), &outils(), &hist, &AtomicBool::new(false), &mut |fl| {
            if let Flux::Texte(t) = fl {
                texte.push_str(t)
            }
        });
        let r = r.ok().expect("tour natif");
        assert_eq!(texte, "Je cherche. ");
        assert_eq!(r.appels.len(), 1);
        assert_eq!((r.appels[0].id.as_str(), r.appels[0].nom.as_str(), r.appels[0].args["requete"].as_str()), ("c1", "web_recherche", Some("rust")));
        let envoye = h.join().unwrap();
        assert!(envoye.contains("\"tools\"") && envoye.contains("\"tool_calls\"") && envoye.contains("\"role\":\"tool\"") && envoye.contains("\"tool_call_id\":\"x\""), "{envoye}");
    }

    #[test]
    fn appels_natifs_anthropic() {
        let (url, h) = faux_serveur(
            "event: x\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Je lis.\"}}\n\n\
data: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu1\",\"name\":\"web_recherche\",\"input\":{}}}\n\n\
data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"requete\\\":\"}}\n\n\
data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\" \\\"rust\\\"}\"}}\n\n\
data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        );
        let f = AnthropicApi(base("anthropic", &url));
        let hist = vec![Msg::Utilisateur("salut".into()), Msg::Assistant { texte: String::new(), appels: vec![Appel { id: "x".into(), nom: "web_recherche".into(), args: json!({}) }], brut: None }, Msg::Resultat { id: "x".into(), nom: "web_recherche".into(), contenu: "ok".into() }];
        let r = f.discuter_natif(&requete(), &outils(), &hist, &AtomicBool::new(false), &mut |_| {}).ok().expect("tour natif");
        assert_eq!(r.texte, "Je lis.");
        assert_eq!((r.appels[0].id.as_str(), r.appels[0].args["requete"].as_str()), ("tu1", Some("rust")));
        assert_eq!(r.brut.as_ref().unwrap().as_array().unwrap().len(), 2);
        let envoye = h.join().unwrap();
        assert!(envoye.contains("\"input_schema\"") && envoye.contains("\"tool_use\"") && envoye.contains("\"tool_result\"") && envoye.contains("\"tool_use_id\":\"x\""), "{envoye}");
    }

    #[test]
    fn appels_natifs_gemini() {
        let (url, h) = faux_serveur("data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"web_recherche\",\"args\":{\"requete\":\"rust\"}}}]}}]}\n\n");
        let f = OpenAiCompat(base("gemini", &format!("{url}/v1beta/openai")));
        let hist = vec![Msg::Utilisateur("salut".into())];
        let r = f.discuter_natif(&requete(), &outils(), &hist, &AtomicBool::new(false), &mut |_| {}).ok().expect("tour natif");
        assert_eq!(r.appels[0].nom, "web_recherche");
        assert_eq!(r.appels[0].args["requete"], "rust");
        let envoye = h.join().unwrap();
        assert!(envoye.contains("functionDeclarations") && envoye.contains("streamGenerateContent") && envoye.to_lowercase().contains("x-goog-api-key"), "{envoye}");
    }
}