//! Memoire a long terme en GRAPHE (port de modules/memoire.py) : chaque souvenir est un noeud relie aux autres.
//! La memoire est un COFFRE OBSIDIAN : une note .md par souvenir dans le dossier de son type
//! (`[memoire] coffre`, defaut `Documents\Jarvis\Memoire`), avec ses liens « - aime [[Le foot]] ».
//! Memes fichiers, meme format que la version Python (y compris `donnees\memoire.sauvegarde.json`).

use crate::commun::{arrondi, debut, f, jour_heure_local, maintenant_s, param, s};
use crate::ia;
use jarvis_registre::{Args, Ctx, Module, Param, Registre, Resultat, appel, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub struct Memoire;

pub const TYPES: [&str; 11] = ["moi", "personne", "lieu", "ecole", "projet", "preference", "habitude", "activite", "objet", "evenement", "autre"];
const MOTS_VIDES: [&str; 40] = [
    "le", "la", "les", "un", "une", "des", "de", "du", "d", "l", "et", "a", "au", "aux", "en", "mon", "ma", "mes", "ton", "ta", "tes", "son", "sa", "ses", "je", "tu", "il", "elle", "on", "que", "qui", "quoi", "est", "ce", "ca", "pour", "avec",
    "sur", "dans", "pas",
];
const MOTS_VIDES_SUITE: [&str; 4] = ["ne", "plus", "moi", "toi"];
const JOUR: f64 = 86400.0;
const RAISONS_SURES: [&str; 5] = ["date seule", "heure ou durée seule", "commande ponctuelle", "nombre seul", "trop court"];

fn vide(m: &str) -> bool {
    MOTS_VIDES.contains(&m) || MOTS_VIDES_SUITE.contains(&m)
}

fn re(motif: &str) -> Regex {
    Regex::new(motif).unwrap_or_else(|e| panic!("regex {motif:?} : {e}"))
}

macro_rules! regex_statique {
    ($nom:ident, $motif:expr) => {
        fn $nom() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| re($motif))
        }
    };
}

regex_statique!(notes_re, r"moyenne|bulletin|/\s?20\b|sur 20|\bune note\b|\bmes notes\b|\bses notes\b|\bnote de\b");
regex_statique!(
    sensible_re,
    r"(?i)\b(?:mot de passe|password|passphrase|code pin|code de verification|code de securite|code sms|cles? api|api key|access token|token|jeton d acces|bearer)\b"
);
regex_statique!(jeton_re, r"(?i)\b(?:gh[pousr]_[a-z0-9_]{20,}|github_pat_[a-z0-9_]{20,}|glpat-[a-z0-9_-]{20,})\b");
regex_statique!(
    renvoi_re,
    r"\b(?:ca|cela|celui ci|celui la|celle ci|celle la|ce lien|cette adresse|cette page|ce site|cet onglet|cette commande|ce truc|ce que|ce qu'|comme ca|la meme chose|la dessus|ici)\b"
);
regex_statique!(page_re, r"\b(?:ce|cet|cette|le|la|l')\s?(?:lien|page|site|onglet|adresse|url)\b");
regex_statique!(adresse_re, r"(?i)https?://|www\.|\b[\w-]+\.(?:fr|com|net|org|io|be|ch|eu)\b|start-process|\.exe\b|powershell");
regex_statique!(
    scolaire_re,
    r"\bemploi du temps\b|\bsemaine [ab]\b|\bdevoirs?\b|\binterro|\bcontrole\b|\bcours\b.*\b(?:lundi|mardi|mercredi|jeudi|vendredi|matin|apres midi)\b|\b(?:lundi|mardi|mercredi|jeudi|vendredi)\b.*\b(?:matin|apres midi|cours)\b"
);
regex_statique!(ligne_lien_re, r"^- (?P<r>.+?) \[\[(?P<b>[^\]|#]+)(?:\|[^\]]*)?\]\](?: %%(?P<t>[\d.]+)%%)?\s*$");
regex_statique!(interdits_re, r#"[\\/:*?"<>|#^\[\]%]"#);

const MOIS: &str = "janvier|fevrier|mars|avril|mai|juin|juillet|aout|septembre|octobre|novembre|decembre";
const JOURS: &str = "lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche";

fn bruit() -> &'static Vec<(&'static str, Regex)> {
    static R: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    R.get_or_init(|| {
        vec![
            (
                "date seule",
                re(&format!(
                    r"(?i)^(?:(?:le|du|au|en|depuis|jusqu au) )?(?:(?:{JOURS}) ?)?(?:\d{{1,2}}(?:er)? (?:{MOIS})(?: \d{{2,4}})?|\d{{1,2}} \d{{1,2}}(?: \d{{2,4}})?|\d{{4}}|{JOURS}|{MOIS}(?: \d{{4}})?)$|^(?:aujourd'?hui|aujourd hui|demain|hier|apres demain|ce soir|ce matin|cet apres midi|cette semaine|la semaine prochaine|ce week end|le week end)$"
                )),
            ),
            (
                "heure ou durée seule",
                re(r"(?i)^(?:(?:a|vers|pour|dans|pendant|de) )?(?:\d{1,2} ?h(?: ?\d{2})?|\d{1,2} heures?(?: \d{1,2})?|\d+ ?(?:min|minutes?|secondes?|sec|s|heures?|jours?|semaines?|mois|ans?))$"),
            ),
            ("commande ponctuelle", re(r"(?i)\b(?:alarme|minuteur|chrono|chronometre|reveil|rappel|timer)\b.*\d|\d.*\b(?:alarme|minuteur|chrono|reveil|rappel|timer)\b")),
            ("nombre seul", re(r"(?i)^\d+(?:[ ,.]\d+)?(?: ?%| ?euros?)?$")),
        ]
    })
}

pub fn contient_secret(textes: &[&str]) -> bool {
    let brut = textes.join(" ");
    sensible_re().is_match(&normaliser(&brut)) || jeton_re().is_match(&brut)
}

pub fn cle(nom: &str) -> String {
    let n = normaliser(nom).replace(' ', "_");
    let n = debut(&n, 60);
    if n.is_empty() { "?".into() } else { n }
}

fn cle_doublon(nom: &str) -> String {
    let mut mots = Vec::new();
    for m in normaliser(nom).replace('\'', " ").split_whitespace() {
        if vide(m) {
            continue;
        }
        let mut m = m.to_string();
        if m.chars().count() > 3 && (m.ends_with('s') || m.ends_with('x')) {
            m.pop();
        }
        mots.push(m);
    }
    mots.sort();
    mots.join(" ")
}

fn racines(texte: &str) -> Vec<String> {
    let mut out = Vec::new();
    for m in normaliser(texte).replace('\'', " ").split_whitespace() {
        if vide(m) || ["j", "qu", "m", "t", "s", "n", "c"].contains(&m) {
            continue;
        }
        let mut m = m.to_string();
        if m.chars().count() > 3 && (m.ends_with('s') || m.ends_with('x')) {
            m.pop();
        }
        out.push(m);
    }
    out
}

fn correspond(mot: &str, mots: &[String]) -> bool {
    mots.iter().any(|w| w == mot || (w.chars().count().min(mot.chars().count()) >= 4 && (w.starts_with(mot) || mot.starts_with(w.as_str()))))
}

/// Souvenirs qui ressemblent a du bruit (dates, heures, bouts de phrases, doublons...), jamais « Moi »
/// ni les souvenirs gardes. Chaque suggestion : {id, nom, raison, vers}.
pub fn analyser(noeuds: &[Value], liens: &[Value], maintenant: f64) -> Vec<Value> {
    let mut nb: HashMap<String, i64> = HashMap::new();
    let mut explicites: HashSet<String> = HashSet::new();
    for l in liens {
        for k in ["a", "b"] {
            *nb.entry(s(l, k).to_string()).or_default() += 1;
        }
        let rel = s(l, "relation").to_lowercase();
        if s(l, "a") == "moi" && (rel == "a dit" || rel == "a noté" || rel == "a note") {
            explicites.insert(s(l, "b").to_string());
        }
    }
    let candidats: Vec<&Value> = noeuds.iter().filter(|n| s(n, "id") != "moi" && !n.get("texte").is_some_and(|t| !matches!(t, Value::Null) && t.as_str() != Some(""))).collect();
    let mut suggestions: Vec<Value> = Vec::new();
    let mut deja: HashSet<String> = HashSet::new();
    let mut groupes: Vec<(String, Vec<&Value>)> = Vec::new();
    for n in &candidats {
        let k = cle_doublon(s(n, "nom"));
        if k.is_empty() {
            continue;
        }
        match groupes.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(n),
            None => groupes.push((k, vec![n])),
        }
    }
    let garde_de = |n: &Value| n.get("garde").is_some_and(|g| g.as_bool().unwrap_or(false));
    for (_, mut groupe) in groupes {
        if groupe.len() < 2 {
            continue;
        }
        groupe.sort_by(|a, b| {
            let ka = (!garde_de(a), -nb.get(s(a, "id")).copied().unwrap_or(0));
            let kb = (!garde_de(b), -nb.get(s(b, "id")).copied().unwrap_or(0));
            ka.cmp(&kb).then(f(a, "cree").partial_cmp(&f(b, "cree")).unwrap_or(std::cmp::Ordering::Equal))
        });
        let garde = groupe[0];
        for n in &groupe[1..] {
            if !garde_de(n) {
                suggestions.push(json!({"id": s(n, "id"), "nom": s(n, "nom"), "raison": format!("doublon de « {} »", s(garde, "nom")), "vers": s(garde, "id")}));
                deja.insert(s(n, "id").to_string());
            }
        }
    }
    for n in &candidats {
        let id = s(n, "id");
        if deja.contains(id) || garde_de(n) {
            continue;
        }
        let nom = s(n, "nom");
        let norm = normaliser(nom);
        let mut raison: Option<&str> = bruit().iter().find(|(_, m)| m.is_match(&norm)).map(|(r, _)| *r);
        let explicite = explicites.contains(id);
        if raison.is_none() && !explicite {
            let utiles: Vec<String> = norm.replace('\'', " ").split_whitespace().filter(|m| !vide(m)).map(String::from).collect();
            let nbl = nb.get(id).copied().unwrap_or(0);
            let vu = n.get("vu").and_then(Value::as_f64).unwrap_or_else(|| n.get("cree").and_then(Value::as_f64).unwrap_or(maintenant));
            let type_ = n.get("type").and_then(Value::as_str).unwrap_or("autre");
            let utilise = n.get("utilise").and_then(Value::as_f64).unwrap_or(0.0) != 0.0;
            if utiles.is_empty() || utiles.concat().chars().count() < 2 {
                raison = Some("trop court");
            } else if nom.chars().count() > 45 || norm.split_whitespace().count() > 7 {
                raison = Some("phrase trop longue");
            } else if nbl == 0 {
                raison = Some("relié à rien");
            } else if !utilise && type_ == "autre" && nbl <= 1 && maintenant - vu > 60.0 * JOUR {
                raison = Some("jamais utilisé depuis 2 mois");
            }
        }
        if let Some(r) = raison {
            suggestions.push(json!({"id": id, "nom": nom, "raison": r}));
        }
    }
    suggestions
}

