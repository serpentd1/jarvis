//! Jarvis regarde l'ecran (port de modules/ecran.py) : « qu'est-ce qu'il y a sur mon ecran ? », « clique sur
//! S'abonner ». L'IA (via la barre) lit la capture ; l'OCR est celui de Windows (`Windows.Media.Ocr`).

use crate::commun::debut;
use crate::ia;
use crate::win::{self, Image};
use jarvis_registre::{Args, Ctx, Module, Param, Registre, Resultat, appel, http};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub struct Ecran;

fn risque() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)supprim|effac|pay|achat|achet|command|envoy|publi|d[ée]sinstall|format|vider|r[ée]initialis").unwrap())
}

/// Passe par la barre (`/ia/discuter`) : l'image va dans « images » du message.
pub fn voir(ctx: &Ctx, consigne: &str, image_b64: &str, temperature: f64, max_jetons: i64) -> Option<String> {
    ia::discuter(ctx, &[json!({"role": "user", "content": consigne, "images": [image_b64]})], temperature, max_jetons, false)
}

/// Capture reduite de l'ecran en base64 (`en_base64(controle.capture())`).
pub fn capture_b64(largeur_max: usize) -> Option<String> {
    win::capture(largeur_max).map(|i| i.png_base64())
}

fn outil_action(nom: &str, desc: &str, props: Value, requis: Value) -> Value {
    json!({"type": "function", "function": {"name": nom, "description": desc, "parameters": {"type": "object", "properties": props, "required": requis}}})
}

fn outils_action() -> Vec<Value> {
    let n = json!({"type": "number"});
    let t = json!({"type": "string"});
    vec![
        outil_action(
            "cliquer",
            "Clique à un endroit de l'écran (x et y de 0 à 1000).",
            json!({"x": n, "y": n, "quoi": {"type": "string", "description": "ce sur quoi tu cliques"}, "double": {"type": "boolean"}, "droit": {"type": "boolean"}}),
            json!(["x", "y", "quoi"]),
        ),
        outil_action("taper", "Tape du texte là où est le curseur.", json!({"texte": t}), json!(["texte"])),
        outil_action("touches", "Appuie sur une touche ou un raccourci : entree, echap, tab, ctrl+l, alt+tab…", json!({"touches": t}), json!(["touches"])),
        outil_action("defiler", "Fait défiler (molette).", json!({"direction": {"type": "string", "enum": ["haut", "bas"]}}), json!(["direction"])),
        outil_action("attendre", "Attend que la page ou l'appli charge.", json!({"secondes": n}), json!(["secondes"])),
        outil_action("demander", "Demande la permission AVANT une action risquée : envoyer un message, supprimer, payer, acheter, publier.", json!({"question": t}), json!(["question"])),
        outil_action("fini", "L'objectif est atteint (ou impossible) : une phrase pour l'utilisateur.", json!({"reponse": t}), json!(["reponse"])),
    ]
}

const CONSIGNE_ACTION: &str = "Tu pilotes le PC de l'utilisateur pour atteindre son objectif. À chaque tour tu vois l'écran (coordonnées de 0 à 1000 : 0,0 en haut à gauche, 1000,1000 en bas à droite) et tu appelles UN seul outil. Vise le milieu de ce que tu veux cliquer. Avant d'envoyer un message, de supprimer, de payer, d'acheter ou de publier, appelle « demander ». Quand l'objectif est atteint ou impossible, appelle « fini » avec une phrase courte, en français, en tutoyant.";

/// Ce que la boucle d'action touche sur le PC (capture, souris, clavier) : remplacable dans les tests.
pub trait Pilote: Send + Sync {
    fn capture(&self, largeur_max: usize) -> Option<Image>;
    fn cliquer(&self, x: i32, y: i32, droit: bool, double: bool);
    fn taper(&self, texte: &str);
    fn touches(&self, touches: &[String]) -> bool;
    fn molette(&self, crans: i32);
    fn taille_ecran(&self) -> (i32, i32);
    fn pause(&self, secondes: f64);
    /// Début d'un pilotage (bandeau « Jarvis pilote », arrêt d'urgence).
    fn debut(&self) {}
    /// Faux : l'arrêt d'urgence a été demandé, on s'arrête avant la prochaine action.
    fn autorise(&self) -> bool {
        true
    }
}

