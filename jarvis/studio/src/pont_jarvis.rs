//! Pont avec l'application Jarvis principale (API locale 127.0.0.1:47801, protégée par un jeton).
//!
//! Le jeton est le fichier %APPDATA%\Jarvis\jeton-api, envoyé dans l'en-tête X-Jarvis-Jeton (comme la barre).
//! Sa valeur n'est jamais affichée ni journalisée. Aucun en-tête Origin n'est envoyé.
//! Un fil surveille Jarvis toutes les 5 s : le voyant « connecté / déconnecté » et la reconnexion sont automatiques.
//!
//! Les « outils » que le modèle peut appeler sont listés dans `OUTILS` ; ceux qui AGISSENT portent un niveau
//! Modifier ou Dangereux et passent par le module `autorisations`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::autorisations::Niveau;

const BASE: &str = "http://127.0.0.1:47801";
const ENTETE: &str = "X-Jarvis-Jeton";

/// Les sections de l'API de Jarvis lisibles (GET /api/<nom>), reprises de la barre.
pub const SECTIONS: [&str; 11] =
    ["taches", "rappels", "habitudes", "copies", "routines", "memoire", "musique", "appareils", "pc", "parametres", "historique"];

pub struct OutilDef {
    pub nom: &'static str,
    pub niveau: Niveau,
    pub aide: &'static str,
}

pub const OUTILS: [OutilDef; 10] = [
    OutilDef { nom: "jarvis_etat", niveau: Niveau::Lire, aide: "état de Jarvis (veille, écoute…). Sans argument." },
    OutilDef {
        nom: "jarvis_lire",
        niveau: Niveau::Lire,
        aide: "lit une section de Jarvis. Args : {\"section\": taches|rappels|habitudes|copies|routines|memoire|musique|appareils|pc|parametres|historique, \"q\": \"mot cherché (facultatif)\"}",
    },
    OutilDef { nom: "jarvis_outils", niveau: Niveau::Lire, aide: "liste les outils internes de Jarvis (bots, modules…). Sans argument." },
    OutilDef { nom: "jarvis_demander", niveau: Niveau::Modifier, aide: "pose une question au cerveau de Jarvis (il peut agir). Args : {\"texte\"}" },
    OutilDef { nom: "jarvis_dire", niveau: Niveau::Modifier, aide: "Jarvis dit une phrase à voix haute. Args : {\"texte\"}" },
    OutilDef { nom: "jarvis_micro", niveau: Niveau::Modifier, aide: "coupe ou rallume l'écoute. Args : {\"actif\": true|false}" },
    OutilDef { nom: "jarvis_oublier", niveau: Niveau::Modifier, aide: "nouvelle conversation chez Jarvis. Sans argument." },
    OutilDef { nom: "jarvis_executer", niveau: Niveau::Dangereux, aide: "exécute un outil interne de Jarvis. Args : {\"nom\", \"args\"}" },
    OutilDef { nom: "jarvis_redemarrer", niveau: Niveau::Dangereux, aide: "redémarre Jarvis. Sans argument." },
    OutilDef { nom: "jarvis_quitter", niveau: Niveau::Dangereux, aide: "arrête Jarvis. Sans argument." },
];

pub fn outil(nom: &str) -> Option<&'static OutilDef> {
    OUTILS.iter().find(|o| o.nom == nom)
}

/// Le texte qui explique les outils au modèle (protocole texte, valable pour n'importe quel fournisseur).
pub fn description_pour_modele() -> String {
    let mut s = String::from(
        "Tu peux interroger l'application Jarvis de l'utilisateur (état, mémoire, tâches, PC, bots…). \
Pour appeler un outil, réponds UNIQUEMENT par une ligne de la forme [[outil:nom {\"arg\":\"valeur\"}]] et rien d'autre ; \
le résultat te sera renvoyé, puis tu répondras à l'utilisateur. N'invente jamais ces données : utilise les outils. Outils :\n",
    );
    for o in OUTILS.iter() {
        s.push_str(&format!("- {} ({}) : {}\n", o.nom, o.niveau.libelle(), o.aide));
    }
    s
}

#[derive(Default, Clone)]
pub struct EtatPont {
    pub connecte: bool,
    /// « repos », « écoute »… tel que renvoyé par Jarvis.
    pub etat: String,
    /// Pourquoi ça ne marche pas (pour le journal et l'aide).
    pub raison: String,
}