// ── Coffre Obsidian ────────────────────────────────────────────────────────────
fn dossier_du_type(t: &str) -> &'static str {
    match t {
        "moi" => "",
        "personne" => "Personnes",
        "lieu" => "Lieux",
        "ecole" => "École",
        "projet" => "Projets",
        "preference" => "Goûts",
        "habitude" => "Habitudes",
        "activite" => "Activités",
        "objet" => "Objets",
        "evenement" => "Événements",
        _ => "Autres",
    }
}

fn type_du_dossier(dossier: &str) -> Option<&'static str> {
    let n = normaliser(dossier);
    TYPES.iter().copied().find(|t| *t != "moi" && normaliser(dossier_du_type(t)) == n)
}

pub fn nom_de_fichier(nom: &str) -> String {
    let t = interdits_re().replace_all(nom, " ");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim().trim_matches('.');
    let t = debut(t, 80);
    let t = t.trim().to_string();
    if t.is_empty() { "Sans nom".into() } else { t }
}

fn cle_fichier(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn frontmatter(texte: &str) -> (HashMap<String, String>, String) {
    if !texte.starts_with("---") {
        return (HashMap::new(), texte.to_string());
    }
    let Some(fin) = texte[3..].find("\n---").map(|i| i + 3) else { return (HashMap::new(), texte.to_string()) };
    let mut meta = HashMap::new();
    for ligne in texte[3..fin].lines() {
        if let Some((k, v)) = ligne.split_once(':') {
            meta.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    (meta, texte[fin + 4..].trim_start_matches('\n').to_string())
}

fn rendu(n: &Value, liens: &[&Value], noms: &HashMap<String, (String, String)>) -> String {
    let now = maintenant_s();
    let cree = n.get("cree").and_then(Value::as_f64).filter(|x| *x != 0.0).unwrap_or(now);
    let mut meta = vec![format!("id: {}", s(n, "id")), format!("type: {}", n.get("type").and_then(Value::as_str).unwrap_or("autre")), format!("cree: {}", arrondi(cree))];
    for k in ["vu", "utilise"] {
        if let Some(x) = n.get(k).and_then(Value::as_f64).filter(|x| *x != 0.0) {
            meta.push(format!("{k}: {}", arrondi(x)));
        }
    }
    if n.get("garde").and_then(Value::as_bool).unwrap_or(false) {
        meta.push("garde: true".into());
    }
    let mut lignes: Vec<String> = vec!["---".into()];
    lignes.extend(meta);
    lignes.push("---".into());
    lignes.push(format!("# {}", s(n, "nom")));
    lignes.push(String::new());
    if let Some(t) = n.get("texte").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        lignes.push(t.trim().to_string());
        lignes.push(String::new());
    }
    for l in liens {
        let Some((stem, nom_b)) = noms.get(s(l, "b")) else { continue };
        let lien = if stem == nom_b { format!("[[{stem}]]") } else { format!("[[{stem}|{nom_b}]]") };
        let maj = l.get("maj").and_then(Value::as_f64).filter(|x| *x != 0.0).or_else(|| l.get("cree").and_then(Value::as_f64).filter(|x| *x != 0.0)).unwrap_or(now);
        lignes.push(format!("- {} {} %%{}%%", s(l, "relation"), lien, arrondi(maj)));
    }
    format!("{}\n", lignes.join("\n").trim_end())
}

#[derive(Default)]
struct EtatCoffre {
    donnees: Option<Value>,
    empreinte: Vec<(String, u128, u64)>,
    textes: HashMap<String, String>,
}

/// Le coffre : s'utilise comme `with coffre as d` du Python via [`Coffre::avec`] (donnees `{"noeuds","liens"}`).
pub struct Coffre {
    pub dossier: PathBuf,
    etat: Mutex<EtatCoffre>,
}

impl Coffre {
    pub fn new(dossier: PathBuf) -> Coffre {
        Coffre { dossier, etat: Mutex::new(EtatCoffre::default()) }
    }

    pub fn notes(&self) -> Vec<PathBuf> {
        fn marche(d: &Path, racine: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entrees) = std::fs::read_dir(d) else { return };
            for e in entrees.flatten() {
                let p = e.path();
                if p.strip_prefix(racine).is_ok_and(|r| r.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))) {
                    continue;
                }
                if p.is_dir() {
                    marche(&p, racine, out);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md")) {
                    out.push(p);
                }
            }
        }
        let mut out = Vec::new();
        if self.dossier.exists() {
            marche(&self.dossier, &self.dossier, &mut out);
        }
        out.sort_by_key(|p| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>());
        out
    }

    fn empreinte(notes: &[PathBuf]) -> Vec<(String, u128, u64)> {
        notes
            .iter()
            .filter_map(|p| {
                let m = std::fs::metadata(p).ok()?;
                let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
                Some((cle_fichier(p), t, m.len()))
            })
            .collect()
    }

    fn lire(&self, e: &mut EtatCoffre) {
        let notes = self.notes();
        let emp = Self::empreinte(&notes);
        if e.donnees.is_some() && emp == e.empreinte {
            return;
        }
        let mut noeuds: Vec<Value> = Vec::new();
        let mut par_id: HashMap<String, usize> = HashMap::new();
        let mut par_nom: HashMap<String, String> = HashMap::new();
        let mut bruts: Vec<(String, String, String, Option<String>)> = Vec::new();
        e.textes.clear();
        for p in &notes {
            let Ok(brut) = std::fs::read_to_string(p) else { continue };
            let texte = brut.replace("\r\n", "\n").replace('\r', "\n");
            let quand = std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            e.textes.insert(cle_fichier(p), texte.clone());
            let (meta, corps) = frontmatter(&texte);
            let rel = p.strip_prefix(&self.dossier).unwrap_or(p);
            let parties: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
            let mut type_ = meta.get("type").filter(|t| !t.is_empty()).cloned().or_else(|| if parties.len() > 1 { type_du_dossier(&parties[0]).map(String::from) } else { None });
            let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            let mut titre = stem.clone();
            let mut libre: Vec<String> = Vec::new();
            let mut liens: Vec<(String, String, Option<String>)> = Vec::new();
            for ligne in corps.lines() {
                let m = ligne_lien_re().captures(ligne.trim());
                if ligne.starts_with("# ") && titre == stem && libre.is_empty() && liens.is_empty() {
                    let t = ligne[2..].trim();
                    titre = if t.is_empty() { stem.clone() } else { t.to_string() };
                } else if let Some(m) = m {
                    liens.push((m.name("r").map(|g| g.as_str().trim().to_string()).unwrap_or_default(), m.name("b").map(|g| g.as_str().trim().to_string()).unwrap_or_default(), m.name("t").map(|g| g.as_str().to_string())));
                } else {
                    libre.push(ligne.to_string());
                }
            }
            let id = meta.get("id").filter(|i| !i.is_empty()).cloned().unwrap_or_else(|| if normaliser(&titre) == "moi" { "moi".into() } else { cle(&titre) });
            if id == "moi" {
                type_ = Some("moi".into());
            }
            let idx = match par_id.get(&id) {
                Some(i) => *i,
                None => {
                    let t = type_.clone().filter(|t| TYPES.contains(&t.as_str())).unwrap_or_else(|| "autre".into());
                    let mut n = json!({"id": id, "nom": titre, "type": t});
                    n["cree"] = json!(meta.get("cree").filter(|c| !c.is_empty()).and_then(|c| c.parse::<f64>().ok()).unwrap_or(quand));
                    for k in ["vu", "utilise"] {
                        if let Some(v) = meta.get(k).filter(|v| !v.is_empty()).and_then(|v| v.parse::<f64>().ok()) {
                            n[k] = if k == "vu" { json!(v) } else { json!(v as i64) };
                        }
                    }
                    if ["true", "oui", "1"].contains(&meta.get("garde").map(|g| g.to_lowercase()).unwrap_or_default().as_str()) {
                        n["garde"] = json!(true);
                    }
                    noeuds.push(n);
                    par_id.insert(id.clone(), noeuds.len() - 1);
                    noeuds.len() - 1
                }
            };
            let texte_libre = libre.join("\n").trim().to_string();
            if !texte_libre.is_empty() {
                let ancien = noeuds[idx].get("texte").and_then(Value::as_str).unwrap_or("").to_string();
                noeuds[idx]["texte"] = json!(format!("{ancien}\n\n{texte_libre}").trim().to_string());
            }
            par_nom.entry(normaliser(&stem)).or_insert_with(|| id.clone());
            par_nom.entry(normaliser(&titre)).or_insert_with(|| id.clone());
            for (r, b, t) in liens {
                bruts.push((id.clone(), r, b, t));
            }
        }
        if !par_id.contains_key("moi") {
            noeuds.insert(0, json!({"id": "moi", "nom": "Moi", "type": "moi", "cree": maintenant_s()}));
            for v in par_id.values_mut() {
                *v += 1;
            }
        }
        let mut liens_finaux: Vec<Value> = Vec::new();
        for (a, r, b_nom, t) in bruts {
            let b = match par_nom.get(&normaliser(&b_nom)) {
                Some(b) => b.clone(),
                None => {
                    let b = cle(&b_nom);
                    if !noeuds.iter().any(|n| s(n, "id") == b) {
                        noeuds.push(json!({"id": b, "nom": b_nom, "type": "autre", "cree": maintenant_s()}));
                    }
                    par_nom.insert(normaliser(&b_nom), b.clone());
                    b
                }
            };
            if a != b && !liens_finaux.iter().any(|l| s(l, "a") == a && s(l, "b") == b) {
                let cree = t.and_then(|t| t.parse::<f64>().ok()).unwrap_or_else(maintenant_s);
                liens_finaux.push(json!({"a": a, "b": b, "relation": debut(&r, 40), "cree": cree}));
            }
        }
        e.donnees = Some(json!({"noeuds": noeuds, "liens": liens_finaux}));
        e.empreinte = emp;
    }

    fn ecrire(&self, e: &mut EtatCoffre, d: &Value) {
        let _ = std::fs::create_dir_all(&self.dossier);
        let vide_v: Vec<Value> = Vec::new();
        let noeuds = d["noeuds"].as_array().unwrap_or(&vide_v);
        let liens = d["liens"].as_array().unwrap_or(&vide_v);
        let mut ordre: Vec<&Value> = noeuds.iter().collect();
        ordre.sort_by(|a, b| (s(a, "id") != "moi").cmp(&(s(b, "id") != "moi")).then(f(a, "cree").partial_cmp(&f(b, "cree")).unwrap_or(std::cmp::Ordering::Equal)));
        let mut noms: HashMap<String, (String, String)> = HashMap::new();
        let mut pris: HashSet<String> = HashSet::new();
        for n in ordre {
            let base = if s(n, "id") == "moi" { "Moi".to_string() } else { nom_de_fichier(s(n, "nom")) };
            let (mut stem, mut k) = (base.clone(), 2);
            while pris.contains(&normaliser(&stem)) {
                stem = format!("{base} ({k})");
                k += 1;
            }
            pris.insert(normaliser(&stem));
            let nom = s(n, "nom").trim().to_string();
            noms.insert(s(n, "id").to_string(), (stem.clone(), if nom.is_empty() { stem } else { nom }));
        }
        let mut par_a: HashMap<&str, Vec<&Value>> = HashMap::new();
        for l in liens {
            par_a.entry(s(l, "a")).or_default().push(l);
        }
        let mut voulus: HashMap<String, (PathBuf, String)> = HashMap::new();
        for n in noeuds {
            let sous = dossier_du_type(n.get("type").and_then(Value::as_str).unwrap_or("autre"));
            let base = if sous.is_empty() { self.dossier.clone() } else { self.dossier.join(sous) };
            let chemin = base.join(format!("{}.md", noms[s(n, "id")].0));
            let vides: Vec<&Value> = Vec::new();
            let texte = rendu(n, par_a.get(s(n, "id")).unwrap_or(&vides), &noms);
            voulus.insert(cle_fichier(&chemin), (chemin, texte));
        }
        for (k, (chemin, texte)) in &voulus {
            if e.textes.get(k) == Some(texte) && chemin.exists() {
                continue;
            }
            if let Some(parent) = chemin.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = chemin.with_extension("tmp");
            // comme `write_text` de Python sous Windows : fins de ligne CRLF
            if std::fs::write(&tmp, texte.replace('\n', "\r\n")).is_ok() && std::fs::rename(&tmp, chemin).is_ok() {
                e.textes.insert(k.clone(), texte.clone());
            }
        }
        for p in self.notes() {
            if !voulus.contains_key(&cle_fichier(&p)) && std::fs::remove_file(&p).is_ok() {
                e.textes.remove(&cle_fichier(&p));
            }
        }
        for t in TYPES {
            let sous = dossier_du_type(t);
            if !sous.is_empty() {
                let _ = std::fs::remove_dir(self.dossier.join(sous)); // seulement s'il est vide
            }
        }
        e.empreinte = Self::empreinte(&self.notes());
    }

    /// `with coffre as d:` : relit les notes changees, execute `f`, puis reecrit le coffre.
    pub fn avec<R>(&self, f: impl FnOnce(&mut Value) -> R) -> R {
        let mut e = self.etat.lock().unwrap_or_else(|p| p.into_inner());
        self.lire(&mut e);
        let mut d = e.donnees.take().unwrap();
        match catch_unwind(AssertUnwindSafe(|| f(&mut d))) {
            Ok(r) => {
                self.ecrire(&mut e, &d);
                e.donnees = Some(d);
                r
            }
            Err(p) => {
                e.donnees = None; // relu depuis les fichiers la prochaine fois
                resume_unwind(p)
            }
        }
    }
}