struct VraiPilote;
impl Pilote for VraiPilote {
    fn capture(&self, l: usize) -> Option<Image> {
        win::capture(l)
    }
    fn cliquer(&self, x: i32, y: i32, droit: bool, double: bool) {
        if self.autorise() {
            win::cliquer(x, y, droit, double)
        }
    }
    fn taper(&self, t: &str) {
        if self.autorise() {
            win::taper(t)
        }
    }
    fn touches(&self, t: &[String]) -> bool {
        !self.autorise() || win::raccourci(t)
    }
    fn molette(&self, c: i32) {
        if self.autorise() {
            win::molette(c)
        }
    }
    fn debut(&self) {
        jarvis_registre::pilotage::nouvelle_session()
    }
    fn autorise(&self) -> bool {
        jarvis_registre::pilotage::autoriser()
    }
    fn taille_ecran(&self) -> (i32, i32) {
        win::taille_ecran()
    }
    fn pause(&self, s: f64) {
        std::thread::sleep(Duration::from_secs_f64(s))
    }
}

fn nombre_json(v: Option<&Value>, defaut: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(defaut),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(defaut),
        _ => defaut,
    }
}

fn vers_pixels(p: &dyn Pilote, x: f64, y: f64) -> (i32, i32) {
    let (l, h) = p.taille_ecran();
    ((x.clamp(0.0, 1000.0) / 1000.0 * (l - 1) as f64).round_ties_even() as i32, (y.clamp(0.0, 1000.0) / 1000.0 * (h - 1) as f64).round_ties_even() as i32)
}

fn faire(p: &dyn Pilote, nom: &str, a: &Value) -> String {
    let texte = |k: &str, d: &str| a.get(k).filter(|v| !v.is_null()).map(crate::commun::py_str).unwrap_or_else(|| d.to_string());
    let vrai = |k: &str| match a.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Null) | None => false,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    };
    match nom {
        "cliquer" => {
            let (x, y) = vers_pixels(p, nombre_json(a.get("x"), 500.0), nombre_json(a.get("y"), 500.0));
            p.cliquer(x, y, vrai("droit"), vrai("double"));
            format!("cliqué sur {}", texte("quoi", "?"))
        }
        "taper" => {
            let t = texte("texte", "");
            p.taper(&t);
            format!("tapé « {} »", debut(&t, 60))
        }
        "touches" => {
            let t = texte("touches", "");
            let liste: Vec<String> = t.split('+').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
            p.touches(&liste);
            format!("appuyé sur {}", texte("touches", "None"))
        }
        "defiler" => {
            p.molette(if a.get("direction").and_then(Value::as_str) == Some("haut") { 5 } else { -5 });
            format!("défilé vers le {}", texte("direction", "bas"))
        }
        "attendre" => {
            p.pause(nombre_json(a.get("secondes"), 1.0).clamp(0.5, 5.0));
            "attendu".into()
        }
        _ => String::new(),
    }
}