#[derive(Clone)]
pub struct Pont {
    etat: Arc<Mutex<EtatPont>>,
}

fn jeton() -> Option<String> {
    let base = std::env::var_os("JARVIS_JETON_FICHIER")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Jarvis").join("jeton-api")))?;
    let t = std::fs::read_to_string(base).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(2)).timeout(Duration::from_secs(secs)).build()
}

fn avec_jeton(req: ureq::Request) -> ureq::Request {
    match jeton() {
        Some(j) => req.set(ENTETE, &j),
        None => req,
    }
}

fn en_texte(e: ureq::Error) -> String {
    match e {
        ureq::Error::Transport(_) => "Jarvis ne répond pas.".to_string(),
        ureq::Error::Status(401, _) => "Jarvis a refusé le jeton (401).".to_string(),
        ureq::Error::Status(404, _) => "Cette section n'existe pas dans Jarvis (ou il démarre encore).".to_string(),
        ureq::Error::Status(c, _) => format!("Jarvis a répondu une erreur (HTTP {c})."),
    }
}

fn get(chemin: &str, secs: u64) -> Result<Value, String> {
    avec_jeton(agent(secs).get(&format!("{BASE}{chemin}"))).call().map_err(en_texte)?.into_json::<Value>().map_err(|e| e.to_string())
}

fn post(chemin: &str, corps: Value, secs: u64) -> Result<Value, String> {
    avec_jeton(agent(secs).post(&format!("{BASE}{chemin}"))).send_json(corps).map_err(en_texte)?.into_json::<Value>().map_err(|e| e.to_string())
}