/// `[memoire] coffre` dans config.toml, sinon `Documents\Jarvis\Mémoire` (pendant les tests : a cote des donnees).
pub fn dossier_coffre(ctx: &Ctx) -> PathBuf {
    let choisi = ctx.cfg_txt("memoire", "coffre");
    let choisi = choisi.trim();
    if !choisi.is_empty() {
        return PathBuf::from(developper(choisi));
    }
    let appdata = std::env::var("APPDATA").map(|a| PathBuf::from(a).join("Jarvis")).ok();
    if appdata.as_deref() != Some(ctx.dossier_donnees()) {
        return ctx.dossier_donnees().join("Mémoire");
    }
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Documents").join("Jarvis").join("Mémoire")
}

/// `os.path.expandvars` + `expanduser`
fn developper(chemin: &str) -> String {
    let mut sortie = String::new();
    let mut reste = chemin;
    while let Some(i) = reste.find('%') {
        sortie.push_str(&reste[..i]);
        match reste[i + 1..].find('%') {
            Some(j) => {
                let nom = &reste[i + 1..i + 1 + j];
                match std::env::var(nom) {
                    Ok(v) => sortie.push_str(&v),
                    Err(_) => sortie.push_str(&reste[i..i + j + 2]),
                }
                reste = &reste[i + j + 2..];
            }
            None => {
                sortie.push_str(&reste[i..]);
                reste = "";
            }
        }
    }
    sortie.push_str(reste);
    if let Some(suite) = sortie.strip_prefix('~') {
        if let Ok(h) = std::env::var("USERPROFILE") {
            return format!("{h}{suite}");
        }
    }
    sortie
}

fn consigne() -> String {
    format!(
        "Tu construis la mémoire à long terme de l'assistant d'un collégien. À partir de l'échange ci-dessous, extrais UNIQUEMENT les informations DURABLES sur l'utilisateur : identité, goûts et préférences, personnes de son entourage (amis, famille, profs), école et matières, projets, habitudes, activités, objets à lui, lieux, événements prévus. Ignore les questions ponctuelles (météo, heure, calculs, commandes), les infos venant seulement de l'assistant, les dates ou heures seules, les bouts de phrases, et JAMAIS de mots de passe, codes ou numéros secrets. Dans le doute, n'ajoute rien. Trois faits au plus, chacun compréhensible seul. N'invente rien.\nRéponds en JSON : {{\"faits\": [{{\"sujet\": \"Moi\", \"relation\": \"aime\", \"objet\": \"la musique électro\", \"type_objet\": \"preference\"}}]}}. sujet = « Moi » pour l'utilisateur. type_objet parmi : {}. Phrases courtes. {{\"faits\": []}} s'il n'y a rien à retenir.",
        TYPES[1..].join(", ")
    )
}

fn consigne_ranger() -> String {
    format!(
        "Tu ranges la mémoire de l'assistant d'un collégien. Voici ses souvenirs, un par ligne : « id | nom | type | ce qui y est relié ». Réponds en JSON : {{\"types\": {{\"id\": \"type\"}}, \"fusions\": [[\"id_en_double\", \"id_a_garder\"]], \"oublier\": [\"id\"], \"renommer\": {{\"id\": \"nom court\"}}}}. types possibles : {}. Donne à chaque souvenir le type qui lui va vraiment. Fusionne deux souvenirs qui parlent de la même chose. Oublie seulement ce qui ne sert à rien (bouts de phrases, commandes ponctuelles, infos qui ne disent rien de durable sur lui). Renomme seulement un nom mal écrit ou trop long (5 mots au plus). Ne touche jamais à « moi ». Dans le doute, ne change rien.",
        TYPES[1..].join(", ")
    )
}

struct Mem {
    ctx: Ctx,
    base: Coffre,
    ajouts: Mutex<i64>,
}

fn noeuds_mut(d: &mut Value) -> &mut Vec<Value> {
    d["noeuds"].as_array_mut().expect("noeuds")
}
fn liens_mut(d: &mut Value) -> &mut Vec<Value> {
    d["liens"].as_array_mut().expect("liens")
}
fn noeuds_de(d: &Value) -> &[Value] {
    d["noeuds"].as_array().map(|v| v.as_slice()).unwrap_or(&[])
}
fn liens_de(d: &Value) -> &[Value] {
    d["liens"].as_array().map(|v| v.as_slice()).unwrap_or(&[])
}
fn noms_de(d: &Value) -> HashMap<String, String> {
    noeuds_de(d).iter().map(|n| (s(n, "id").to_string(), s(n, "nom").to_string())).collect()
}
fn nom_ou<'a>(noms: &'a HashMap<String, String>, id: &'a str) -> &'a str {
    noms.get(id).map(String::as_str).unwrap_or(id)
}
fn phrase(noms: &HashMap<String, String>, l: &Value) -> String {
    let t = format!("{} {} {}", nom_ou(noms, s(l, "a")), s(l, "relation"), nom_ou(noms, s(l, "b")));
    t.replacen("Moi ", "tu ", 1)
}
fn pluriel(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
}

impl Mem {
    fn chemin_sauvegarde(&self) -> PathBuf {
        self.ctx.dossier_donnees().join("donnees").join("memoire.sauvegarde.json")
    }

    fn lire_sauvegarde(&self) -> Option<Value> {
        std::fs::read_to_string(self.chemin_sauvegarde()).ok().and_then(|t| serde_json::from_str(&t).ok())
    }

    fn ecrire_sauvegarde(&self, v: &Value) -> bool {
        let chemin = self.chemin_sauvegarde();
        let _ = std::fs::create_dir_all(chemin.parent().unwrap());
        std::fs::write(chemin, v.to_string()).is_ok()
    }

    /// Photo complete de la memoire avant un grand rangement : « annule le rangement » la remet telle quelle.
    fn sauvegarder_tout(&self, d: &Value) {
        if !self.ecrire_sauvegarde(&json!({"date": maintenant_s(), "complet": true, "noeuds": d["noeuds"], "liens": d["liens"]})) {
            self.ctx.avert("mémoire : sauvegarde avant rangement impossible");
        }
    }

    /// Supprime des souvenirs (et fusionne les doublons de `fusions`), apres sauvegarde. Jamais « Moi ». -> (oublies, fusionnes)
    fn effacer(&self, d: &mut Value, ids: &[String], fusions: &HashMap<String, String>, sauvegarde: bool) -> (usize, usize) {
        let mut vus = HashSet::new();
        let ids: Vec<String> = ids.iter().filter(|i| i.as_str() != "moi" && noeuds_de(d).iter().any(|n| s(n, "id") == i.as_str()) && vus.insert((*i).clone())).cloned().collect();
        if ids.is_empty() {
            return (0, 0);
        }
        let idset: HashSet<&String> = ids.iter().collect();
        let mut avant = json!({"date": maintenant_s(), "noeuds": d["noeuds"].clone(), "liens": d["liens"].clone(), "ajoutes": []});
        let mut fusionnes = 0;
        for i in &ids {
            let Some(vers) = fusions.get(i) else { continue };
            if idset.contains(vers) || !noeuds_de(d).iter().any(|n| s(n, "id") == vers.as_str()) {
                continue;
            }
            fusionnes += 1;
            let touches: Vec<Value> = liens_de(d).iter().filter(|l| s(l, "a") == i || s(l, "b") == i).cloned().collect();
            for l in touches {
                let a = if s(&l, "a") == i { vers.clone() } else { s(&l, "a").to_string() };
                let b = if s(&l, "b") == i { vers.clone() } else { s(&l, "b").to_string() };
                if a == b || liens_de(d).iter().any(|x| s(x, "a") == a && s(x, "b") == b) {
                    continue;
                }
                liens_mut(d).push(json!({"a": a, "b": b, "relation": l["relation"], "cree": maintenant_s()}));
                avant["ajoutes"].as_array_mut().unwrap().push(json!({"a": a, "b": b, "relation": l["relation"]}));
            }
        }
        noeuds_mut(d).retain(|n| !idset.contains(&s(n, "id").to_string()));
        liens_mut(d).retain(|l| !idset.contains(&s(l, "a").to_string()) && !idset.contains(&s(l, "b").to_string()));
        if sauvegarde && !self.ecrire_sauvegarde(&avant) {
            self.ctx.avert("mémoire : sauvegarde avant nettoyage impossible");
        }
        (ids.len() - fusionnes, fusionnes)
    }

    fn notes_masquees(&self) -> bool {
        self.ctx.barre().get("/etat").is_some_and(|e| matches!(&e["pronote"]["notes_masquees"], Value::Bool(true)) || e["pronote"]["notes_masquees"].as_i64().unwrap_or(0) != 0)
    }

