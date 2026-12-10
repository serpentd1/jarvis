//! Recherche (et changement après confirmation) des réglages de la page Paramètres, à la voix.
//!
//! Tout ce fichier est pur : le catalogue (`Entree`) vient de reglages.rs (réglages de la barre) et de
//! GET /api/parametres (réglages de Jarvis, servis par Python) ; cerveau.rs fait le lien avec la voix.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::cerveau::normaliser;

/// Nom de la page qui contient les réglages venus de Python.
pub const PAGE_JARVIS: &str = "Jarvis et voix";

#[derive(Clone, Debug, PartialEq)]
pub enum Genre {
    Bool(bool),
    /// `val`, `min`, `max` dans l'unité interne ; on affiche `val * echelle` suivi de `unite`.
    Nombre { val: f64, min: Option<f64>, max: Option<f64>, echelle: f64, unite: String },
    /// `liste` : (valeur, titre) ; `actuel` : la valeur en cours.
    Choix { liste: Vec<(String, String)>, actuel: String },
    Texte,
    /// Bouton, modèle, état… : on le trouve mais on ne le change pas à la voix.
    Fixe,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entree {
    pub page: String,
    pub section: String,
    pub libelle: String,
    /// « ile:12 », « par:3:7 » (barre) ou « py:micro:ding » (Python, section vide : « py::voix »).
    pub cle: String,
    pub genre: Genre,
    /// Valeur lisible telle que l'interface l'affiche (sert pour les genres Texte et Fixe).
    pub valeur: String,
    pub secret: bool,
    pub modifiable: bool,
}

impl Entree {
    /// Peut-on proposer de le changer à la voix ? Jamais un secret, un modèle, ni un texte libre.
    pub fn changeable(&self) -> bool {
        self.modifiable && !self.secret && matches!(self.genre, Genre::Bool(_) | Genre::Nombre { .. } | Genre::Choix { .. })
    }

    pub fn vers_json(&self) -> Value {
        let genre = match &self.genre {
            Genre::Bool(b) => json!({"type": "booleen", "val": b}),
            Genre::Nombre { val, min, max, echelle, unite } => json!({"type": "nombre", "val": val, "min": min, "max": max, "echelle": echelle, "unite": unite}),
            Genre::Choix { liste, actuel } => json!({"type": "choix", "liste": liste.iter().map(|(v, t)| json!([v, t])).collect::<Vec<_>>(), "actuel": actuel}),
            Genre::Texte => json!({"type": "texte"}),
            Genre::Fixe => json!({"type": "fixe"}),
        };
        json!({"page": self.page, "section": self.section, "libelle": self.libelle, "cle": self.cle, "genre": genre, "valeur": self.valeur, "secret": self.secret, "modifiable": self.modifiable})
    }