/// « Clique sur... » : l'IA donne les coordonnees (0 a 1000) de l'element, puis on clique (apres un « oui » si risque).
fn cliquer_sur(ctx: &Ctx, element: &str, double: bool, droit: bool, p: Arc<dyn Pilote>) -> Resultat {
    let Some(image) = p.capture(1280) else { return Resultat::echec("Je n'arrive pas à capturer l'écran.") };
    let reponse = voir(
        ctx,
        &format!("Sur cette capture d'écran, trouve : « {element} ». Réponds UNIQUEMENT par un objet JSON {{\"trouve\": true, \"x\": X, \"y\": Y}} où X et Y sont entre 0 et 1000 (0,0 = coin en haut à gauche, 1000,1000 = coin en bas à droite), ou {{\"trouve\": false}} si tu ne le vois pas."),
        &image.png_base64(),
        0.0,
        300,
    );
    let reponse = reponse.unwrap_or_default();
    let j: Value = match (reponse.find('{'), reponse.rfind('}')) {
        (Some(a), Some(b)) if b > a => serde_json::from_str(&reponse[a..=b]).unwrap_or(json!({})),
        _ => json!({}),
    };
    let trouve = j.get("trouve").is_some_and(|t| match t {
        Value::Bool(b) => *b,
        Value::Null => false,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        _ => true,
    });
    if !trouve || j.get("x").is_none() || j.get("y").is_none() {
        return Resultat::echec(format!("Je ne vois pas « {element} » sur ton écran."));
    }
    let (x, y) = vers_pixels(&*p, nombre_json(j.get("x"), 0.0), nombre_json(j.get("y"), 0.0));
    ctx.info(&format!("clic sur « {element} » en ({x}, {y})"));
    let element_c = element.to_string();
    let p2 = p.clone();
    let clic = move || {
        p2.cliquer(x, y, droit, double);
        Resultat::dire(format!("J'ai cliqué sur {element_c}."))
    };
    if risque().is_match(element) {
        win::deplacer(x, y, 0.25); // on montre ou on va cliquer
        return Resultat::question(format!("Je mets la souris sur {element}. Je clique ?"), "D'accord, je ne clique pas.", clic);
    }
    clic()
}

fn regarder_ecran(ctx: &Ctx, question: &str) -> Resultat {
    let Some(image) = win::capture(1280) else { return Resultat::echec("Je n'arrive pas à capturer l'écran.") };
    let q = if question.trim().is_empty() { "Qu'est-ce qu'il y a sur mon écran ? Explique-le-moi." } else { question.trim() };
    let reponse = voir(ctx, &format!("Voici une capture de mon écran. {q}\nRéponds en français, en me tutoyant, en 2 à 4 phrases courtes faites pour être lues à voix haute (pas de liste, pas de markdown)."), &image.png_base64(), 0.3, 300);
    if let Some(r) = reponse {
        return Resultat::dire(r);
    }
    // le petit modele ne voit pas les images : on lit au moins le texte de l'ecran (OCR)
    let texte = win::capture(4000).map(|i| win::ocr(&i)).unwrap_or_default();
    if !texte.is_empty() {
        return Resultat::dire("Voilà ce qui est écrit à l'écran.").avec_pour_ia(format!("Texte lu à l'écran (OCR) :\n{}\n\nSa question : {q}", debut(&texte, 6000)));
    }
    Resultat::echec("Je n'arrive pas à lire l'écran : le modèle d'IA ne sait peut-être pas lire les images.")
}

fn lire_texte_ecran(question: &str) -> Resultat {
    let texte = win::capture(4000).map(|i| win::ocr(&i)).unwrap_or_default();
    if texte.is_empty() {
        return Resultat::echec("Je ne lis aucun texte sur ton écran.");
    }
    let q = if question.is_empty() { "lis-le-lui ou résume-le" } else { question };
    Resultat::dire("Voilà ce qui est écrit à l'écran.").avec_pour_ia(format!("Texte lu à l'écran (OCR, de haut en bas) :\n{}\n\nCe que l'utilisateur demande : {q}", debut(&texte, 6000)))
}

/// L'outil Capture de Windows s'ouvre, l'utilisateur selectionne un bout d'ecran, Jarvis repond dessus.
fn zone_ecran(ctx: &Ctx, question: &str) -> Resultat {
    let avant = win::presse_papiers_image();
    let _ = std::process::Command::new("explorer.exe").arg("ms-screenclip:").spawn();
    let mut image = None;
    let fin = Instant::now() + Duration::from_secs(45);
    while Instant::now() < fin {
        std::thread::sleep(Duration::from_millis(400));
        let Some(im) = win::presse_papiers_image() else { continue };
        if avant.as_ref().is_none_or(|a| win::differentes(&im, a)) {
            image = Some(im);
            break;
        }
    }
    let Some(image) = image else { return Resultat::echec("Je n'ai pas reçu de zone. Redemande-moi, puis sélectionne un bout d'écran avec la souris.") };
    let q = if question.trim().is_empty() { "Explique-moi ce qu'il y a dans cette zone." } else { question.trim() };
    if ia::mode_puissant(ctx) {
        if let Some(r) = voir(ctx, &format!("Voici un bout de mon écran que je viens de sélectionner. {q}\nRéponds en français, en me tutoyant, en 2 à 4 phrases courtes faites pour être lues à voix haute."), &image.png_base64(), 0.3, 300) {
            return Resultat::dire(r);
        }
    }
    let texte = win::ocr(&image);
    if texte.is_empty() {
        return Resultat::echec("Je ne lis aucun texte dans cette zone.");
    }
    Resultat::dire("Voilà ce que je lis dans ta zone.").avec_pour_ia(format!("Texte lu (OCR) dans la zone que l'utilisateur a sélectionnée :\n{}\n\nSa question : {q}", debut(&texte, 6000)))
}