    fn suggestions_de(&self, d: &Value) -> Vec<Value> {
        let masque = self.notes_masquees();
        analyser(noeuds_de(d), liens_de(d), maintenant_s()).into_iter().filter(|x| !(masque && notes_re().is_match(&s(x, "nom").to_lowercase()))).collect()
    }

    fn nettoyer(&self, ids: Option<Vec<String>>) -> Value {
        let (oublies, fusionnes, ignores) = self.base.avec(|d| {
            let sugg = self.suggestions_de(d);
            let fusions: HashMap<String, String> = sugg.iter().filter(|x| x.get("vers").is_some()).map(|x| (s(x, "id").to_string(), s(x, "vers").to_string())).collect();
            let gardes: HashSet<String> = noeuds_de(d).iter().filter(|n| n.get("garde").and_then(Value::as_bool).unwrap_or(false)).map(|n| s(n, "id").to_string()).collect();
            let cibles: Vec<String> = match ids {
                None => sugg.iter().map(|x| s(x, "id").to_string()).collect(),
                Some(v) => v,
            };
            let ignores = cibles.iter().filter(|i| gardes.contains(*i)).count();
            let a_effacer: Vec<String> = cibles.into_iter().filter(|i| !gardes.contains(i)).collect();
            let (o, fu) = self.effacer(d, &a_effacer, &fusions, true);
            (o, fu, ignores)
        });
        if oublies == 0 && fusionnes == 0 {
            let msg = format!("Rien à supprimer.{}", if ignores > 0 { " Les souvenirs gardés (épinglés) ne sont jamais supprimés." } else { "" });
            return json!({"ok": true, "message": msg, "oublies": 0, "fusionnes": 0});
        }
        let mut morceaux = Vec::new();
        if oublies > 0 {
            morceaux.push(format!("{oublies} souvenir{} oublié{}", pluriel(oublies), pluriel(oublies)));
        }
        if fusionnes > 0 {
            morceaux.push(format!("{fusionnes} doublon{} fusionné{}", pluriel(fusionnes), pluriel(fusionnes)));
        }
        let mut msg = format!("Mémoire rangée : {}. Tu peux annuler le nettoyage.", morceaux.join(" et "));
        if ignores > 0 {
            msg.push_str(&format!(" ({ignores} gardé{} laissé{} de côté.)", pluriel(ignores), pluriel(ignores)));
        }
        json!({"ok": true, "message": msg, "oublies": oublies, "fusionnes": fusionnes})
    }

    fn annuler_nettoyage(&self) -> Value {
        let Some(sauv) = self.lire_sauvegarde() else { return json!({"ok": false, "erreur": "Il n'y a pas de nettoyage à annuler."}) };
        if sauv.get("complet").and_then(Value::as_bool).unwrap_or(false) {
            self.base.avec(|d| {
                let n = sauv.get("noeuds").and_then(Value::as_array).filter(|a| !a.is_empty()).cloned();
                if let Some(n) = n {
                    d["noeuds"] = Value::Array(n);
                }
                d["liens"] = sauv.get("liens").cloned().filter(|l| l.as_array().is_some_and(|a| !a.is_empty())).unwrap_or(json!([]));
            });
            let _ = std::fs::remove_file(self.chemin_sauvegarde());
            return json!({"ok": true, "message": "Rangement annulé : ta mémoire est revenue comme avant."});
        }
        let remis = self.base.avec(|d| {
            for a in sauv.get("ajoutes").and_then(Value::as_array).unwrap_or(&vec![]) {
                liens_mut(d).retain(|l| !(s(l, "a") == s(a, "a") && s(l, "b") == s(a, "b") && s(l, "relation") == s(a, "relation")));
            }
            let mut ids: HashSet<String> = noeuds_de(d).iter().map(|n| s(n, "id").to_string()).collect();
            let mut remis = 0usize;
            for n in sauv.get("noeuds").and_then(Value::as_array).unwrap_or(&vec![]) {
                let id = s(n, "id");
                if !id.is_empty() && !ids.contains(id) {
                    noeuds_mut(d).push(n.clone());
                    ids.insert(id.to_string());
                    remis += 1;
                }
            }
            for l in sauv.get("liens").and_then(Value::as_array).unwrap_or(&vec![]) {
                if ids.contains(s(l, "a")) && ids.contains(s(l, "b")) && !liens_de(d).iter().any(|x| s(x, "a") == s(l, "a") && s(x, "b") == s(l, "b")) {
                    liens_mut(d).push(l.clone());
                }
            }
            remis
        });
        let _ = std::fs::remove_file(self.chemin_sauvegarde());
        json!({"ok": true, "message": format!("Nettoyage annulé : {remis} souvenir{} remis.", pluriel(remis))})
    }

    fn modifier(&self, p: &Value) -> Value {
        let ids: Vec<String> = match p.get("ids").filter(|v| v.as_array().is_some_and(|a| !a.is_empty())) {
            Some(Value::Array(a)) => a.iter().map(crate::commun::py_str).collect(),
            _ => match p.get("id").filter(|v| !matches!(v, Value::Null | Value::Bool(false)) && v.as_str() != Some("")) {
                Some(i) => vec![crate::commun::py_str(i)],
                None => vec![],
            },
        };
        if ids.is_empty() {
            return json!({"ok": false, "erreur": "Choisis d'abord un souvenir."});
        }
        if p.get("nom").is_some() {
            let nom = param(p, "nom").trim().to_string();
            if ids.len() != 1 || ids[0] == "moi" {
                return json!({"ok": false, "erreur": "On ne peut renommer qu'un souvenir à la fois (et pas « Moi »)."});
            }
            if nom.is_empty() || nom.chars().count() > 60 {
                return json!({"ok": false, "erreur": "Un souvenir doit contenir entre 1 et 60 caractères."});
            }
            if contient_secret(&[&nom]) {
                return json!({"ok": false, "erreur": "Les mots de passe, codes et clés secrètes ne sont pas mémorisés."});
            }
            let (ancien, nouveau) = (ids[0].clone(), cle(&nom));
            return self.base.avec(|d| {
                let Some(pos) = noeuds_de(d).iter().position(|n| s(n, "id") == ancien) else { return json!({"ok": false, "erreur": "Ce souvenir n'existe plus."}) };
                if nouveau != ancien && noeuds_de(d).iter().any(|x| s(x, "id") == nouveau) {
                    let fusions = HashMap::from([(ancien.clone(), nouveau.clone())]);
                    self.effacer(d, std::slice::from_ref(&ancien), &fusions, true);
                    return json!({"ok": true, "message": format!("Fusionné avec « {nom} ».")});
                }
                noeuds_mut(d)[pos]["nom"] = json!(nom);
                if nouveau != ancien && nouveau != "moi" {
                    noeuds_mut(d)[pos]["id"] = json!(nouveau);
                    for l in liens_mut(d) {
                        if s(l, "a") == ancien {
                            l["a"] = json!(nouveau);
                        }
                        if s(l, "b") == ancien {
                            l["b"] = json!(nouveau);
                        }
                    }
                }
                json!({"ok": true})
            });
        }
        self.base.avec(|d| {
            for n in noeuds_mut(d) {
                if !ids.iter().any(|i| i == s(n, "id")) {
                    continue;
                }
                if p.get("type").is_some() && s(n, "id") != "moi" {
                    let t = param(p, "type");
                    n["type"] = json!(if TYPES[1..].contains(&t.as_str()) { t } else { "autre".into() });
                }
                if let Some(g) = p.get("garde") {
                    n["garde"] = json!(match g {
                        Value::Bool(b) => *b,
                        Value::Null => false,
                        Value::Number(x) => x.as_f64().unwrap_or(0.0) != 0.0,
                        Value::String(t) => !t.is_empty(),
                        Value::Array(a) => !a.is_empty(),
                        Value::Object(o) => !o.is_empty(),
                    });
                }
            }
        });
        json!({"ok": true})
    }

    fn etat_memoire(&self) -> Value {
        let (noeuds, liens, sugg) = self.base.avec(|d| {
            let mut noeuds: Vec<Value> = noeuds_de(d).to_vec();
            let mut liens: Vec<Value> = liens_de(d).to_vec();
            if self.notes_masquees() {
                let caches: HashSet<String> = noeuds.iter().filter(|n| s(n, "id") != "moi" && notes_re().is_match(&s(n, "nom").to_lowercase())).map(|n| s(n, "id").to_string()).collect();
                noeuds.retain(|n| !caches.contains(s(n, "id")));
                liens.retain(|l| !caches.contains(s(l, "a")) && !caches.contains(s(l, "b")));
            }
            let mut nb: HashMap<String, i64> = HashMap::new();
            for l in &liens {
                for k in ["a", "b"] {
                    *nb.entry(s(l, k).to_string()).or_default() += 1;
                }
            }
            let noeuds: Vec<Value> = noeuds
                .into_iter()
                .map(|mut n| {
                    let c = nb.get(s(&n, "id")).copied().unwrap_or(0);
                    n["nb_liens"] = json!(c);
                    n
                })
                .collect();
            let sugg = self.suggestions_de(d);
            (noeuds, liens, sugg)
        });
        let sauv = self.lire_sauvegarde();
        let quand = sauv.as_ref().and_then(|v| v.get("date")).and_then(Value::as_f64).map(jour_heure_local);
        json!({"ok": true, "noeuds": noeuds, "liens": liens, "suggestions": sugg, "sauvegarde": quand})
    }

    fn noeud(&self, d: &mut Value, nom: &str, type_: &str, longueur: usize, fusionner: bool) -> String {
        if ["moi", "je", "l'utilisateur", "utilisateur"].contains(&normaliser(nom).as_str()) {
            let pos = noeuds_de(d).iter().position(|n| s(n, "id") == "moi");
            let pos = pos.unwrap_or_else(|| {
                noeuds_mut(d).insert(0, json!({"id": "moi", "nom": "Moi", "type": "moi", "cree": maintenant_s()}));
                0
            });
            noeuds_mut(d)[pos]["vu"] = json!(maintenant_s());
            return "moi".into();
        }
        let id = cle(nom);
        let mut pos = noeuds_de(d).iter().position(|n| s(n, "id") == id);
        if pos.is_none() && fusionner {
            let k = cle_doublon(nom);
            pos = noeuds_de(d).iter().position(|x| !k.is_empty() && s(x, "id") != "moi" && cle_doublon(s(x, "nom")) == k);
        }
        let pos = pos.unwrap_or_else(|| {
            let t = if TYPES.contains(&type_) { type_ } else { "autre" };
            noeuds_mut(d).push(json!({"id": id, "nom": debut(nom.trim(), longueur), "type": t, "cree": maintenant_s()}));
            noeuds_de(d).len() - 1
        });
        noeuds_mut(d)[pos]["vu"] = json!(maintenant_s());
        s(&noeuds_de(d)[pos], "id").to_string()
    }