    pub fn depuis_json(v: &Value) -> Option<Entree> {
        let t = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let g = &v["genre"];
        let genre = match g["type"].as_str()? {
            "booleen" => Genre::Bool(g["val"].as_bool()?),
            "nombre" => Genre::Nombre {
                val: g["val"].as_f64()?,
                min: g["min"].as_f64(),
                max: g["max"].as_f64(),
                echelle: g["echelle"].as_f64().filter(|e| *e != 0.0).unwrap_or(1.0),
                unite: g["unite"].as_str().unwrap_or("").to_string(),
            },
            "choix" => Genre::Choix {
                liste: g["liste"].as_array()?.iter().filter_map(|x| Some((x[0].as_str()?.to_string(), x[1].as_str()?.to_string()))).collect(),
                actuel: g["actuel"].as_str().unwrap_or("").to_string(),
            },
            "texte" => Genre::Texte,
            _ => Genre::Fixe,
        };
        let libelle = t("libelle");
        if libelle.is_empty() {
            return None;
        }
        Some(Entree { page: t("page"), section: t("section"), libelle, cle: t("cle"), genre, valeur: t("valeur"), secret: v["secret"].as_bool().unwrap_or(false), modifiable: v["modifiable"].as_bool().unwrap_or(false) })
    }
}

/// Réglage dont la valeur ne doit jamais être dite ni changée à la voix.
pub fn est_secret(libelle: &str, cle: &str) -> bool {
    let n = normaliser(&format!("{libelle} {cle}"));
    ["mot de passe", "motdepasse", "jeton", "token", "secret", "password", "cle d'api", "cle api", "api key", "identifiant"].iter().any(|m| n.contains(m))
        || n.split(|c: char| !c.is_ascii_alphanumeric()).any(|m| m == "pin")
}

/// Les réglages de Jarvis servis par Python (GET /api/parametres).
pub fn entrees_python(v: &Value) -> Vec<Entree> {
    let mut out = Vec::new();
    let base = |libelle: &str, cle: String, genre: Genre, valeur: String, modifiable: bool| Entree {
        page: PAGE_JARVIS.into(),
        section: String::new(),
        secret: est_secret(libelle, &cle),
        libelle: libelle.into(),
        cle,
        genre,
        valeur,
        modifiable,
    };
    if let Some(actuelle) = v["voix"]["actuelle"].as_str() {
        let liste: Vec<(String, String)> = v["voix"]["liste"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| Some((x["nom"].as_str()?.to_string(), x["titre"].as_str().unwrap_or(x["nom"].as_str()?).to_string())))
            .collect();
        let titre = liste.iter().find(|x| x.0 == actuelle).map(|x| x.1.clone()).unwrap_or_else(|| actuelle.to_string());
        out.push(base("Voix", "py::voix".into(), Genre::Choix { liste, actuel: actuelle.to_string() }, titre, true));
    }
    if let Some(b) = v["demarrage_windows"].as_bool() {
        out.push(base("Lancer Jarvis au démarrage de Windows", "py::demarrage_windows".into(), Genre::Bool(b), String::new(), true));
    }
    for r in v["reglages"].as_array().into_iter().flatten() {
        let (section, cle) = (r["section"].as_str().unwrap_or(""), r["cle"].as_str().unwrap_or(""));
        let libelle = r["libelle"].as_str().unwrap_or("");
        if libelle.is_empty() || cle.is_empty() {
            continue;
        }
        let val = &r["valeur"];
        let (genre, valeur, modifiable) = match r["type"].as_str().unwrap_or("") {
            "booleen" => (Genre::Bool(val.as_bool().unwrap_or(false)), String::new(), true),
            "nombre" => (Genre::Nombre { val: val.as_f64().unwrap_or(0.0), min: Some(0.0), max: None, echelle: 1.0, unite: String::new() }, String::new(), true),
            "choix" => {
                let liste: Vec<(String, String)> = r["choix"].as_array().into_iter().flatten().filter_map(|x| Some((x["valeur"].as_str()?.to_string(), x["titre"].as_str().unwrap_or("").to_string()))).collect();
                let actuel = val.as_str().unwrap_or("").to_string();
                let titre = liste.iter().find(|x| x.0 == actuel).map(|x| x.1.clone()).unwrap_or_else(|| actuel.clone());
                (Genre::Choix { liste, actuel }, titre, true)
            }
            "texte" => (Genre::Texte, val.as_str().unwrap_or("").to_string(), false),
            // « modele » : jamais changé à la voix
            _ => (Genre::Fixe, val.as_str().map(str::to_string).unwrap_or_else(|| val.to_string()), false),
        };
        out.push(Entree { page: PAGE_JARVIS.into(), section: section.into(), secret: est_secret(libelle, cle), libelle: libelle.into(), cle: format!("py:{section}:{cle}"), genre, valeur, modifiable });
    }
    out
}

// ───────────────────────── déclencheurs ─────────────────────────

const MOT_CLE: &str = r"(?:parametres?|reglages?|options?|configurations?)";

/// « est-ce que tu as dans tes paramètres… », « il y a une option pour… ? », « cherche dans les réglages… »,
/// « où je règle… » : une question ou une recherche sur les réglages, pas un ordre. `n` est normalisé.
pub fn declencheur(n: &str) -> bool {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    static C: OnceLock<Regex> = OnceLock::new();
    static D: OnceLock<Regex> = OnceLock::new();
    let mots = n.split(' ').count();
    if !(3..=28).contains(&mots) || ["windows", "internet", "google", "navigateur", "chrome"].iter().any(|m| n.contains(m)) {
        return false;
    }
    // un ordre (« ouvre les paramètres », « mets… ») n'est jamais une recherche
    if ["ouvre", "ouvrir", "lance", "affiche", "montre", "ferme", "va ", "mets", "met ", "passe", "change", "active", "desactive", "supprime", "efface"].iter().any(|d| n.starts_with(d)) {
        return false;
    }
    let re = |c: &'static OnceLock<Regex>, m: String| c.get_or_init(|| Regex::new(&m).expect("motif invalide")).is_match(n);
    re(&A, format!(r"\b(?:tu as|t'as|tu a|il y a|y a|ya|on a|vous avez|existe|y en a)\b.*\b{MOT_CLE}\b"))
        || re(&B, format!(r"^(?:peux tu |tu peux |pourrais tu )?(?:cherche|recherche|trouve)(?: moi)?\b.*\b{MOT_CLE}\b"))
        || re(&C, r"^(?:et )?ou (?:est ce que )?(?:je|on|tu|il)? ?(?:regle|configure|modifie)\b".to_string())
        || re(&D, format!(r"^(?:et )?ou (?:est|se trouve|sont)\b.*\b{MOT_CLE}\b"))
}

const HORS_REGLAGES: &[&str] =
    &["transcription", "whisper", "parakeet", "volume", "luminosite", "alarme", "reveil", "minuteur", "chrono", "musique", "pause", "lecture", "ecran", "telephone", "fenetre", "lampe", "lumiere", "radio", "video", "playlist"];

/// « mets <réglage> à <valeur> » : (nom du réglage, valeur), en texte normalisé. Les ordres qui ressemblent à
/// d'autres commandes (volume, alarme, musique…) ne passent pas.
pub fn commande_changer(n: &str) -> Option<(String, String)> {
    static V: OnceLock<Regex> = OnceLock::new();
    if HORS_REGLAGES.iter().any(|m| n.split(' ').any(|x| x == *m || x.starts_with(m))) {
        return None;
    }
    let r = V.get_or_init(|| Regex::new(r"^(?:mets|met|regle|passe|change|modifie|configure) (?:moi )?(?:le |la |les |l'|mon |ma |mes |un |une |des )?(?:reglage |parametre |option )?(?:de |du |des |d')?(.+)$").unwrap());
    let reste = r.captures(n)?.get(1)?.as_str().to_string();
    let (nom, val) = [" a ", " sur ", " en ", " avec "].iter().filter_map(|s| reste.rfind(s).map(|i| (i, s.len()))).max_by_key(|x| x.0).map(|(i, l)| (reste[..i].to_string(), reste[i + l..].to_string()))?;
    let (nom, val) = (nom.trim().to_string(), val.trim().to_string());
    (!nom.is_empty() && !val.is_empty()).then_some((nom, val))
}

// ───────────────────────── recherche ─────────────────────────

const VIDES: &[&str] = &[
    "un", "une", "le", "la", "les", "l", "des", "du", "de", "d", "truc", "chose", "pour", "que", "qu", "qui", "quoi", "te", "tu", "me", "moi", "toi", "t", "s", "m", "j",
    "je", "il", "elle", "on", "y", "ya", "est", "ce", "c", "ca", "cela", "as", "a", "ai", "avez", "avoir", "existe", "dans", "mes", "tes", "ton", "ta", "mon", "ma", "sa", "ses", "son_",
    "option", "options", "reglage", "reglages", "parametre", "parametres", "configuration", "configurations", "config", "jarvis", "et", "ou", "en", "au", "aux", "sur",
    "avec", "si", "quand", "lui", "cherche", "recherche", "trouve", "trouver", "chercher", "regle", "regler", "change", "changer", "modifie", "modifier", "mets", "mettre",
    "peux", "peut", "pouvoir", "voudrais", "veux", "savoir", "dis", "faire", "fais", "possible", "quelque", "pas", "plus", "pourquoi", "comment", "ici", "alors", "bien", "aussi", "donc",
    "n", "se", "ne", "vous", "nous", "mais", "par", "ils", "eux", "very", "ils", "existent", "quel", "quelle", "est-ce",
];

const SYNONYMES: &[&[&str]] = &[
    &["interrompre", "couper", "stopper", "interrompt"],
    &["parole", "parler", "parlant", "voix", "vocal"],
    &["son", "volume", "audio", "sonore", "bruit"],
    &["vite", "vitesse", "lenteur", "rapide", "lent", "lente", "rapidite"],
    &["micro", "microphone", "ecoute", "ecouter"],
    &["notification", "notif", "alerte", "annonce", "annoncer"],
    &["demarrage", "demarrer", "lancement"],
    &["luminosite", "lumiere", "eclairage"],
    &["theme", "apparence", "couleur"],
    &["heure", "horloge"],
];

/// Radical simple : pluriels, -er, -é, -e.
fn radical(m: &str) -> String {
    for suf in ["ements", "ement", "ations", "ation", "ants", "ant", "ees", "ee", "ers", "er", "ez", "es", "e", "s", "x"] {
        if let Some(d) = m.strip_suffix(suf) {
            if d.chars().count() >= 3 {
                return d.to_string();
            }
        }
    }
    m.to_string()
}

/// (mot normalisé, radical) des mots utiles d'un texte.
fn jetons(t: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for m in normaliser(t).split(|c: char| !c.is_ascii_alphanumeric()) {
        if m.chars().count() < 2 || VIDES.contains(&m) {
            continue;
        }
        let r = radical(m);
        if !out.iter().any(|x| x.1 == r) {
            out.push((m.to_string(), r));
        }
    }
    out
}

fn groupe(r: &str) -> Option<usize> {
    SYNONYMES.iter().position(|g| g.iter().any(|m| radical(m) == r))
}

/// Poids d'une correspondance entre un mot de la demande et un mot d'un réglage : 1 (même radical), 0,6 (synonyme).
fn poids(q: &(String, String), t: &(String, String)) -> f64 {
    if q.1 == t.1 {
        1.0 + if q.0 == t.0 { 0.2 } else { 0.0 }
    } else if groupe(&q.1).is_some() && groupe(&q.1) == groupe(&t.1) {
        0.6
    } else {
        0.0
    }
}

struct Eval {
    score: f64,
    couverts: usize,
    couverts_libelle: usize,
}

fn evaluer(e: &Entree, q: &[(String, String)]) -> Eval {
    // le libellé sans sa parenthèse (explication) ; la parenthèse, la section, la page et la clé comptent moins
    let (principal, aide) = match e.libelle.find('(') {
        Some(i) => (&e.libelle[..i], &e.libelle[i..]),
        None => (&e.libelle[..], ""),
    };
    let lib = jetons(principal);
    let autres: Vec<(String, String)> = jetons(&format!("{aide} {} {} {}", e.section, e.page, e.cle.replace([':', '_'], " ")));
    let mut couvert = vec![0u8; q.len()]; // 1 = par le libellé, 2 = par le reste
    let (mut score, mut inutiles) = (0.0, 0.0);
    for t in &lib {
        let mut meilleur = 0.0f64;
        for (i, qq) in q.iter().enumerate() {
            let p = poids(qq, t);
            if p > 0.0 {
                couvert[i] = 1;
            }
            meilleur = meilleur.max(p);
        }
        if meilleur > 0.0 {
            score += meilleur;
        } else {
            inutiles += 0.25;
        }
    }
    for (i, qq) in q.iter().enumerate() {
        if couvert[i] == 0 {
            let p = autres.iter().map(|t| poids(qq, t)).fold(0.0, f64::max);
            if p > 0.0 {
                score += 0.4 * p;
                couvert[i] = 2;
            }
        }
    }
    Eval { score: score - f64::min(inutiles, 1.0), couverts: couvert.iter().filter(|c| **c > 0).count(), couverts_libelle: couvert.iter().filter(|c| **c == 1).count() }
}

/// Mots utiles d'une demande (pour l'affichage dans les logs et les tests).
pub fn mots_utiles(requete: &str) -> Vec<String> {
    jetons(requete).into_iter().map(|x| x.1).collect()
}

/// Les réglages qui répondent le mieux à la demande (le meilleur d'abord), 3 au plus par défaut.
pub fn chercher<'a>(entrees: &'a [Entree], requete: &str, max: usize) -> Vec<&'a Entree> {
    let q = jetons(requete);
    if q.is_empty() {
        return Vec::new();
    }
    let mut notes: Vec<(f64, usize, &Entree)> = entrees
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let ev = evaluer(e, &q);
            let couverture = ev.couverts as f64 / q.len() as f64;
            (ev.score >= 0.9 && couverture >= 0.5 && ev.couverts_libelle >= 1).then_some((ev.score + couverture, i, e))
        })
        .collect();
    notes.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    notes.into_iter().take(max).map(|x| x.2).collect()
}