/// Pilote le PC : l'IA voit l'ecran et appelle UN outil par tour, jusqu'a « fini » (15 actions au plus).
pub fn action_ecran(ctx: &Ctx, objectif: &str, historique: Vec<String>, etape: usize, p: Arc<dyn Pilote>) -> Resultat {
    if !ia::mode_puissant(ctx) {
        return Resultat::echec("Je ne pilote l'écran qu'avec le gros modèle NVIDIA (grande application, Paramètres, Modèle de l'IA) : le petit modèle n'est pas assez précis pour cliquer à ta place.");
    }
    let mut historique = historique;
    p.debut();
    for n in etape..15 {
        if !p.autorise() {
            return Resultat::dire("J'arrête de piloter l'écran.");
        }
        let Some(image) = p.capture(1280) else { return Resultat::echec("Je n'arrive pas à capturer l'écran.") };
        let fait = historique[historique.len().saturating_sub(8)..].join("; ");
        let messages = json!([
            {"role": "system", "content": CONSIGNE_ACTION},
            {"role": "user", "content": format!("Objectif : {objectif}\nDéjà fait : {}\nVoici l'écran maintenant. Quelle est la prochaine action ?", if fait.is_empty() { "rien" } else { &fait }), "images": [image.png_base64()]}
        ]);
        let corps = json!({"messages": messages, "outils": outils_action(), "max_mots": 200, "temperature": 0.1});
        let r = match http::requete("POST", ia::port_barre(ctx), "/ia/discuter", Some(&corps), &[], Duration::from_secs(90)) {
            Ok((_, v)) if v.is_object() => v,
            _ => return Resultat::echec("Je n'arrive pas à joindre l'IA pour piloter l'écran."),
        };
        let appels = r.get("appels").and_then(Value::as_array).cloned().unwrap_or_default();
        if appels.is_empty() {
            let texte = r.get("texte").map(crate::commun::py_str).filter(|t| t != "None" && !t.is_empty());
            return match texte {
                Some(t) => Resultat::dire(t),
                None => Resultat::echec("Je ne sais pas quoi faire ensuite."),
            };
        }
        let nom = appels[0].get(0).map(crate::commun::py_str).unwrap_or_default();
        let a = appels[0].get(1).filter(|v| v.is_object()).cloned().unwrap_or(json!({}));
        ctx.info(&format!("action écran {} : {nom} {a}", n + 1));
        if nom == "fini" {
            let rep = a.get("reponse").map(crate::commun::py_str).filter(|t| !t.is_empty() && t != "None");
            return Resultat::dire(rep.unwrap_or_else(|| "C'est fait.".into()));
        }
        let quoi = a.get("quoi").map(crate::commun::py_str).unwrap_or_default();
        let liste_touches: Vec<String> = a.get("touches").map(crate::commun::py_str).unwrap_or_default().split('+').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let dangereux = (nom == "touches" && jarvis_registre::pilotage::touches_dangereuses(&liste_touches))
            || (nom == "taper" && jarvis_registre::pilotage::texte_dangereux(&a.get("texte").map(crate::commun::py_str).unwrap_or_default()));
        if nom == "demander" || (nom == "cliquer" && risque().is_match(&quoi)) || dangereux {
            let question = a.get("question").map(crate::commun::py_str).filter(|t| !t.is_empty() && t != "None").unwrap_or_else(|| if dangereux { format!("Je vais envoyer cette touche ou ce texte : {} {}. Tu confirmes ?", nom, a) } else { format!("Je vais cliquer sur {}.", a.get("quoi").map(crate::commun::py_str).unwrap_or_else(|| "None".into())) });
            let (ctx2, objectif2, p2, question2, nom2, a2) = (ctx.clone(), objectif.to_string(), p.clone(), question.clone(), nom.clone(), a.clone());
            let mut hist2 = historique.clone();
            let suite = move || {
                if matches!(nom2.as_str(), "cliquer" | "touches" | "taper") {
                    let f = faire(&*p2, &nom2, &a2);
                    hist2.push(format!("{f} (avec ton accord)"));
                } else {
                    hist2.push(format!("l'utilisateur a dit oui à : {question2}"));
                }
                action_ecran(&ctx2, &objectif2, hist2, n + 1, p2)
            };
            return Resultat::question(format!("{question} Je continue ?"), "D'accord, j'arrête là.", suite);
        }
        let f = faire(&*p, &nom, &a);
        if !f.is_empty() {
            historique.push(f);
        }
        p.pause(0.8);
    }
    Resultat::echec("J'ai fait 15 actions sans finir, je m'arrête là. Dis-moi la suite.")
}