    /// `trier` : souvenirs devines par l'IA apres un echange (sans le bruit, rattaches aux souvenirs existants).
    fn ajouter_faits(&self, faits: &[Value], max_objet: usize, trier: bool) -> usize {
        let mut ajoutes = 0;
        self.base.avec(|d| {
            for fait in faits {
                let (sj, r, o) = (param(fait, "sujet").trim().to_string(), param(fait, "relation").trim().to_string(), param(fait, "objet").trim().to_string());
                if sj.is_empty() || r.is_empty() || o.is_empty() || o.chars().count() > max_objet || contient_secret(&[&sj, &r, &o]) {
                    continue;
                }
                if trier && (bruit().iter().any(|(_, m)| m.is_match(&normaliser(&o))) || racines(&o).is_empty() || scolaire_re().is_match(&normaliser(&format!("{r} {o}")))) {
                    continue;
                }
                let a = self.noeud(d, &sj, "personne", 60, trier);
                let ty = fait.get("type_objet").map(crate::commun::py_str).unwrap_or_else(|| "autre".into());
                let b = self.noeud(d, &o, &ty, max_objet.max(60), trier);
                if a == b {
                    continue;
                }
                match liens_mut(d).iter_mut().find(|l| s(l, "a") == a && s(l, "b") == b) {
                    Some(lien) => {
                        lien["relation"] = json!(debut(&r, 40));
                        lien["maj"] = json!(maintenant_s());
                    }
                    None => {
                        liens_mut(d).push(json!({"a": a, "b": b, "relation": debut(&r, 40), "cree": maintenant_s()}));
                        ajoutes += 1;
                    }
                }
            }
        });
        ajoutes
    }

    fn extraire(&self, texte: &str) -> Vec<Value> {
        let rep = ia::discuter(&self.ctx, &[json!({"role": "system", "content": consigne()}), json!({"role": "user", "content": texte})], 0.0, 400, true);
        match serde_json::from_str::<Value>(&rep.unwrap_or_else(|| "{}".into())) {
            Ok(v) => v.get("faits").and_then(Value::as_array).map(|a| a.iter().filter(|f| f.is_object()).cloned().collect()).unwrap_or_default(),
            Err(_) => vec![],
        }
    }

    fn apres_echange(&self, question: &str, reponse: &str) {
        if question.chars().count() < 12 || Regex::new(r"^\(?simul").unwrap().is_match(reponse) {
            return;
        }
        let faits = self.extraire(&format!("L'utilisateur : {question}\nL'assistant : {reponse}"));
        let n = self.ajouter_faits(&faits[..faits.len().min(3)], 80, true);
        if n > 0 {
            self.ctx.info(&format!("mémoire : {n} nouveau(x) lien(s)"));
            let declencher = {
                let mut a = self.ajouts.lock().unwrap();
                *a += n as i64;
                if *a >= 10 {
                    *a = 0;
                    true
                } else {
                    false
                }
            };
            if declencher {
                self.ranger_auto();
            }
        }
    }

    /// Rangement tout seul : doublons et bruit sur (dates, heures, commandes, bouts de phrases).
    fn ranger_auto(&self) -> usize {
        let (o, fu) = self.base.avec(|d| {
            let sugg: Vec<Value> = self.suggestions_de(d).into_iter().filter(|x| x.get("vers").is_some() || RAISONS_SURES.contains(&s(x, "raison"))).collect();
            if sugg.is_empty() {
                return (0, 0);
            }
            let ids: Vec<String> = sugg.iter().map(|x| s(x, "id").to_string()).collect();
            let fusions: HashMap<String, String> = sugg.iter().filter(|x| x.get("vers").is_some()).map(|x| (s(x, "id").to_string(), s(x, "vers").to_string())).collect();
            self.effacer(d, &ids, &fusions, true)
        });
        if o > 0 || fu > 0 {
            self.ctx.info(&format!("mémoire rangée toute seule : {o} oubliés, {fu} fusionnés"));
        }
        o + fu
    }