/// Pour « mets X à Y » : le réglage qu'on peut changer dont le libellé contient TOUS les mots de X (sinon None,
/// et la commande suit son chemin normal).
pub fn chercher_strict<'a>(entrees: &'a [Entree], nom: &str) -> Option<&'a Entree> {
    let q = jetons(nom);
    if q.is_empty() {
        return None;
    }
    entrees
        .iter()
        .filter(|e| e.changeable())
        .map(|e| (evaluer(e, &q), e))
        .filter(|(ev, _)| ev.couverts_libelle == q.len() && ev.score >= 0.9)
        .max_by(|a, b| a.0.score.partial_cmp(&b.0.score).unwrap_or(std::cmp::Ordering::Equal))
        .map(|x| x.1)
}

/// Messages du repli IA : la liste compacte des libellés (numérotés) et la demande.
pub fn messages_repli(entrees: &[Entree], requete: &str) -> Vec<Value> {
    let liste: String = entrees.iter().enumerate().take(400).map(|(i, e)| format!("{i}: {} ({})\n", libelle_parle(&e.libelle), e.page)).collect();
    vec![
        json!({"role": "system", "content": "Tu aides à retrouver un réglage dans la liste des paramètres d'une application. Réponds UNIQUEMENT par un JSON \
{\"indices\": [numéros]} : jusqu'à 3 numéros de la liste qui correspondent à la demande, le meilleur d'abord, ou une liste vide si aucun ne correspond."}),
        json!({"role": "user", "content": format!("Liste :\n{liste}\nDemande : {requete}")}),
    ]
}