impl Pont {
    /// Démarre la surveillance (toutes les 5 s) ; `reveiller` est appelé à chaque changement d'état.
    pub fn demarrer(reveiller: impl Fn() + Send + 'static) -> Pont {
        let pont = Pont { etat: Arc::new(Mutex::new(EtatPont::default())) };
        let p = pont.clone();
        let _ = std::thread::Builder::new().name("pont-jarvis".into()).spawn(move || {
            loop {
                let avant = p.etat().connecte;
                p.rafraichir();
                if p.etat().connecte != avant {
                    reveiller();
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        pont
    }

    pub fn etat(&self) -> EtatPont {
        self.etat.lock().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn connecte(&self) -> bool {
        self.etat().connecte
    }

    /// Une vérification immédiate de GET /etat.
    pub fn rafraichir(&self) {
        let nouveau = if jeton().is_none() {
            EtatPont { connecte: false, etat: String::new(), raison: "pas de jeton : Jarvis n'a jamais démarré sur ce PC".into() }
        } else {
            match get("/etat", 3) {
                Ok(v) if v["ok"].as_bool() != Some(false) => {
                    EtatPont { connecte: true, etat: v["etat"].as_str().unwrap_or("repos").to_string(), raison: String::new() }
                }
                Ok(_) => EtatPont { connecte: false, etat: String::new(), raison: "Jarvis démarre encore".into() },
                Err(e) => EtatPont { connecte: false, etat: String::new(), raison: e },
            }
        };
        if let Ok(mut e) = self.etat.lock() {
            *e = nouveau;
        }
    }

    /// Exécute un outil. L'accord a déjà été obtenu par l'appelant (voir `autorisations`).
    pub fn executer(&self, nom: &str, args: &Value) -> Result<String, String> {
        if !self.connecte() {
            self.rafraichir();
            if !self.connecte() {
                return Err(format!("Jarvis n'est pas connecté ({}).", self.etat().raison));
            }
        }
        let texte_arg = || args["texte"].as_str().unwrap_or("").to_string();
        let v = match nom {
            "jarvis_etat" => get("/etat", 5)?,
            "jarvis_lire" => {
                let s = args["section"].as_str().unwrap_or("").to_lowercase();
                if !SECTIONS.contains(&s.as_str()) {
                    return Err(format!("section inconnue « {s} » (valides : {})", SECTIONS.join(", ")));
                }
                let q = args["q"].as_str().unwrap_or("");
                let chemin = if q.is_empty() { format!("/api/{s}") } else { format!("/api/{s}?q={}", encoder(q)) };
                get(&chemin, 10)?
            }
            "jarvis_outils" => post("/cerveau/outils", json!({}), 10)?,
            "jarvis_demander" => post("/demander", json!({"texte": texte_arg(), "source": "studio"}), 90)?,
            "jarvis_dire" => post("/dire", json!({"texte": texte_arg()}), 10)?,
            "jarvis_micro" => post("/micro", json!({"actif": args["actif"].as_bool().unwrap_or(true)}), 10)?,
            "jarvis_oublier" => post("/oublier", json!({}), 10)?,
            "jarvis_executer" => post("/cerveau/outil", json!({"nom": args["nom"], "args": args["args"]}), 60)?,
            "jarvis_redemarrer" => post("/redemarrer", json!({}), 10)?,
            "jarvis_quitter" => post("/quitter", json!({}), 10)?,
            _ => return Err(format!("outil inconnu : {nom}")),
        };
        Ok(resume(&v, 3500))
    }

    /// Détection par mots-clés (secours si le modèle ne sait pas appeler d'outils) : quelles lectures faire pour cette question ?
    pub fn detecter(question: &str) -> Vec<(&'static str, Value)> {
        let q = sans_accents(&question.to_lowercase());
        let a = |mots: &[&str]| mots.iter().any(|m| q.contains(m));
        let mut sections: Vec<&str> = Vec::new();
        let table: [(&[&str], &str); 8] = [
            (&["memoire", "souviens", "retenu", "retiens"], "memoire"),
            (&["tache", "todo", "a faire"], "taches"),
            (&["rappel"], "rappels"),
            (&["habitude"], "habitudes"),
            (&["routine"], "routines"),
            (&["musique", "chanson", "morceau"], "musique"),
            (&["batterie", "appareil"], "appareils"),
            (&["historique"], "historique"),
        ];
        for (mots, s) in table {
            if a(mots) {
                sections.push(s);
            }
        }
        if a(&["mon pc", "ordinateur", "cpu", "ram", "processeur", "tourne"]) {
            sections.push("pc");
        }
        if a(&["copie", "presse-papier"]) {
            sections.push("copies");
        }
        if a(&["parametre", "reglage"]) && a(&["jarvis"]) {
            sections.push("parametres");
        }
        let outils = a(&["bot", "module", "agent", "outil"]);
        if outils {
            sections.push("routines");
        }
        let mut out = Vec::new();
        if outils || a(&["etat", "statut", "connecte", "marche", "tourne", "jarvis"]) {
            out.push(("jarvis_etat", json!({})));
        }
        if outils {
            out.push(("jarvis_outils", json!({})));
        }
        for s in sections {
            out.push(("jarvis_lire", json!({"section": s, "q": ""})));
        }
        out
    }
}

/// Encodage minimal d'un paramètre d'URL.
fn encoder(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn sans_accents(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '’' => '\'',
            c => c,
        })
        .collect()
}

/// Un JSON résumé en texte court (pour le modèle ou pour l'affichage direct).
pub fn resume(v: &Value, max: usize) -> String {
    let mut s = String::new();
    aplatir(v, 0, &mut s, max);
    if s.chars().count() > max {
        s = s.chars().take(max).collect::<String>() + "…";
    }
    s.trim().to_string()
}

fn aplatir(v: &Value, niveau: usize, out: &mut String, max: usize) {
    if out.len() > max * 2 {
        return;
    }
    let marge = "  ".repeat(niveau);
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == "ok" {
                    continue;
                }
                match x {
                    Value::Object(_) | Value::Array(_) => {
                        out.push_str(&format!("{marge}- {k} :\n"));
                        aplatir(x, niveau + 1, out, max);
                    }
                    Value::Null => {}
                    _ => out.push_str(&format!("{marge}- {k} : {}\n", simple(x))),
                }
            }
        }
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str(&format!("{marge}(vide)\n"));
            }
            for x in a.iter().take(40) {
                match x {
                    Value::Object(_) | Value::Array(_) => {
                        out.push_str(&format!("{marge}•\n"));
                        aplatir(x, niveau + 1, out, max);
                    }
                    _ => out.push_str(&format!("{marge}• {}\n", simple(x))),
                }
            }
        }
        _ => out.push_str(&format!("{marge}{}\n", simple(v))),
    }
}

fn simple(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "oui".into(),
        Value::Bool(false) => "non".into(),
        x => x.to_string(),
    }
}