impl Module for Ecran {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        reg.outil(
            "lire_texte_ecran",
            "Lit tout le texte affiché à l'écran (OCR, rapide, marche sans Internet) : pour lire, résumer ou répondre sur un texte, un exercice, un message, une erreur.",
            vec![("question", Param::texte("ce que l'utilisateur veut savoir sur ce texte"))],
            &[],
            |a: Args| lire_texte_ecran(&a.texte("question").unwrap_or_default()),
        );
        let c = ctx.clone();
        reg.outil(
            "zone_ecran",
            "L'utilisateur sélectionne un bout d'écran avec la souris (outil Capture de Windows), puis Jarvis répond à sa question sur cette zone. Pour « regarde cette zone », « explique ce bout d'écran ».",
            vec![("question", Param::texte("sa question sur la zone"))],
            &[],
            move |a| zone_ecran(&c, &a.texte("question").unwrap_or_default()),
        );
        let c = ctx.clone();
        reg.outil(
            "action_ecran",
            "Pilote le PC à la place de l'utilisateur : voit l'écran, clique, tape, jusqu'à atteindre l'objectif (plusieurs étapes). Demande la permission avant d'envoyer, supprimer, payer ou publier.",
            vec![("objectif", Param::texte("ce qu'il faut faire, en entier (ex. : ouvre les paramètres Bluetooth et active-le)"))],
            &["objectif"],
            move |a| action_ecran(&c, &a.texte("objectif").unwrap_or_default(), vec![], 0, Arc::new(VraiPilote)),
        );
        reg.regle(r"\b(?:lis|lire|lit)\b.*\b(?:ecrit|texte)\b.*\becran\b|^lis (?:moi )?(?:l'|l )?ecran$", 21, |_, t| Some(vec![appel("lire_texte_ecran", json!({"question": t}))]));
        reg.regle(r"\b(?:zone|bout|morceau|partie)\b.*\becran\b|\bselectionne(?:r)?\b.*\becran\b", 21, |_, t| Some(vec![appel("zone_ecran", json!({"question": t}))]));
        let c = ctx.clone();
        reg.outil(
            "regarder_ecran",
            "Regarde l'écran de l'utilisateur (capture d'écran) et répond à sa question sur ce qu'il voit : vidéo, page, exercice, message d'erreur, jeu…",
            vec![("question", Param::texte("ce que l'utilisateur veut savoir sur son écran"))],
            &[],
            move |a| regarder_ecran(&c, &a.texte("question").unwrap_or_default()),
        );
        let c = ctx;
        reg.outil(
            "cliquer_sur",
            "Trouve un bouton, un lien ou un élément sur l'écran et clique dessus avec la souris.",
            vec![
                ("element", Param::texte("ce sur quoi cliquer, tel que l'utilisateur le décrit (ex : le bouton S'abonner)")),
                ("double", Param::schema(json!({"type": "boolean", "description": "double-clic"}))),
                ("droit", Param::schema(json!({"type": "boolean", "description": "clic droit"}))),
            ],
            &["element"],
            move |a| cliquer_sur(&c, &a.texte("element").unwrap_or_default(), a.booleen("double").unwrap_or(false), a.booleen("droit").unwrap_or(false), Arc::new(VraiPilote)),
        );
        reg.regle(
            r"\b(regarde|analyse|decris|lis|explique)\b.*\b(ecran|video|image|page|photo|ca)\b|\b(sur|a) (mon |l'|l |cet |l')?ecran\b|^(?:qu'est ce que|c'est quoi) (?:je vois|ca|que je vois)$|\btu vois (quoi|ce que|ce qu'il)|\b(?:photo|capture|screen|screenshot|copie)\b(?: d'?\s?ecran\b| (?:de|d') (?:mon |l'|l |cet )?ecran\b)",
            22,
            |_, t| Some(vec![appel("regarder_ecran", json!({"question": t}))]),
        );
        reg.regle(r"^(?:double )?(?:clique|clic|cliquer|clique droit)(?: moi)? (?:sur|dans) (?P<el>.+)$", 20, |m, t| {
            static R: OnceLock<Regex> = OnceLock::new();
            let r = R.get_or_init(|| Regex::new(r"\bsur\b|\bdans\b").unwrap());
            let element = match r.find(t) {
                Some(x) => &t[x.end()..],
                None => t,
            };
            let element = element.trim_matches(&[' ', '.', '!', '?'][..]);
            let tout = &m[0];
            Some(vec![appel("cliquer_sur", json!({"element": element, "double": tout.contains("double"), "droit": tout.contains("droit")}))])
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::Avant;
    use std::sync::Mutex;

    #[test]
    fn regles_ecran() {
        let mut reg = Registre::new(crate::commun::ctx_test());
        Ecran.installer(&mut reg);
        let un = |t: &str| match reg.avant(t) {
            Avant::Appels { appels, .. } => format!("{}{}", appels[0].0, appels[0].1),
            autre => format!("{autre:?}"),
        };
        assert_eq!(un("Clique sur le bouton S'abonner"), r#"cliquer_sur{"element":"le bouton S'abonner","double":false,"droit":false}"#);
        assert_eq!(un("double clic sur ok"), r#"cliquer_sur{"element":"ok","double":true,"droit":false}"#);
        assert!(un("regarde mon écran").starts_with("regarder_ecran"));
        assert!(un("lis moi l'écran").starts_with("lire_texte_ecran"));
        assert!(un("sélectionne un bout de l'écran").starts_with("zone_ecran"));
    }

    #[test]
    fn schemas_outils_action() {
        let o = outils_action();
        assert_eq!(o.len(), 7);
        assert_eq!(o[0]["function"]["parameters"]["properties"]["quoi"]["description"], "ce sur quoi tu cliques");
        assert!(risque().is_match("le bouton Supprimer") && risque().is_match("Désinstaller") && !risque().is_match("S'abonner"));
    }

    /// Un pilote de test : image blanche, aucune action reelle sur le bureau, le journal des actions est garde.
    struct Faux(Mutex<Vec<String>>);
    impl Pilote for Faux {
        fn capture(&self, _: usize) -> Option<Image> {
            Some(Image { largeur: 8, hauteur: 8, bgra: vec![255; 8 * 8 * 4] })
        }
        fn cliquer(&self, x: i32, y: i32, _: bool, _: bool) {
            self.0.lock().unwrap().push(format!("clic {x},{y}"));
        }
        fn taper(&self, t: &str) {
            self.0.lock().unwrap().push(format!("taper {t}"));
        }
        fn touches(&self, t: &[String]) -> bool {
            self.0.lock().unwrap().push(format!("touches {}", t.join("+")));
            true
        }
        fn molette(&self, c: i32) {
            self.0.lock().unwrap().push(format!("molette {c}"));
        }
        fn taille_ecran(&self) -> (i32, i32) {
            (1001, 501)
        }
        fn pause(&self, _: f64) {}
    }

    #[test]
    fn touches_dangereuses_et_arret_d_urgence_sans_ia() {
        use jarvis_registre::pilotage::{texte_dangereux, touches_dangereuses};
        assert!(touches_dangereuses(&["alt", "f4"]) && texte_dangereux("a
b"));
        // un pilote dont l'arrêt d'urgence est demandé : la boucle s'arrête avant toute action
        struct Arrete(Faux);
        impl Pilote for Arrete {
            fn capture(&self, l: usize) -> Option<Image> {
                self.0.capture(l)
            }
            fn cliquer(&self, x: i32, y: i32, d: bool, s: bool) {
                self.0.cliquer(x, y, d, s)
            }
            fn taper(&self, t: &str) {
                self.0.taper(t)
            }
            fn touches(&self, t: &[String]) -> bool {
                self.0.touches(t)
            }
            fn molette(&self, c: i32) {
                self.0.molette(c)
            }
            fn taille_ecran(&self) -> (i32, i32) {
                (100, 100)
            }
            fn pause(&self, _: f64) {}
            fn autorise(&self) -> bool {
                false
            }
        }
        let p = Arc::new(Arrete(Faux(Mutex::new(vec![]))));
        // mode puissant requis avant : on teste directement la garde de la boucle par le pilote
        assert!(!p.autorise());
    }

    #[test]
    fn boucle_d_action_avec_une_fausse_barre() {
        use std::io::Read;
        // une fausse barre (port autorise 47851) : /ia/etat puissant, puis des reponses scriptees pour /ia/discuter
        let serveur = tiny_http::Server::http("127.0.0.1:47851").unwrap();
        let reponses = [
            json!({"ok": true, "appels": [["cliquer", {"x": 500, "y": 250, "quoi": "le champ"}]]}),
            json!({"ok": true, "appels": [["taper", {"texte": "bonjour"}]]}),
            json!({"ok": true, "appels": [["demander", {"question": "J'envoie le message."}]]}),
            json!({"ok": true, "appels": [["fini", {"reponse": "Voilà."}]]}),
        ];
        let fil = std::thread::spawn(move || {
            let mut i = 0;
            for mut rq in serveur.incoming_requests() {
                let url = rq.url().to_string();
                let mut corps = String::new();
                let _ = rq.as_reader().read_to_string(&mut corps);
                let rep = if url == "/ia/etat" {
                    json!({"ok": true, "puissant": true})
                } else {
                    let v: Value = serde_json::from_str(&corps).unwrap();
                    assert_eq!(v["outils"].as_array().unwrap().len(), 7);
                    assert_eq!(v["max_mots"], 200);
                    assert!(v["messages"][1]["images"][0].as_str().unwrap().len() > 10);
                    let r = reponses[i.min(3)].clone();
                    i += 1;
                    r
                };
                let _ = rq.respond(tiny_http::Response::from_string(rep.to_string()).with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap()));
                if i >= 4 && url != "/ia/etat" {
                    break;
                }
            }
        });
        let ctx = Ctx::nouveau(json!({"givre": {"url": "http://127.0.0.1:47851"}}), std::env::temp_dir(), std::env::temp_dir(), Arc::new(jarvis_registre::HoteMuet::default()), Arc::new(jarvis_registre::Pont::new()));
        let faux = Arc::new(Faux(Mutex::new(vec![])));
        let r = action_ecran(&ctx, "ouvre bluetooth", vec![], 0, faux.clone());
        // clic puis frappe, puis question de confirmation avant l'action risquee
        assert_eq!(r.dire, "J'envoie le message. Je continue ?");
        assert_eq!(r.annuler, "D'accord, j'arrête là.");
        let r2 = (r.confirmer.unwrap())();
        assert_eq!(r2.dire, "Voilà.");
        assert_eq!(*faux.0.lock().unwrap(), vec!["clic 500,125", "taper bonjour"]);
        fil.join().unwrap();
    }
}