/// Lit {"indices":[…]} (ou une liste seule) : au plus 3 numéros valides, sans doublon.
pub fn lire_indices(texte: &str, n: usize) -> Vec<usize> {
    let v: Option<Value> = match (texte.find('{'), texte.rfind('}')) {
        (Some(a), Some(b)) if a < b => serde_json::from_str(&texte[a..=b]).ok(),
        _ => match (texte.find('['), texte.rfind(']')) {
            (Some(a), Some(b)) if a < b => serde_json::from_str(&texte[a..=b]).ok(),
            _ => None,
        },
    };
    let Some(v) = v else { return Vec::new() };
    let liste = if v.is_array() { v } else { v["indices"].clone() };
    let mut out: Vec<usize> = Vec::new();
    for x in liste.as_array().into_iter().flatten() {
        if let Some(i) = x.as_u64().map(|i| i as usize).or_else(|| x.as_str().and_then(|s| s.trim().parse().ok())) {
            if i < n && !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out.truncate(3);
    out
}

// ───────────────────────── réponses parlées ─────────────────────────

/// Libellé dit à voix haute : sans la parenthèse d'explication ni les guillemets français.
pub fn libelle_parle(l: &str) -> String {
    let mut s = String::new();
    let mut prof = 0;
    for c in l.chars() {
        match c {
            '(' => prof += 1,
            ')' if prof > 0 => prof -= 1,
            '«' | '»' | '"' => {}
            _ if prof == 0 => s.push(c),
            _ => {}
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn nombre_parle(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 { format!("{}", v.round() as i64) } else { format!("{v:.1}").replace('.', ",") }
}

pub fn valeur_nombre(val: f64, echelle: f64, unite: &str) -> String {
    let n = nombre_parle(val * echelle);
    match unite.trim() {
        "" => n,
        "%" => format!("{n} pour cent"),
        u => format!("{n} {u}"),
    }
}

/// « activé », « 50 pour cent », « Whisper »… La valeur d'un secret n'est jamais dite.
pub fn valeur_parlee(e: &Entree) -> String {
    if e.secret {
        return "renseigné, mais je ne le dis pas".into();
    }
    match &e.genre {
        Genre::Bool(b) => if *b { "activé" } else { "désactivé" }.into(),
        Genre::Nombre { val, echelle, unite, .. } => valeur_nombre(*val, *echelle, unite),
        Genre::Choix { liste, actuel } => liste.iter().find(|x| x.0 == *actuel).map(|x| x.1.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| if e.valeur.is_empty() { actuel.clone() } else { e.valeur.clone() }),
        Genre::Texte | Genre::Fixe => {
            let v: String = e.valeur.chars().take(60).collect();
            if v.trim().is_empty() { "vide".into() } else { v }
        }
    }
}

/// La réponse à « tu as un réglage pour… ? » et, si on peut le changer, la question de confirmation.
pub struct Reponse {
    pub texte: String,
    /// Entrée à changer, nouvelle valeur (pour l'écriture), et la valeur dite à voix haute.
    pub proposition: Option<(Entree, Value, String)>,
}

pub fn reponse_recherche(trouves: &[&Entree]) -> Reponse {
    let Some(a) = trouves.first() else { return Reponse { texte: "Non, je n'ai pas de réglage pour ça.".into(), proposition: None } };
    let mut t = format!("Oui : dans Paramètres, page {}, il y a « {} », actuellement {}.", a.page, libelle_parle(&a.libelle), valeur_parlee(a));
    let second = trouves.get(1);
    if let Some(b) = second {
        t.push_str(&format!(" Il y a aussi « {} », dans la page {}.", libelle_parle(&b.libelle), b.page));
    }
    let mut proposition = None;
    if a.changeable() {
        match &a.genre {
            Genre::Bool(b) => {
                let cible = !*b;
                let q = match (second.is_some(), cible) {
                    (true, true) => "Pour le premier, tu veux que je l'active ?",
                    (true, false) => "Pour le premier, tu veux que je le désactive ?",
                    (false, true) => "Tu veux que je l'active ?",
                    (false, false) => "Tu veux que je le désactive ?",
                };
                t.push(' ');
                t.push_str(q);
                proposition = Some(((*a).clone(), json!(cible), if cible { "activé".to_string() } else { "désactivé".to_string() }));
            }
            Genre::Nombre { val, echelle, unite, .. } => {
                t.push_str(&format!(" Dis-moi par exemple : mets {} à {}.", libelle_parle(&a.libelle), valeur_nombre(*val, *echelle, unite)));
            }
            Genre::Choix { liste, actuel } => {
                if let Some(autre) = liste.iter().find(|x| x.0 != *actuel && !x.1.is_empty()) {
                    t.push_str(&format!(" Dis-moi par exemple : mets {} à {}.", libelle_parle(&a.libelle), autre.1));
                }
            }
            _ => {}
        }
    }
    Reponse { texte: t, proposition }
}

// ───────────────────────── valeur demandée ─────────────────────────

/// Valide la valeur dite par l'utilisateur pour ce réglage : la valeur à écrire, ou la phrase d'erreur à dire.
pub fn valider(e: &Entree, dit: &str) -> Result<Value, String> {
    let n = normaliser(dit);
    let lib = libelle_parle(&e.libelle);
    match &e.genre {
        Genre::Bool(_) => {
            let m: Vec<&str> = n.split(' ').collect();
            let oui = ["oui", "active", "activer", "on", "vrai", "allume", "allumer", "actif", "active", "marche"];
            let non = ["non", "desactive", "desactiver", "off", "faux", "eteint", "eteins", "inactif", "coupe", "couper", "arrete"];
            if m.iter().any(|x| non.contains(x)) {
                Ok(json!(false))
            } else if m.iter().any(|x| oui.contains(x)) {
                Ok(json!(true))
            } else {
                Err(format!("« {lib} » s'active ou se désactive : dis-moi « activé » ou « désactivé »."))
            }
        }
        Genre::Nombre { min, max, echelle, unite, .. } => {
            static N: OnceLock<Regex> = OnceLock::new();
            let r = N.get_or_init(|| Regex::new(r"-?\d+(?:[.,]\d+)?").unwrap());
            // « 1,5 » devient « 1 5 » une fois normalisé : deux nombres collés, le second court = une décimale
            let n = Regex::new(r"^(-?\d+) (\d{1,2})(?: |$)").unwrap().replace(&n, "$1.$2").to_string();
            let Some(x) = r.find(&n).and_then(|m| m.as_str().replace(',', ".").parse::<f64>().ok()) else {
                return Err(format!("Il me faut un nombre pour « {lib} »."));
            };
            let interne = x / echelle;
            let bas = min.is_some_and(|m| interne < m - 1e-9);
            let haut = max.is_some_and(|m| interne > m + 1e-9);
            if bas || haut {
                let borne = match (min, max) {
                    (Some(a), Some(b)) => format!("c'est entre {} et {}", valeur_nombre(*a, *echelle, unite), valeur_nombre(*b, *echelle, unite)),
                    (Some(a), None) => format!("c'est au moins {}", valeur_nombre(*a, *echelle, unite)),
                    (None, Some(b)) => format!("c'est au plus {}", valeur_nombre(*b, *echelle, unite)),
                    _ => String::new(),
                };
                return Err(format!("Je ne peux pas mettre « {lib} » à {} : {borne}.", nombre_parle(x)));
            }
            Ok(json!(interne))
        }
        Genre::Choix { liste, .. } => {
            let cherche = |f: &dyn Fn(&str, &str) -> bool| -> Vec<&(String, String)> { liste.iter().filter(|(v, t)| f(&normaliser(v), &normaliser(t))).collect() };
            let mut trouves = cherche(&|v, t| v == n || t == n);
            if trouves.is_empty() {
                trouves = cherche(&|v, t| (!t.is_empty() && (t.contains(&n) || n.contains(t))) || (!v.is_empty() && v.len() > 1 && n.contains(v)));
            }
            match trouves.as_slice() {
                [un] => Ok(json!(un.0)),
                [] => Err(format!("Pour « {lib} », je connais : {}.", liste.iter().take(6).map(|x| if x.1.is_empty() { x.0.clone() } else { x.1.clone() }).collect::<Vec<_>>().join(", "))),
                _ => Err(format!("Plusieurs choix correspondent pour « {lib} » : précise.")),
            }
        }
        _ => Err("Je ne change pas ce réglage à la voix : ouvre la page des Paramètres.".into()),
    }
}

/// La valeur à écrire, dite à voix haute (« activé », « 50 pour cent », « Whisper »).
pub fn valeur_ecrite_parlee(e: &Entree, v: &Value) -> String {
    match &e.genre {
        Genre::Bool(_) => if v.as_bool() == Some(true) { "activé" } else { "désactivé" }.into(),
        Genre::Nombre { echelle, unite, .. } => valeur_nombre(v.as_f64().unwrap_or(0.0), *echelle, unite),
        Genre::Choix { liste, .. } => liste.iter().find(|x| Some(x.0.as_str()) == v.as_str()).map(|x| x.1.clone()).unwrap_or_else(|| v.to_string()),
        _ => v.to_string(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn e(page: &str, section: &str, libelle: &str, genre: Genre) -> Entree {
        Entree { page: page.into(), section: section.into(), libelle: libelle.into(), cle: String::new(), genre, valeur: String::new(), secret: false, modifiable: true }
    }

    /// Catalogue factice : les réglages de la page Jarvis, y compris les trois nouveaux de l'autre développeur.
    pub fn catalogue() -> Vec<Entree> {
        let nb = |v: f64| Genre::Nombre { val: v, min: Some(0.0), max: Some(5.0), echelle: 1.0, unite: "s".into() };
        vec![
            e(PAGE_JARVIS, "", "Transcription de ta voix", Genre::Choix { liste: vec![("parakeet".into(), "Parakeet".into()), ("large-v3-turbo".into(), "Whisper".into())], actuel: "parakeet".into() }),
            e(PAGE_JARVIS, "", "Sensibilité du « Hey Jarvis » (petit = réagit plus facilement)", nb(0.5)),
            e(PAGE_JARVIS, "", "Écoute après sa réponse (secondes, 0 = non)", nb(4.0)),
            e(PAGE_JARVIS, "", "Petit « ding » quand il écoute", Genre::Bool(true)),
            e(PAGE_JARVIS, "", "Lenteur de la voix (1 = normal)", Genre::Nombre { val: 1.0, min: Some(0.5), max: Some(2.0), echelle: 1.0, unite: String::new() }),
            e(PAGE_JARVIS, "", "Annonces à voix haute", Genre::Bool(false)),
            e(PAGE_JARVIS, "", "Couper la parole à Jarvis en parlant", Genre::Bool(true)),
            e(PAGE_JARVIS, "", "Mots pour couper la parole", Genre::Texte),
            e(PAGE_JARVIS, "", "Baisser sa voix quand je lui coupe la parole", Genre::Bool(true)),
            e("Notifications", "", "Sons des notifications", Genre::Bool(true)),
            e("Météo", "", "Afficher la météo", Genre::Bool(true)),
            e("Apparence", "", "Arrondi des coins", Genre::Nombre { val: 20.0, min: Some(6.0), max: Some(40.0), echelle: 1.0, unite: "px".into() }),
            e("Heure et date", "", "Transparence du fond", Genre::Nombre { val: 0.5, min: Some(0.0), max: Some(1.0), echelle: 100.0, unite: "%".into() }),
        ]
    }

    #[test]
    fn declencheur_phrases_qui_doivent_declencher() {
        for p in [
            "est-ce que tu as dans tes paramètres un truc pour couper la parole",
            "est-ce que t'as un réglage pour la vitesse de la voix",
            "il y a une option pour la météo dans les paramètres ?",
            "cherche dans les réglages la couleur",
            "cherche-moi un réglage pour les notifications",
            "où je règle la vitesse de la voix",
            "où est-ce que je règle le micro",
            "où est l'option pour couper la parole",
            "est-ce qu'il existe une option pour les animations",
        ] {
            assert!(declencheur(&normaliser(p)), "{p}");
        }
    }

    #[test]
    fn declencheur_phrases_qui_ne_doivent_pas_declencher() {
        for p in [
            "ouvre les paramètres",
            "ouvre les paramètres de la souris",
            "mets le volume à 50",
            "est-ce que tu as faim",
            "il y a quoi au programme demain",
            "cherche sur internet les paramètres de Windows",
            "où est mon téléphone",
            "où je trouve du pain",
            "va dans les réglages",
            "quel temps fait-il",
            "règle une alarme à 7 heures",
        ] {
            assert!(!declencheur(&normaliser(p)), "{p}");
        }
    }

    #[test]
    fn recherche_du_nouveau_reglage_de_parole() {
        let c = catalogue();
        let r = chercher(&c, "est-ce que t'as un truc pour te couper la parole", 3);
        assert_eq!(r.first().map(|x| x.libelle.as_str()), Some("Couper la parole à Jarvis en parlant"));
        assert!(r.iter().any(|x| x.libelle == "Mots pour couper la parole"));
        assert!(r.len() <= 3);
        let r = chercher(&c, "est-ce que tu peux t'interrompre quand je parle", 3);
        assert_eq!(r.first().map(|x| x.libelle.as_str()), Some("Couper la parole à Jarvis en parlant"));
    }

    #[test]
    fn recherche_synonymes_accents_et_pluriels() {
        let c = catalogue();
        let premier = |q: &str| chercher(&c, q, 3).first().map(|x| x.libelle.clone());
        assert_eq!(premier("tu peux parler plus vite").as_deref(), Some("Lenteur de la voix (1 = normal)"));
        assert_eq!(premier("un réglage pour le meteo").as_deref(), Some("Afficher la météo"));
        assert_eq!(premier("les coins arrondis").as_deref(), Some("Arrondi des coins"));
        assert_eq!(premier("le ding du micro").as_deref(), Some("Petit « ding » quand il écoute"));
        assert_eq!(premier("les annonces vocales").as_deref(), Some("Annonces à voix haute"));
        // par la page
        assert_eq!(premier("transparence").as_deref(), Some("Transparence du fond"));
    }

    #[test]
    fn recherche_sans_resultat() {
        let c = catalogue();
        assert!(chercher(&c, "est-ce que tu as un réglage pour la cuisine", 3).is_empty());
        assert!(chercher(&c, "est-ce que t'as un truc", 3).is_empty());
        assert!(chercher(&c, "", 3).is_empty());
        let r = reponse_recherche(&[]);
        assert_eq!(r.texte, "Non, je n'ai pas de réglage pour ça.");
    }

    #[test]
    fn mots_vides_et_radicaux() {
        assert_eq!(mots_utiles("est-ce que t'as un truc pour te couper la parole"), vec!["coup", "parol"]);
        assert_eq!(mots_utiles("Les paramètres de météo"), vec!["meteo"]);
    }

    #[test]
    fn reponse_parlee_bool_avec_proposition() {
        let c = catalogue();
        let t = chercher(&c, "couper la parole", 2);
        let r = reponse_recherche(&t);
        assert!(r.texte.starts_with("Oui : dans Paramètres, page Jarvis et voix, il y a « Couper la parole à Jarvis en parlant », actuellement activé."), "{}", r.texte);
        assert!(r.texte.contains("Il y a aussi"));
        assert!(r.texte.ends_with("Pour le premier, tu veux que je le désactive ?"), "{}", r.texte);
        let (ent, v, dit) = r.proposition.unwrap();
        assert_eq!(v, json!(false));
        assert_eq!(dit, "désactivé");
        assert_eq!(ent.libelle, "Couper la parole à Jarvis en parlant");
        // un seul résultat, réglage désactivé : « Tu veux que je l'active ? »
        let a = catalogue().into_iter().find(|x| x.libelle == "Annonces à voix haute").unwrap();
        let r = reponse_recherche(&[&a]);
        assert!(r.texte.ends_with("Tu veux que je l'active ?"), "{}", r.texte);
        assert_eq!(r.proposition.unwrap().1, json!(true));
    }

    #[test]
    fn reponse_parlee_nombre_et_texte() {
        let c = catalogue();
        let r = reponse_recherche(&chercher(&c, "arrondi des coins", 1));
        assert!(r.texte.contains("actuellement 20 px."), "{}", r.texte);
        assert!(r.texte.ends_with("Dis-moi par exemple : mets Arrondi des coins à 20 px."), "{}", r.texte);
        assert!(r.proposition.is_none());
        let r = reponse_recherche(&chercher(&c, "transparence", 1));
        assert!(r.texte.contains("actuellement 50 pour cent"), "{}", r.texte);
        // un texte libre : on dit où il est, sans rien proposer
        let r = reponse_recherche(&chercher(&c, "mots pour couper", 1));
        assert!(r.texte.contains("Mots pour couper la parole"));
        assert!(!r.texte.contains("Dis-moi"));
    }

    #[test]
    fn secrets_et_modeles_jamais_proposes() {
        let mut s = e("Comptes", "", "Mot de passe Discord", Genre::Texte);
        s.secret = est_secret(&s.libelle, "");
        s.valeur = "abc".into();
        assert!(s.secret && !s.changeable());
        assert!(!valeur_parlee(&s).contains("abc"));
        let mut b = e("IA", "", "Jeton de l'API", Genre::Bool(true));
        b.secret = est_secret(&b.libelle, "");
        assert!(!b.changeable());
        assert!(est_secret("Code PIN Pronote", "") && est_secret("Clé d'API", "") && !est_secret("Voix", ""));
        let py = entrees_python(&json!({"reglages": [{"section": "ia", "cle": "modele", "type": "modele", "libelle": "Modèle de l'IA", "valeur": "x"}]}));
        assert!(!py[0].changeable());
    }

    #[test]
    fn commande_de_changement() {
        assert_eq!(commande_changer("mets l'arrondi des coins a 30"), Some(("arrondi des coins".into(), "30".into())));
        assert_eq!(commande_changer("regle la lenteur de la voix sur 1.5"), Some(("lenteur de la voix".into(), "1.5".into())));
        assert_eq!(commande_changer("passe les annonces a voix haute en desactive"), Some(("annonces a voix haute".into(), "desactive".into())));
        for p in ["mets le volume a 50", "regle une alarme a 7 heures", "mets la musique sur pause", "mets un minuteur sur 5 minutes", "ouvre chrome", "mets la lumiere a fond"] {
            assert_eq!(commande_changer(p), None, "{p}");
        }
        let c = catalogue();
        assert_eq!(chercher_strict(&c, "arrondi des coins").map(|x| x.libelle.as_str()), Some("Arrondi des coins"));
        assert_eq!(chercher_strict(&c, "annonces a voix haute").map(|x| x.libelle.as_str()), Some("Annonces à voix haute"));
        // un mot inconnu : pas de réglage, la commande suit son chemin
        assert!(chercher_strict(&c, "cuisine").is_none());
        assert!(chercher_strict(&c, "arrondi cuisine").is_none());
        // un texte libre n'est jamais changé
        assert!(chercher_strict(&c, "mots pour couper la parole").is_none());
    }

    #[test]
    fn validation_des_valeurs() {
        let c = catalogue();
        let g = |l: &str| c.iter().find(|x| x.libelle.starts_with(l)).unwrap().clone();
        let arrondi = g("Arrondi");
        assert_eq!(valider(&arrondi, "30 pixels"), Ok(json!(30.0)));
        assert!(valider(&arrondi, "100").unwrap_err().contains("entre 6 px et 40 px"));
        assert!(valider(&arrondi, "beaucoup").is_err());
        // pourcentage : 80 % → 0,8 en interne
        assert_eq!(valider(&g("Transparence"), "80 %"), Ok(json!(0.8)));
        assert!(valider(&g("Transparence"), "150").is_err());
        // booléen
        assert_eq!(valider(&g("Annonces"), "activé"), Ok(json!(true)));
        assert_eq!(valider(&g("Annonces"), "désactivé"), Ok(json!(false)));
        assert_eq!(valider(&g("Annonces"), "non"), Ok(json!(false)));
        assert!(valider(&g("Annonces"), "bleu").is_err());
        // choix
        assert_eq!(valider(&g("Transcription"), "whisper"), Ok(json!("large-v3-turbo")));
        assert!(valider(&g("Transcription"), "banane").unwrap_err().contains("Parakeet"));
        assert_eq!(valeur_ecrite_parlee(&g("Transcription"), &json!("large-v3-turbo")), "Whisper");
    }

    #[test]
    fn lecture_du_catalogue_python() {
        let v = json!({
            "voix": {"actuelle": "siwis", "liste": [{"nom": "siwis", "titre": "Siwis"}, {"nom": "tom", "titre": "Tom"}]},
            "demarrage_windows": false,
            "reglages": [
                {"section": "micro", "cle": "ding", "type": "booleen", "libelle": "Petit « ding » quand il écoute", "valeur": true},
                {"section": "voix", "cle": "lenteur", "type": "nombre", "libelle": "Lenteur de la voix (1 = normal)", "valeur": 1.1},
                {"section": "micro", "cle": "appareil", "type": "choix", "libelle": "Micro de Jarvis", "valeur": "", "choix": [{"valeur": "", "titre": "Celui de Windows"}, {"valeur": "usb", "titre": "Micro USB"}]},
                {"section": "annonces", "cle": "ne_pas_deranger", "type": "texte", "libelle": "Ne pas déranger", "valeur": "22:00-07:00"}
            ]
        });
        let p = entrees_python(&v);
        assert_eq!(p.len(), 6);
        assert!(p.iter().all(|x| x.page == PAGE_JARVIS));
        assert_eq!(p[0].cle, "py::voix");
        assert_eq!(p[1].cle, "py::demarrage_windows");
        assert_eq!(p[2].cle, "py:micro:ding");
        assert_eq!(p[2].genre, Genre::Bool(true));
        assert_eq!(valeur_parlee(&p[4]), "Celui de Windows");
        assert!(!p[5].changeable());
        // aller-retour JSON vers la barre
        for x in &p {
            assert_eq!(Entree::depuis_json(&x.vers_json()).as_ref(), Some(x));
        }
    }

    #[test]
    fn repli_ia_indices() {
        assert_eq!(lire_indices("{\"indices\": [2, 0, 2, 9, 1]}", 5), vec![2, 0, 1]);
        assert_eq!(lire_indices("voici [1, \"3\"]", 5), vec![1, 3]);
        assert!(lire_indices("{\"indices\": []}", 5).is_empty());
        assert!(lire_indices("aucun", 5).is_empty());
        let m = messages_repli(&catalogue(), "un truc");
        assert!(m[1]["content"].as_str().unwrap().contains("6: Couper la parole à Jarvis en parlant (Jarvis et voix)"));
    }
}