    fn contexte(&self, question: &str) -> String {
        let mots: HashSet<String> = normaliser(question).split_whitespace().filter(|m| m.chars().count() > 2 && !vide(m)).map(String::from).collect();
        let (noms, touches, mut liens) = self.base.avec(|d| {
            let noms = noms_de(d);
            let touches: HashSet<String> = noeuds_de(d).iter().filter(|n| normaliser(s(n, "nom")).split_whitespace().any(|w| mots.contains(w))).map(|n| s(n, "id").to_string()).collect();
            for n in noeuds_mut(d) {
                if touches.contains(s(n, "id")) {
                    let u = n.get("utilise").and_then(Value::as_i64).unwrap_or(0);
                    n["utilise"] = json!(u + 1);
                }
            }
            let liens: Vec<Value> = liens_de(d).iter().filter(|l| s(l, "a") == "moi" || touches.contains(s(l, "a")) || touches.contains(s(l, "b"))).cloned().collect();
            (noms, touches, liens)
        });
        if liens.is_empty() {
            return String::new();
        }
        let cle_tri = |l: &Value| (touches.contains(s(l, "a")) || touches.contains(s(l, "b")), l.get("maj").and_then(Value::as_f64).unwrap_or_else(|| f(l, "cree")));
        liens.sort_by(|a, b| {
            let (ka, kb) = (cle_tri(a), cle_tri(b));
            kb.0.cmp(&ka.0).then(kb.1.partial_cmp(&ka.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        let mut lignes: Vec<String> =
            liens.iter().map(|l| format!("{} {} {}", nom_ou(&noms, s(l, "a")), s(l, "relation"), nom_ou(&noms, s(l, "b")))).filter(|x| !scolaire_re().is_match(&normaliser(x))).take(14).collect();
        if self.notes_masquees() {
            lignes.retain(|x| !notes_re().is_match(&x.to_lowercase()));
        }
        if lignes.is_empty() {
            return String::new();
        }
        format!("CE QUE TU SAIS SUR L'UTILISATEUR (ta mémoire, « Moi » = lui) : {}.", lignes.join(" ; "))
    }

    fn adresse_onglet(&self) -> String {
        if !self.ctx.pont().connecte() {
            return String::new();
        }
        let r = self.ctx.extension(json!({"commande": "onglet_texte"}), std::time::Duration::from_secs(3));
        let url = s(&r, "url");
        if url.starts_with("http") { url.to_string() } else { String::new() }
    }

    fn retenir(&self, fait: &str) -> Resultat {
        let mut fait = fait.trim().to_string();
        if contient_secret(&[&fait]) {
            return Resultat::echec("Je ne conserve pas les mots de passe, codes ou clés secrètes.");
        }
        if page_re().is_match(&normaliser(&fait)) && !adresse_re().is_match(&fait) {
            let url = self.adresse_onglet();
            if !url.is_empty() {
                fait = format!("{fait} (adresse : {url})");
            }
        }
        let mut faits = self.extraire(&format!("L'utilisateur : Souviens-toi de ça : {fait}"));
        let entier = adresse_re().is_match(&fait);
        if entier {
            self.ajouter_faits(&[json!({"sujet": "Moi", "relation": "a retenu", "objet": debut(&fait, 200), "type_objet": "autre"})], 200, false);
        }
        if faits.is_empty() && !entier {
            faits = vec![json!({"sujet": "Moi", "relation": "a dit", "objet": debut(&fait, 80), "type_objet": "autre"})];
        }
        self.ajouter_faits(&faits, 80, false);
        Resultat::dire("C'est noté, je m'en souviendrai.")
    }

    fn ce_que_tu_sais(&self, sujet: &str) -> Resultat {
        let (noms, liens) = self.base.avec(|d| {
            let noms = noms_de(d);
            let cible = if !sujet.is_empty() && !["moi", "toi"].contains(&normaliser(sujet).as_str()) { cle(sujet) } else { "moi".to_string() };
            let liens: Vec<Value> = liens_de(d).iter().filter(|l| s(l, "a") == cible || s(l, "b") == cible).cloned().collect();
            (noms, liens)
        });
        if liens.is_empty() {
            return Resultat::dire(if sujet.is_empty() { "Je ne sais encore presque rien sur toi." } else { "Je ne sais encore rien là-dessus." });
        }
        let mut phrases: Vec<String> = liens.iter().map(|l| format!("{} {} {}", noms.get(s(l, "a")).map(String::as_str).unwrap_or("?"), s(l, "relation"), noms.get(s(l, "b")).map(String::as_str).unwrap_or("?")).replacen("Moi ", "tu ", 1)).collect();
        if self.notes_masquees() {
            phrases.retain(|p| !notes_re().is_match(&p.to_lowercase()));
        }
        if phrases.is_empty() {
            return Resultat::dire("Je ne sais encore presque rien sur toi.");
        }
        let fin = &phrases[phrases.len().saturating_sub(8)..];
        Resultat::dire(format!("Je sais que {}.", fin.join(", ")))
    }

    /// Souvenirs (noeuds) et faits (liens) dont parle « sujet » : nom exact, sinon tous les mots (approches),
    /// sinon les meilleurs a moitie. Jamais « Moi » lui-meme.
    fn trouver(&self, d: &Value, sujet: &str) -> (Vec<Value>, Vec<Value>) {
        let noms = noms_de(d);
        let c = cle(sujet);
        let exact: Vec<Value> = noeuds_de(d).iter().filter(|n| s(n, "id") == c && s(n, "id") != "moi").cloned().collect();
        if !exact.is_empty() {
            return (exact, vec![]);
        }
        let mots: Vec<String> = racines(sujet).into_iter().filter(|m| !["moi", "tu", "souvenir", "memoire", "oublie", "info"].contains(&m.as_str())).collect();
        if mots.is_empty() {
            return (vec![], vec![]);
        }
        let note = |texte: &str| {
            let ici = racines(texte);
            mots.iter().filter(|m| correspond(m, &ici)).count() as f64 / mots.len() as f64
        };
        let n_notes: Vec<(f64, &Value)> = noeuds_de(d).iter().filter(|n| s(n, "id") != "moi").map(|n| (note(s(n, "nom")), n)).collect();
        let l_notes: Vec<(f64, &Value)> = liens_de(d).iter().map(|l| (note(&phrase(&noms, l)), l)).collect();
        let meilleur = n_notes.iter().map(|x| x.0).chain(l_notes.iter().map(|x| x.0)).fold(0.0, f64::max);
        let seuil = if meilleur >= 1.0 { 1.0 } else { meilleur };
        if seuil < 0.5 {
            return (vec![], vec![]);
        }
        let noeuds: Vec<Value> = n_notes.iter().filter(|(x, _)| *x >= seuil).map(|(_, n)| (*n).clone()).collect();
        let ids: HashSet<String> = noeuds.iter().map(|n| s(n, "id").to_string()).collect();
        let liens: Vec<Value> = l_notes.iter().filter(|(x, l)| *x >= seuil && !ids.contains(s(l, "a")) && !ids.contains(s(l, "b"))).map(|(_, l)| (*l).clone()).collect();
        (noeuds, liens)
    }

    fn trouver_par_ia(&self, d: &Value, sujet: &str) -> (Vec<Value>, Vec<Value>) {
        let noms = noms_de(d);
        let tous = liens_de(d);
        let liens = &tous[tous.len().saturating_sub(150)..];
        if liens.is_empty() {
            return (vec![], vec![]);
        }
        let lignes: Vec<String> = liens.iter().enumerate().map(|(i, l)| format!("{i} | {}", phrase(&noms, l))).collect();
        let r = ia::discuter(
            &self.ctx,
            &[
                json!({"role": "system", "content": "Voici la mémoire d'un assistant, un souvenir par ligne « numéro | souvenir ». L'utilisateur veut en oublier. Réponds en JSON : {\"numeros\": [..]} avec les numéros des souvenirs qui correspondent EXACTEMENT à ce qu'il veut oublier, ou {\"numeros\": []} si aucun."}),
                json!({"role": "user", "content": format!("{}\n\nÀ oublier : {sujet}", lignes.join("\n"))}),
            ],
            0.0,
            80,
            true,
        );
        let Ok(v) = serde_json::from_str::<Value>(&r.unwrap_or_else(|| "{}".into())) else { return (vec![], vec![]) };
        let Some(nums) = v.get("numeros").and_then(Value::as_array) else { return (vec![], vec![]) };
        let mut sortie = Vec::new();
        for x in nums {
            let Some(i) = x.as_i64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok())) else { return (vec![], vec![]) };
            if i >= 0 && (i as usize) < liens.len() {
                sortie.push(liens[i as usize].clone());
            }
        }
        sortie.truncate(6);
        (vec![], sortie)
    }

    fn oublier_souvenir(self: &Arc<Self>, sujet: &str) -> Resultat {
        let sujet = Regex::new(r"(?i)\s*(?:de|dans) (?:ta|la|ma) m[ée]moire\s*$").unwrap().replace(sujet, "").trim().to_string();
        let sujet = Regex::new(r"(?i)^(?:que |qu'|le fait que |l'info sur |tout ce que tu sais sur |tout sur )").unwrap().replace(&sujet, "").trim().to_string();
        let me = self.clone();
        let (noeuds, liens, noms, relies) = self.base.avec(|d| {
            let (mut n, mut l) = me.trouver(d, &sujet);
            if n.is_empty() && l.is_empty() && !me.ctx.simulation() {
                (n, l) = me.trouver_par_ia(d, &sujet);
            }
            let relies: HashSet<String> = liens_de(d).iter().flat_map(|l| [s(l, "a").to_string(), s(l, "b").to_string()]).collect();
            (n, l, noms_de(d), relies)
        });
        if noeuds.is_empty() && liens.is_empty() {
            return Resultat::dire(format!("Je n'avais rien sur « {sujet} »."));
        }
        if noeuds.len() + liens.len() > 8 {
            return Resultat::dire(format!("Il y a {} souvenirs qui parlent de « {sujet} ». Sois plus précis, ou trie-les dans la section Mémoire de la grande île.", noeuds.len() + liens.len()));
        }
        let ids: Vec<String> = noeuds.iter().map(|n| s(n, "id").to_string()).collect();
        let paires: Vec<(String, String)> = liens.iter().map(|l| (s(l, "a").to_string(), s(l, "b").to_string())).collect();
        let mut textes: Vec<String> = noeuds.iter().map(|n| if relies.contains(s(n, "id")) { format!("« {} » (et ce qui y est relié)", s(n, "nom")) } else { format!("« {} »", s(n, "nom")) }).collect();
        textes.extend(liens.iter().map(|l| format!("« {} »", phrase(&noms, l))));
        let me = self.clone();
        let oui = move || {
            let (avant, apres) = me.base.avec(|d| {
                let avant = noeuds_de(d).len() + liens_de(d).len();
                me.sauvegarder_tout(d);
                liens_mut(d).retain(|l| !paires.iter().any(|(a, b)| a == s(l, "a") && b == s(l, "b")));
                let encore: HashSet<String> = liens_de(d).iter().flat_map(|l| [s(l, "a").to_string(), s(l, "b").to_string()]).collect();
                let orphelins: Vec<String> = paires
                    .iter()
                    .flat_map(|(a, b)| [a.clone(), b.clone()])
                    .filter(|k| !encore.contains(k) && k != "moi" && !noeuds_de(d).iter().any(|n| s(n, "id") == k && (n.get("garde").and_then(Value::as_bool).unwrap_or(false) || n.get("texte").is_some_and(|t| t.as_str().is_some_and(|x| !x.is_empty())))))
                    .collect();
                let mut tous = ids.clone();
                tous.extend(orphelins);
                me.effacer(d, &tous, &HashMap::new(), false);
                (avant, noeuds_de(d).len() + liens_de(d).len())
            });
            if apres == avant { Resultat::dire("C'était déjà oublié.") } else { Resultat::dire("C'est oublié. Si tu changes d'avis, dis « annule le nettoyage ».") }
        };
        let question = if textes.len() == 1 { format!("Tu veux que j'oublie {} ?", textes[0]) } else { format!("J'ai trouvé {} souvenirs : {}. Je les oublie tous ?", textes.len(), textes.join(", ")) };
        Resultat::question(question, "D'accord, je garde tout.", oui)
    }

    /// L'IA lit les souvenirs (par paquets de 100) et dit comment les classer, fusionner, renommer, oublier.
    fn plan_de_l_ia(&self, d: &Value) -> Value {
        let mut plan = json!({"types": {}, "fusions": [], "oublier": [], "renommer": {}});
        if self.ctx.simulation() {
            return plan;
        }
        let noms = noms_de(d);
        let mut voisins: HashMap<String, Vec<String>> = HashMap::new();
        for l in liens_de(d) {
            voisins.entry(s(l, "b").to_string()).or_default().push(format!("{} {}", nom_ou(&noms, s(l, "a")), s(l, "relation")));
            voisins.entry(s(l, "a").to_string()).or_default().push(format!("{} {}", s(l, "relation"), nom_ou(&noms, s(l, "b"))));
        }
        let noeuds: Vec<&Value> = noeuds_de(d).iter().filter(|n| s(n, "id") != "moi" && !n.get("garde").and_then(Value::as_bool).unwrap_or(false)).collect();
        for paquet in noeuds.chunks(100) {
            let lignes: Vec<String> = paquet
                .iter()
                .map(|n| {
                    let v = voisins.get(s(n, "id")).map(|v| v.iter().take(3).cloned().collect::<Vec<_>>().join("; ")).unwrap_or_default();
                    format!("{} | {} | {} | {}", s(n, "id"), s(n, "nom"), n.get("type").and_then(Value::as_str).unwrap_or("autre"), v)
                })
                .collect();
            let r = ia::discuter(&self.ctx, &[json!({"role": "system", "content": consigne_ranger()}), json!({"role": "user", "content": lignes.join("\n")})], 0.0, 900, true);
            let Ok(p) = serde_json::from_str::<Value>(&r.unwrap_or_else(|| "{}".into())) else { continue };
            if !p.is_object() {
                continue;
            }
            for k in ["types", "renommer"] {
                if let Some(o) = p.get(k).and_then(Value::as_object) {
                    for (a, b) in o {
                        plan[k][a] = json!(crate::commun::py_str(b));
                    }
                }
            }
            for k in ["fusions", "oublier"] {
                if let Some(a) = p.get(k).and_then(Value::as_array) {
                    plan[k].as_array_mut().unwrap().extend(a.iter().cloned());
                }
            }
        }
        plan
    }

    fn appliquer_plan(&self, d: &mut Value, plan: &Value) -> (usize, usize, usize, usize) {
        let ids: HashSet<String> = noeuds_de(d).iter().map(|n| s(n, "id").to_string()).collect();
        let gardes: HashSet<String> = noeuds_de(d).iter().filter(|n| n.get("garde").and_then(Value::as_bool).unwrap_or(false) || n.get("texte").is_some_and(|t| t.as_str().is_some_and(|x| !x.is_empty()))).map(|n| s(n, "id").to_string()).collect();
        let (mut classes, mut renommes) = (0, 0);
        for n in noeuds_mut(d) {
            let id = s(n, "id").to_string();
            if id == "moi" {
                continue;
            }
            if let Some(t) = plan["types"].get(&id).and_then(Value::as_str) {
                if TYPES[1..].contains(&t) && Some(t) != n.get("type").and_then(Value::as_str) {
                    n["type"] = json!(t);
                    classes += 1;
                }
            }
            let nom = plan["renommer"].get(&id).map(crate::commun::py_str).unwrap_or_default().trim().to_string();
            if !nom.is_empty() && nom != s(n, "nom") && nom.chars().count() <= 60 && !contient_secret(&[&nom]) && !gardes.contains(&id) {
                n["nom"] = json!(nom);
                renommes += 1;
            }
        }
        let mut fusions: HashMap<String, String> = HashMap::new();
        let mut ordre: Vec<String> = Vec::new();
        for fu in plan["fusions"].as_array().unwrap_or(&vec![]) {
            if let Some([a, b]) = fu.as_array().map(Vec::as_slice).and_then(|x| <&[Value; 2]>::try_from(x).ok()).map(|x| x.as_slice()).map(|x| [&x[0], &x[1]]) {
                let (a, b) = (crate::commun::py_str(a), crate::commun::py_str(b));
                if ids.contains(&a) && ids.contains(&b) && a != b && a != "moi" && b != "moi" && !gardes.contains(&a) {
                    if fusions.insert(a.clone(), b).is_none() {
                        ordre.push(a);
                    }
                }
            }
        }
        let oublier: Vec<String> = plan["oublier"].as_array().unwrap_or(&vec![]).iter().filter_map(|i| i.as_str()).filter(|i| ids.contains(*i) && *i != "moi" && !gardes.contains(*i)).map(String::from).collect();
        let mut tous = ordre;
        tous.extend(oublier);
        let (o, fu) = self.effacer(d, &tous, &fusions, false);
        (classes, renommes, o, fu)
    }

    fn vider_memoire(self: &Arc<Self>) -> Resultat {
        let n = self.base.avec(|d| noeuds_de(d).len() as i64 - 1);
        let me = self.clone();
        let oui = move || {
            me.base.avec(|d| {
                me.sauvegarder_tout(d);
                noeuds_mut(d).retain(|x| s(x, "id") == "moi");
                d["liens"] = json!([]);
            });
            Resultat::dire("C'est fait, ma mémoire est vide. Si tu changes d'avis, dis « annule le rangement ».")
        };
        if n <= 0 {
            return Resultat::dire("Ma mémoire est déjà vide.");
        }
        Resultat::question(format!("Tu veux vraiment que j'oublie tout ce que je sais sur toi ({n} souvenirs) ? Tu pourras annuler."), "D'accord, je garde tout.", oui)
    }

    /// « Range » : bruit, doublons, puis l'IA classe, fusionne et renomme. Photo avant : « annule le rangement ».
    fn ranger_memoire(&self) -> Resultat {
        let (o1, f1, copie) = self.base.avec(|d| {
            self.sauvegarder_tout(d);
            let sugg: Vec<Value> = self.suggestions_de(d).into_iter().filter(|x| x.get("vers").is_some() || RAISONS_SURES.contains(&s(x, "raison"))).collect();
            let ids: Vec<String> = sugg.iter().map(|x| s(x, "id").to_string()).collect();
            let fusions: HashMap<String, String> = sugg.iter().filter(|x| x.get("vers").is_some()).map(|x| (s(x, "id").to_string(), s(x, "vers").to_string())).collect();
            let (o, fu) = self.effacer(d, &ids, &fusions, false);
            (o, fu, d.clone())
        });
        let plan = self.plan_de_l_ia(&copie); // sans bloquer la memoire pendant que l'IA reflechit
        let (classes, renommes, o2, f2, total) = self.base.avec(|d| {
            let (c, r, o, fu) = self.appliquer_plan(d, &plan);
            (c, r, o, fu, noeuds_de(d).len() as i64 - 1)
        });
        let (oublies, fusionnes) = (o1 + o2, f1 + f2);
        let morceaux: Vec<String> = [(oublies, "oubliés"), (fusionnes, "doublons fusionnés"), (classes, "reclassés"), (renommes, "renommés")].iter().filter(|(x, _)| *x > 0).map(|(x, m)| format!("{x} {m}")).collect();
        if morceaux.is_empty() {
            return Resultat::dire(format!("Ta mémoire est déjà bien rangée ({total} souvenirs, chacun dans son dossier)."));
        }
        Resultat::dire(format!("Mémoire rangée : {}. Il reste {total} souvenirs, chacun dans son dossier du coffre Obsidian. Si ça ne te plaît pas, dis « annule le rangement ».", morceaux.join(", ")))
    }

    fn annuler_rangement(&self) -> Resultat {
        let r = self.annuler_nettoyage();
        let ok = r["ok"].as_bool().unwrap_or(false);
        let msg = r.get("message").and_then(Value::as_str).or_else(|| r.get("erreur").and_then(Value::as_str)).unwrap_or("");
        if ok { Resultat::dire(msg) } else { Resultat::echec(msg) }
    }

    fn ajouter_note(&self, nom: &str, type_: &str) -> Value {
        let nom = nom.trim();
        if nom.is_empty() || nom.chars().count() > 60 {
            return json!({"ok": false, "erreur": "Une note doit contenir entre 1 et 60 caractères."});
        }
        if contient_secret(&[nom]) {
            return json!({"ok": false, "erreur": "Les mots de passe, codes et clés secrètes ne sont pas mémorisés."});
        }
        self.base.avec(|d| {
            if noeuds_de(d).iter().any(|n| s(n, "id") == cle(nom)) {
                return json!({"ok": false, "erreur": "Cette note existe déjà."});
            }
            let id = self.noeud(d, nom, type_, 60, false);
            liens_mut(d).push(json!({"a": "moi", "b": id, "relation": "a noté", "cree": maintenant_s()}));
            json!({"ok": true})
        })
    }

    fn ajouter_lien(&self, a: &str, b: &str, relation: &str) -> Value {
        let (a, b, relation) = (a.trim(), b.trim(), relation.trim());
        if a.is_empty() || b.is_empty() || a == b {
            return json!({"ok": false, "erreur": "Choisis deux notes différentes à relier."});
        }
        if relation.is_empty() || relation.chars().count() > 40 {
            return json!({"ok": false, "erreur": "La relation doit contenir entre 1 et 40 caractères."});
        }
        self.base.avec(|d| {
            let ids: HashSet<&str> = noeuds_de(d).iter().map(|n| s(n, "id")).collect();
            if !ids.contains(a) || !ids.contains(b) {
                return json!({"ok": false, "erreur": "Une des notes choisies n'existe plus."});
            }
            match liens_mut(d).iter_mut().find(|l| s(l, "a") == a && s(l, "b") == b) {
                Some(l) => {
                    l["relation"] = json!(relation);
                    l["maj"] = json!(maintenant_s());
                }
                None => liens_mut(d).push(json!({"a": a, "b": b, "relation": relation, "cree": maintenant_s()})),
            }
            json!({"ok": true})
        })
    }

    fn api(self: &Arc<Self>, methode: &str, p: &Value) -> Value {
        if methode != "GET" && methode != "POST" {
            return json!({"ok": false, "erreur": "Méthode non prise en charge."});
        }
        let avec_message = |m: &str| {
            let mut e = self.etat_memoire();
            e["message"] = json!(m);
            e
        };
        if methode == "POST" {
            let action = p.get("action").map(crate::commun::py_str);
            match action.as_deref() {
                Some("ajouter") => {
                    let texte = param(p, "texte").trim().to_string();
                    if texte.is_empty() {
                        return json!({"ok": false, "erreur": "Écris d’abord le contenu du souvenir."});
                    }
                    let r = self.retenir(&texte);
                    if !r.ok {
                        return json!({"ok": false, "erreur": r.dire});
                    }
                }
                Some("ajouter_note") => {
                    let r = self.ajouter_note(&param(p, "nom"), &p.get("type").map(crate::commun::py_str).unwrap_or_else(|| "autre".into()));
                    if !r["ok"].as_bool().unwrap_or(false) {
                        return r;
                    }
                }
                Some("lier") => {
                    let r = self.ajouter_lien(&param(p, "a"), &param(p, "b"), &param(p, "relation"));
                    if !r["ok"].as_bool().unwrap_or(false) {
                        return r;
                    }
                }
                Some("supprimer") => {
                    let id = param(p, "id");
                    if id.is_empty() || id == "moi" {
                        return json!({"ok": false, "erreur": "Ce souvenir ne peut pas être supprimé."});
                    }
                    let existe = self.base.avec(|d| {
                        if !noeuds_de(d).iter().any(|n| s(n, "id") == id) {
                            return false;
                        }
                        self.effacer(d, std::slice::from_ref(&id), &HashMap::new(), true);
                        true
                    });
                    if !existe {
                        return json!({"ok": false, "erreur": "Ce souvenir n'existe plus."});
                    }
                }
                Some("nettoyer") => {
                    let ids = match p.get("ids") {
                        None | Some(Value::Null) => None,
                        Some(Value::Array(a)) => Some(a.iter().map(crate::commun::py_str).collect::<Vec<_>>()),
                        Some(_) => return json!({"ok": false, "erreur": "Liste de souvenirs invalide."}),
                    };
                    let m = self.nettoyer(ids);
                    return avec_message(s(&m, "message"));
                }
                Some("annuler_nettoyage") => {
                    let r = self.annuler_nettoyage();
                    if !r["ok"].as_bool().unwrap_or(false) {
                        return r;
                    }
                    return avec_message(s(&r, "message"));
                }
                Some("modifier") => {
                    let r = self.modifier(p);
                    if !r["ok"].as_bool().unwrap_or(false) {
                        return r;
                    }
                    if let Some(m) = r.get("message").and_then(Value::as_str).filter(|m| !m.is_empty()) {
                        return avec_message(m);
                    }
                }
                Some("supprimer_lien") => {
                    let (source, cible) = (param(p, "a"), param(p, "b"));
                    if source.is_empty() || cible.is_empty() {
                        return json!({"ok": false, "erreur": "Le lien à supprimer est incomplet."});
                    }
                    let trouve = self.base.avec(|d| {
                        let avant = liens_de(d).len();
                        liens_mut(d).retain(|l| !(s(l, "a") == source && s(l, "b") == cible));
                        liens_de(d).len() != avant
                    });
                    if !trouve {
                        return json!({"ok": false, "erreur": "Ce lien n'existe plus."});
                    }
                }
                _ => return json!({"ok": false, "erreur": "Action mémoire inconnue."}),
            }
        }
        self.etat_memoire()
    }
}

impl Module for Memoire {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let mem = Arc::new(Mem { base: Coffre::new(dossier_coffre(&ctx)), ctx: ctx.clone(), ajouts: Mutex::new(0) });
        // 1re fois : l'ancienne memoire (donnees\memoire.json) devient un coffre Obsidian
        let ancien = ctx.dossier_donnees().join("donnees").join("memoire.json");
        if mem.base.notes().is_empty() && ancien.exists() {
            match std::fs::read_to_string(&ancien).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
                Some(vieux) => {
                    let n = mem.base.avec(|d| {
                        if let Some(nn) = vieux.get("noeuds").and_then(Value::as_array).filter(|a| !a.is_empty()) {
                            d["noeuds"] = Value::Array(nn.clone());
                        }
                        d["liens"] = vieux.get("liens").cloned().filter(|l| l.as_array().is_some_and(|a| !a.is_empty())).unwrap_or(json!([]));
                        noeuds_de(d).len()
                    });
                    let _ = std::fs::rename(&ancien, ancien.with_file_name("memoire.avant-obsidian.json"));
                    ctx.info(&format!("mémoire : {n} souvenirs copiés dans le coffre Obsidian {}", mem.base.dossier.display()));
                }
                None => ctx.erreur("mémoire : copie vers le coffre Obsidian impossible"),
            }
        }

        let m = mem.clone();
        reg.api("memoire", move |methode, p| Ok(m.api(methode, &p)));
        let m = mem.clone();
        reg.contexte(move |q| m.contexte(q));
        if !ctx.simulation() {
            let m = mem.clone();
            reg.apres_echange(move |q, r| m.apres_echange(q, r));
        }
        let m = mem.clone();
        reg.outil(
            "retenir",
            "Retient durablement une information sur l'utilisateur (« souviens-toi que… », « retiens ça »).",
            vec![("fait", Param::texte("ce qu'il faut retenir, en une phrase compréhensible seule : remplace « ça », « cette commande »… par ce dont il s'agit VRAIMENT dans la conversation (la commande exacte, le nom). Pour la page ouverte dans Chrome, écris « cette page » : son adresse est ajoutée toute seule"))],
            &["fait"],
            move |a: Args| m.retenir(&a.texte("fait").unwrap_or_default()),
        );
        let m = mem.clone();
        reg.outil("ce_que_tu_sais", "Dit ce que Jarvis sait (sa mémoire) sur l'utilisateur ou sur un sujet.", vec![("sujet", Param::texte("personne ou sujet (vide = l'utilisateur)"))], &[], move |a| m.ce_que_tu_sais(&a.texte("sujet").unwrap_or_default()));
        let m = mem.clone();
        reg.outil("oublier_souvenir", "Oublie un souvenir précis de la mémoire (Jarvis demande confirmation).", vec![("sujet", Param::texte("le souvenir à oublier"))], &["sujet"], move |a| m.oublier_souvenir(&a.texte("sujet").unwrap_or_default()));
        let m = mem.clone();
        reg.outil("ranger_memoire", "Range / trie / réorganise toute la mémoire (« range ») : enlève le bruit et les doublons, puis classe chaque souvenir dans le bon dossier, fusionne et renomme. On peut annuler.", vec![], &[], move |_| m.ranger_memoire());
        let m = mem.clone();
        reg.outil("vider_memoire", "Oublie TOUTE la mémoire (tous les souvenirs), après un « oui » ; on peut annuler.", vec![], &[], move |_| m.vider_memoire());
        reg.regle(
            r"^(?:supprime|efface|vide|oublie|reinitialise)(?: moi)? (?:toute? (?:ta|la|ma) memoire|tout ce que tu sais(?: sur moi)?|tous (?:tes|les|mes) souvenirs|toute? ta memoire interne)$",
            20,
            |_, _| Some(vec![appel("vider_memoire", json!({}))]),
        );
        let m = mem.clone();
        reg.outil("annuler_nettoyage_memoire", "Annule le dernier nettoyage ou oubli de la mémoire (remet les souvenirs).", vec![], &[], move |_| m.annuler_rangement());
        reg.regle(
            r"^(?:range|ranges|trie|tries|nettoie|nettoies|organise|reorganise|classe|fais le menage dans|fait le menage dans|fais du tri dans|fait du tri dans|fais le tri dans|fait le tri dans)(?: un peu)? (?:ma|ta|la) memoire$|^(?:range|ranges|range toi|range tout ca|range ta tete|range tes souvenirs|range ton cerveau)$",
            21,
            |_, _| Some(vec![appel("ranger_memoire", json!({}))]),
        );
        reg.regle(
            r"^(?:annule|defais|annuler) (?:le |ce |mon |ton )?(?:dernier )?(?:nettoyage|rangement|menage|tri)(?: de (?:ma|ta|la) memoire)?$|^(?:restaure|remets) (?:ma|ta|la) memoire$",
            21,
            |_, _| Some(vec![appel("annuler_nettoyage_memoire", json!({}))]),
        );
        reg.regle(r"^oublie tout (?:ce que tu sais )?(?:sur|de|a propos de) (?P<s>.+)$", 71, |m, _| Some(vec![appel("oublier_souvenir", json!({"sujet": m.name("s").map(|g| g.as_str()).unwrap_or("")}))]));
        // « oublie pas / ca / tout… » : le lookahead negatif du Python est verifie a la main
        reg.regle(r"^(?:oublie|efface de ta memoire|supprime de ta memoire|retire de ta memoire) (?P<s>.+?)(?: de ta memoire)?$", 70, |m, _| {
            static REFUS: OnceLock<Regex> = OnceLock::new();
            let refus = REFUS.get_or_init(|| Regex::new(r"^(?:pas\b|ca\b|cela\b|tout\b|ce que\b|ta derniere\b|la derniere\b)").unwrap());
            let tout = &m[0];
            let reste = ["oublie ", "efface de ta memoire ", "supprime de ta memoire ", "retire de ta memoire "].iter().find_map(|p| tout.strip_prefix(p)).unwrap_or(tout);
            if refus.is_match(reste) {
                return None;
            }
            Some(vec![appel("oublier_souvenir", json!({"sujet": m.name("s").map(|g| g.as_str()).unwrap_or("")}))])
        });
        reg.regle(r"^(?:souviens toi|rappelle toi|retiens|n'oublie pas|n oublie pas)(?: bien)?(?: dans ta memoire)? (?:que |qu'|de |d')?(?P<f>.+)$", 21, |m, t| {
            // « retiens CA », « c'est CE lien »... : seule l'IA, qui voit la conversation, sait de quoi il parle
            if renvoi_re().is_match(m.name("f").map(|g| g.as_str()).unwrap_or("")) {
                return Some(vec![]);
            }
            static DEBUT: OnceLock<Regex> = OnceLock::new();
            let r = DEBUT.get_or_init(|| Regex::new(r"(?i)^\W*(souviens[- ]toi|rappelle[- ]toi|retiens|n'oublie pas)(?: bien)?\s*(?:dans ta m[ée]moire\s*)?(?:que |qu'|de |d')?").unwrap());
            Some(vec![appel("retenir", json!({"fait": r.replace(t, "").trim()}))])
        });
        reg.regle(r"^(?:qu'est ce que|qu est ce que|que) tu sais (?:sur|de) (?P<s>.+?)$", 21, |m, _| Some(vec![appel("ce_que_tu_sais", json!({"sujet": m.name("s").map(|g| g.as_str()).unwrap_or("")}))]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{HoteMuet, Pont};

    fn ctx_temp(nom: &str) -> (Ctx, PathBuf) {
        let base = std::env::temp_dir().join(format!("jarvis-test-memoire-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let coffre = base.join("coffre");
        let ctx = Ctx::nouveau(json!({"memoire": {"coffre": coffre.to_string_lossy()}, "givre": {"url": "http://127.0.0.1:47859"}}), base.clone(), base.join("data"), Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        (ctx, base)
    }

    fn registre(ctx: Ctx) -> Registre {
        let mut reg = Registre::new(ctx);
        Memoire.installer(&mut reg);
        reg
    }

    #[test]
    fn analyse_bruit_et_doublons() {
        let n = vec![
            json!({"id": "moi", "nom": "Moi", "type": "moi", "cree": 1.0}),
            json!({"id": "les_livres", "nom": "Les livres", "type": "autre", "cree": 1.0}),
            json!({"id": "livre", "nom": "livre", "type": "autre", "cree": 2.0}),
            json!({"id": "3h", "nom": "3h", "type": "autre", "cree": 1.0}),
            json!({"id": "7_mai_2022", "nom": "7 mai 2022", "type": "autre", "cree": 1.0}),
            json!({"id": "foot", "nom": "Le foot", "type": "preference", "cree": 1.0}),
        ];
        let l = vec![json!({"a": "moi", "b": "foot", "relation": "aime"}), json!({"a": "moi", "b": "livre", "relation": "lit"}), json!({"a": "moi", "b": "les_livres", "relation": "lit"})];
        let s = analyser(&n, &l, 100.0);
        let raisons: Vec<(String, String)> = s.iter().map(|x| (x["id"].as_str().unwrap().to_string(), x["raison"].as_str().unwrap().to_string())).collect();
        assert!(raisons.contains(&("les_livres".into(), "doublon de « livre »".into())) || raisons.contains(&("livre".into(), "doublon de « Les livres »".into())), "{raisons:?}");
        assert!(raisons.contains(&("3h".into(), "heure ou durée seule".into())));
        assert!(raisons.contains(&("7_mai_2022".into(), "date seule".into())));
        assert!(!raisons.iter().any(|(i, _)| i == "foot" || i == "moi"));
    }

    #[test]
    fn coffre_aller_retour_obsidian() {
        let (ctx, base) = ctx_temp("coffre");
        let c = Coffre::new(dossier_coffre(&ctx));
        c.avec(|d| {
            d["noeuds"].as_array_mut().unwrap().push(json!({"id": "le_foot", "nom": "Le foot", "type": "preference", "cree": 10.0, "garde": true}));
            d["liens"].as_array_mut().unwrap().push(json!({"a": "moi", "b": "le_foot", "relation": "aime", "cree": 20.0}));
        });
        let moi = std::fs::read_to_string(c.dossier.join("Moi.md")).unwrap();
        assert!(moi.contains("- aime [[Le foot]] %%20%%"), "{moi}");
        assert!(moi.contains("\r\n"), "fins de ligne CRLF comme Python sous Windows");
        let foot = std::fs::read_to_string(c.dossier.join("Goûts").join("Le foot.md")).unwrap();
        assert!(foot.contains("garde: true") && foot.contains("# Le foot"));
        // une note ecrite a la main dans Obsidian est relue, avec son lien
        std::fs::create_dir_all(c.dossier.join("Personnes")).unwrap();
        std::fs::write(c.dossier.join("Personnes").join("Léa.md"), "# Léa\n\nMa copine.\n\n- aime [[Le foot]]\n").unwrap();
        let c2 = Coffre::new(c.dossier.clone());
        let (n, l) = c2.avec(|d| (d["noeuds"].clone(), d["liens"].clone()));
        let lea = n.as_array().unwrap().iter().find(|x| x["nom"] == "Léa").unwrap();
        assert_eq!(lea["type"], "personne");
        assert_eq!(lea["texte"], "Ma copine.");
        assert!(l.as_array().unwrap().iter().any(|x| x["a"] == "lea" && x["b"] == "le_foot"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn retenir_oublier_et_api() {
        let (ctx, base) = ctx_temp("api");
        let reg = registre(ctx);
        // sans barre ni Ollama : « retenir » garde la phrase telle quelle
        let r = reg.executer("retenir", json!({"fait": "j'aime le basket"}));
        assert_eq!(r.dire, "C'est noté, je m'en souviendrai.");
        let r = reg.executer("retenir", json!({"fait": "mon mot de passe est 1234"}));
        assert!(!r.ok);
        let etat = reg.appeler_api("memoire", "GET", json!({})).unwrap().unwrap();
        assert_eq!(etat["ok"], true);
        assert!(etat["noeuds"].as_array().unwrap().iter().any(|n| n["nom"] == "j'aime le basket"));
        let r = reg.executer("ce_que_tu_sais", json!({}));
        assert!(r.dire.starts_with("Je sais que tu a dit"), "{}", r.dire);
        // oubli avec confirmation
        let r = reg.executer("oublier_souvenir", json!({"sujet": "basket"}));
        assert!(r.confirmer.is_some(), "{}", r.dire);
        assert!(r.dire.contains("basket"));
        let rep = (r.confirmer.unwrap())();
        assert!(rep.dire.starts_with("C'est oublié"));
        let etat = reg.appeler_api("memoire", "POST", json!({"action": "annuler_nettoyage"})).unwrap().unwrap();
        assert_eq!(etat["ok"], true);
        assert!(etat["message"].as_str().unwrap().contains("Rangement annulé"));
        assert!(etat["noeuds"].as_array().unwrap().iter().any(|n| n["nom"] == "j'aime le basket"));
        // vider
        let r = reg.executer("vider_memoire", json!({}));
        assert!(r.dire.contains("souvenirs"));
        let _ = (r.confirmer.unwrap())();
        let etat = reg.appeler_api("memoire", "GET", json!({})).unwrap().unwrap();
        assert_eq!(etat["noeuds"].as_array().unwrap().len(), 1);
        let etat = reg.appeler_api("memoire", "POST", json!({"action": "ajouter_note", "nom": "Ma note", "type": "projet"})).unwrap().unwrap();
        assert!(etat["noeuds"].as_array().unwrap().iter().any(|n| n["nom"] == "Ma note" && n["type"] == "projet"));
        let inconnu = reg.appeler_api("memoire", "POST", json!({"action": "zzz"})).unwrap().unwrap();
        assert_eq!(inconnu["erreur"], "Action mémoire inconnue.");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn regles_memoire() {
        let (ctx, base) = ctx_temp("regles");
        let reg = registre(ctx);
        let nom = |t: &str| -> Option<String> {
            match reg.avant(t) {
                jarvis_registre::Avant::Appels { appels, .. } => Some(format!("{}{}", appels[0].0, appels[0].1)),
                _ => None,
            }
        };
        assert_eq!(nom("Oublie tout ce que tu sais sur Léa").unwrap(), r#"oublier_souvenir{"sujet":"lea"}"#);
        assert_eq!(nom("oublie le foot").unwrap(), r#"oublier_souvenir{"sujet":"le foot"}"#);
        assert!(nom("oublie ca").is_none());
        assert!(nom("oublie pas mon rdv").is_none());
        assert_eq!(nom("range ma mémoire").unwrap(), "ranger_memoire{}");
        assert_eq!(nom("retiens que j'aime les pates").unwrap(), r#"retenir{"fait":"j'aime les pates"}"#);
        assert!(nom("retiens ça").is_none());
        assert_eq!(nom("efface toute ma mémoire").unwrap(), "vider_memoire{}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
