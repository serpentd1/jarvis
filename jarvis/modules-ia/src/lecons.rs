//! Reviser une lecon avec Jarvis, a l'oral (port de modules/lecons.py) : « apprends ma lecon de maths »
//! (texte copie, ou lu sur l'ecran), « fais-moi reciter ma lecon » (une question a la fois, score), « stop ».
//! Etat : `donnees\lecons.json` (meme format que le Python).

use crate::commun::{debut, maintenant_s, s};
use crate::{ecran, ia, win};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, normaliser, temps};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock};

pub struct Lecons;

fn fin_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(?:(?:hey )?jarvis )?(?:stop|arrete|on arrete|j'ai fini|c'est fini|fin de la revision|ca suffit|c'est bon|au revoir)\b").unwrap())
}

fn consigne(lecon: &str) -> String {
    format!(
        "Tu fais réciter sa leçon à un collégien, à l'oral. Voici la leçon :\n<<<\n{lecon}\n>>>\nPose UNE seule question courte à la fois, uniquement sur cette leçon, en variant (définitions, propriétés, formules, exemples, vocabulaire) et sans répéter une question déjà posée. Quand il répond, dis d'abord si c'est juste ; si c'est faux ou incomplet, donne gentiment la bonne réponse en une phrase. Puis pose la question suivante. Tout est lu à voix haute : phrases courtes, tutoiement, pas de markdown, formules écrites en mots (« a au carré plus b au carré »). Réponds UNIQUEMENT en JSON : {{\"juste\": true, false ou null (null s'il n'a pas encore répondu), \"dire\": \"ce que tu dis\"}}."
    )
}

fn vrai(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(t)) => !t.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    }
}

fn aujourd_hui() -> String {
    let t = temps::maintenant();
    format!("{:04}-{:02}-{:02}", t.annee, t.mois, t.jour)
}

/// Une « lecon » a reviser tiree de Pronote : les devoirs de la matiere demandee, sinon ceux du dernier cours de la
/// journee (deja commence). None si Pronote n'a rien d'utile.
pub fn lecon_depuis_pronote(p: &Value, matiere: &str, maintenant: &str) -> Option<Value> {
    if !p.is_object() || !vrai(p.get("connecte")) {
        return None;
    }
    let mut m = normaliser(matiere);
    let vide: Vec<Value> = vec![];
    if m.is_empty() {
        let passes: Vec<&Value> = p
            .get("cours_aujourdhui")
            .and_then(Value::as_array)
            .unwrap_or(&vide)
            .iter()
            .filter(|c| s(c, "debut") <= maintenant && !vrai(c.get("annule")) && !vrai(c.get("n_y_va_pas")) && !vrai(c.get("perso")))
            .collect();
        if let Some(dernier) = passes.last() {
            m = normaliser(s(dernier, "matiere"));
        }
    }
    let devoirs = p.get("devoirs").and_then(Value::as_array).unwrap_or(&vide);
    if m.is_empty() {
        if let Some(d) = devoirs.first() {
            m = normaliser(s(d, "matiere"));
        }
    }
    if m.is_empty() {
        return None;
    }
    let mut mots: Vec<String> = m.split_whitespace().filter(|x| x.chars().count() > 2).map(String::from).collect();
    if mots.is_empty() {
        mots = vec![m.clone()];
    }
    let choisis: Vec<&Value> = devoirs.iter().filter(|d| mots.iter().any(|x| normaliser(s(d, "matiere")).contains(x.as_str()))).collect();
    let nom = choisis.iter().map(|d| s(d, "matiere")).find(|x| !x.is_empty()).map(String::from).or_else(|| Some(matiere.to_string()).filter(|x| !x.is_empty())).unwrap_or_else(|| m.clone());
    let sujet = if !choisis.is_empty() {
        let texte: Vec<String> = choisis.iter().take(5).map(|d| format!("- {}", s(d, "texte"))).collect();
        format!(
            "Matière : {nom}. Voici ses devoirs sur Pronote (ils disent ce qu'il étudie en ce moment) :\n{}\nPose des questions de niveau collège sur CES notions (définitions, exemples, méthodes), avec tes propres connaissances.",
            texte.join("\n")
        )
    } else {
        format!("Matière : {nom}. Il n'y a pas de devoir noté dans Pronote pour cette matière : pose des questions de niveau collège sur les notions principales de cette matière au programme de son année.")
    };
    Some(json!({"matiere": nom, "texte": sujet, "cree": aujourd_hui(), "pronote": true}))
}

struct Revision {
    lecon: Value,
    messages: Vec<Value>,
    juste: i64,
    total: i64,
    derniere: f64,
}

struct Etat {
    ctx: Ctx,
    revision: Mutex<Option<Revision>>,
}

impl Etat {
    fn base(&self) -> Arc<jarvis_registre::Stockage> {
        self.ctx.stockage("lecons", json!({"lecons": []}))
    }

    fn trouver(&self, matiere: &str) -> Option<Value> {
        let lecons = self.base().lire()["lecons"].as_array().cloned().unwrap_or_default();
        let m = normaliser(matiere);
        for l in lecons.iter().rev() {
            let nom = normaliser(s(l, "matiere"));
            if !m.is_empty() && !nom.is_empty() && (nom.contains(&m) || m.contains(&nom)) {
                return Some(l.clone());
            }
        }
        if m.is_empty() { lecons.last().cloned() } else { None }
    }

    /// Pas de lecon enregistree : on revise d'apres Pronote (devoirs de la matiere, ou du dernier cours).
    fn lecon_pronote(&self, matiere: &str) -> Option<Value> {
        let e = self.ctx.barre().get("/etat").unwrap_or(json!({}));
        lecon_depuis_pronote(e.get("pronote").unwrap_or(&json!({})), matiere, &crate::commun::heure_hhmm())
    }

    fn demander_ia(&self, messages: &[Value]) -> (Value, String) {
        let brut = ia::discuter(&self.ctx, messages, 0.4, 120, true);
        match serde_json::from_str::<Value>(brut.as_deref().filter(|b| !b.is_empty()).unwrap_or("{}")) {
            Ok(d) if d.is_object() => (d.get("juste").cloned().unwrap_or(Value::Null), d.get("dire").filter(|v| vrai(Some(v))).map(crate::commun::py_str).unwrap_or_default().trim().to_string()),
            _ => (Value::Null, brut.unwrap_or_default().trim().to_string()),
        }
    }

    fn apprendre(&self, matiere: &str, source: &str) -> Resultat {
        let matiere = matiere.trim();
        let texte = if source == "ecran" {
            let t = win::capture(1280).and_then(|i| ecran::voir(&self.ctx, "Recopie fidèlement tout le texte de la leçon visible sur cette capture d'écran (titres, définitions, propriétés, formules, exemples). Rien d'autre.", &i.png_base64(), 0.1, 1500));
            match t.filter(|t| !t.is_empty()) {
                Some(t) => t,
                None => return Resultat::echec("Je n'arrive pas à lire la leçon sur ton écran."),
            }
        } else {
            let t = win::presse_papiers_texte().unwrap_or_default().trim().to_string();
            if t.chars().count() < 40 {
                return Resultat::echec("Copie d'abord ta leçon : sélectionne-la puis fais Contrôle C, et redis-le-moi. Ou dis : apprends ma leçon qui est sur l'écran.");
            }
            t
        };
        self.base().avec(|d| {
            let mut v: Vec<Value> = d["lecons"].as_array().cloned().unwrap_or_default();
            v.retain(|x| normaliser(s(x, "matiere")) != normaliser(matiere));
            v.push(json!({"matiere": matiere, "texte": debut(&texte, 8000), "cree": aujourd_hui()}));
            let n = v.len();
            d["lecons"] = Value::Array(v.split_off(n.saturating_sub(20)));
        });
        let de = if matiere.is_empty() { String::new() } else { format!(" de {matiere}") };
        Resultat::dire(format!("C'est noté, j'ai ta leçon{de}. Dis « fais-moi réciter ma leçon{de} » quand tu veux."))
    }

    fn reciter(&self, matiere: &str) -> Resultat {
        let lecon = self.trouver(matiere).or_else(|| self.lecon_pronote(matiere));
        let de = if matiere.is_empty() { String::new() } else { format!(" de {matiere}") };
        let Some(lecon) = lecon else {
            return Resultat::echec(format!("Je n'ai pas encore ta leçon{de}, et je ne trouve rien sur Pronote. Copie-la, puis dis : apprends ma leçon{de}."));
        };
        let mut messages = vec![json!({"role": "system", "content": consigne(s(&lecon, "texte"))}), json!({"role": "user", "content": "Je suis prêt, pose-moi la première question."})];
        *self.revision.lock().unwrap() = Some(Revision { lecon: lecon.clone(), messages: messages.clone(), juste: 0, total: 0, derniere: maintenant_s() });
        let (_, dire) = self.demander_ia(&messages);
        messages.push(json!({"role": "assistant", "content": dire}));
        if let Some(r) = self.revision.lock().unwrap().as_mut() {
            r.messages = messages;
        }
        let de = if s(&lecon, "matiere").is_empty() { String::new() } else { format!(" de {}", s(&lecon, "matiere")) };
        if vrai(lecon.get("pronote")) {
            return Resultat::dire(format!("Je n'ai pas ta leçon{de} enregistrée, alors je t'interroge d'après Pronote. Dis « stop » pour arrêter. {dire}"));
        }
        Resultat::dire(format!("C'est parti pour ta leçon{de} ! Dis « stop » pour arrêter. {dire}"))
    }

    fn bilan(&self) -> Option<String> {
        let r = self.revision.lock().unwrap().take()?;
        let (j, t) = (r.juste, r.total);
        if t == 0 {
            return Some("D'accord, on arrête la révision.".into());
        }
        let s = if j > 1 { "s" } else { "" };
        let fin = if j as f64 >= 0.8 * t as f64 {
            "Bravo, tu la connais très bien !"
        } else if j as f64 >= 0.5 * t as f64 {
            "Pas mal, continue comme ça !"
        } else {
            "Relis-la encore un peu, et on recommence."
        };
        Some(format!("Fin de la révision : {j} bonne{s} réponse{s} sur {t}. {fin}"))
    }

    /// Pendant une revision, ce que tu dis est ta reponse a la question.
    fn intercepter(&self, texte: &str, n: &str) -> Option<String> {
        let a_envoyer = {
            let mut g = self.revision.lock().unwrap();
            let r = g.as_mut()?;
            if maintenant_s() - r.derniere > 300.0 {
                // revision abandonnee depuis 5 min
                *g = None;
                return None;
            }
            if fin_re().is_match(n) {
                drop(g);
                return self.bilan();
            }
            r.derniere = maintenant_s();
            r.messages.push(json!({"role": "user", "content": texte}));
            if r.messages.len() <= 13 { r.messages.clone() } else { [&r.messages[..1], &r.messages[r.messages.len() - 12..]].concat() }
        };
        let (juste, dire) = self.demander_ia(&a_envoyer);
        if let Some(r) = self.revision.lock().unwrap().as_mut() {
            if !juste.is_null() {
                r.total += 1;
                r.juste += i64::from(vrai(Some(&juste)));
            }
            r.messages.push(json!({"role": "assistant", "content": dire}));
        }
        Some(if dire.is_empty() { "Je n'ai pas compris, tu peux répéter ?".to_string() } else { dire })
    }
}

impl Module for Lecons {
    fn installer(&self, reg: &mut Registre) {
        let e = Arc::new(Etat { ctx: reg.ctx(), revision: Mutex::new(None) });
        let x = e.clone();
        reg.intercepteur(move |t, n| x.intercepter(t, n));
        let x = e.clone();
        reg.fin_conversation(move || x.bilan());
        let x = e.clone();
        reg.outil(
            "apprendre_lecon",
            "Enregistre une leçon pour la faire réciter plus tard : le texte copié, ou ce qui est affiché à l'écran.",
            vec![("matiere", Param::texte("la matière ou le titre (ex : maths)")), ("source", Param::schema(json!({"type": "string", "enum": ["presse_papiers", "ecran"]})))],
            &[],
            move |a| x.apprendre(&a.texte("matiere").unwrap_or_default(), &a.texte("source").unwrap_or_else(|| "presse_papiers".into())),
        );
        let x = e.clone();
        reg.outil(
            "reciter_lecon",
            "Fait réviser l'utilisateur à l'oral (« fais-moi réviser ») : pose des questions une par une et corrige. Prend la leçon enregistrée, sinon ce qu'il étudie d'après Pronote (devoirs de la matière ou du dernier cours).",
            vec![("matiere", Param::texte("la matière (ex : maths), vide = la dernière leçon"))],
            &[],
            move |a| x.reciter(&a.texte("matiere").unwrap_or_default()),
        );
        let g = |m: &regex_lite::Captures, n: &str| m.name(n).map(|x| x.as_str().trim().to_string()).unwrap_or_default();
        reg.regle(
            r"^(?:(?:vas y |allez |bon )?(?:fais|fait|faire)(?: moi)? reviser|(?:on|je veux|j'aimerais|je voudrais) (?:reviser|reviser un peu)|interroge moi|teste moi|aide moi a reviser|on revise)(?: (?:ma |la |mon |mes |les )?(?:derniere )?(?:lecons?|cours))?(?: (?:de |d'|en |sur (?:le |la |les |l')?)(?P<m>[a-z' ]+?))?(?: s'il te plait| stp)?$",
            21,
            move |m, _| Some(vec![appel("reciter_lecon", json!({"matiere": g(m, "m")}))]),
        );
        reg.regle(
            r"^(?:apprends|retiens|enregistre|garde|memorise)(?: moi)? (?:ma|la|cette|mon) (?:lecon|cours)(?: d[e'] ?(?P<m>[a-z' ]+?))?(?P<e> (?:qui est )?(?:sur|a) (?:l'|l |mon )?ecran)?$",
            20,
            move |m, _| Some(vec![appel("apprendre_lecon", json!({"matiere": g(m, "m"), "source": if m.name("e").is_some() { "ecran" } else { "presse_papiers" }}))]),
        );
        reg.regle(
            r"^(?:fais|fait|faire)(?: moi)? (?:reciter|reviser) (?:ma|la|mon) (?:lecon|cours)(?: d[e'] ?(?P<m>[a-z' ]+))?$|^(?:interroge|teste)(?: moi)? (?:sur )?(?:ma|la|mon) (?:lecon|cours)(?: d[e'] ?(?P<m2>[a-z' ]+))?$",
            20,
            move |m, _| {
                let nom = if m.name("m").is_some() { g(m, "m") } else { g(m, "m2") };
                Some(vec![appel("reciter_lecon", json!({"matiere": nom}))])
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::Avant;
    use std::io::Read;

    #[test]
    fn pronote_devoirs() {
        let p = json!({"connecte": true, "cours_aujourdhui": [
            {"debut": "08:00", "matiere": "Maths"}, {"debut": "09:00", "matiere": "Anglais", "annule": true}, {"debut": "20:00", "matiere": "Sport"}],
            "devoirs": [{"matiere": "MATHEMATIQUES", "texte": "exo 3"}, {"matiere": "Maths", "texte": "apprendre le cours"}]});
        let l = lecon_depuis_pronote(&p, "", "10:00").unwrap();
        assert_eq!(l["matiere"], "Maths");
        assert!(l["texte"].as_str().unwrap().contains("- apprendre le cours"));
        assert_eq!(l["pronote"], true);
        assert!(lecon_depuis_pronote(&json!({"connecte": false}), "", "10:00").is_none());
        let sans = lecon_depuis_pronote(&p, "histoire", "10:00").unwrap();
        assert!(sans["texte"].as_str().unwrap().contains("pas de devoir"));
    }

    #[test]
    fn regles_lecons() {
        let mut reg = Registre::new(crate::commun::ctx_test());
        Lecons.installer(&mut reg);
        let un = |t: &str| match reg.avant(t) {
            Avant::Appels { appels, .. } => format!("{}{}", appels[0].0, appels[0].1),
            autre => format!("{autre:?}"),
        };
        assert_eq!(un("fais moi reviser ma leçon de maths"), r#"reciter_lecon{"matiere":"maths"}"#);
        assert_eq!(un("on revise"), r#"reciter_lecon{"matiere":""}"#);
        assert_eq!(un("apprends ma leçon d'histoire qui est sur l'écran"), r#"apprendre_lecon{"matiere":"histoire","source":"ecran"}"#);
        assert_eq!(un("retiens ma leçon"), r#"apprendre_lecon{"matiere":"","source":"presse_papiers"}"#);
        assert_eq!(un("interroge moi sur ma leçon de svt"), r#"reciter_lecon{"matiere":"svt"}"#);
    }

    #[test]
    fn revision_complete_avec_fausse_barre() {
        // fausse barre (port autorise 47852) : le 1er appel pose la question, les suivants corrigent
        let serveur = tiny_http::Server::http("127.0.0.1:47852").unwrap();
        let fil = std::thread::spawn(move || {
            let reps = [r#"{"juste": null, "dire": "Quelle est la capitale de la France ?"}"#, r#"{"juste": true, "dire": "Oui ! Et celle de l'Italie ?"}"#, r#"{"juste": false, "dire": "Non, c'est Rome. Et l'Espagne ?"}"#];
            for (i, mut rq) in serveur.incoming_requests().enumerate() {
                let mut c = String::new();
                let _ = rq.as_reader().read_to_string(&mut c);
                let v: Value = serde_json::from_str(&c).unwrap();
                assert_eq!(v["json"], true);
                let texte = reps[i.min(2)];
                let _ = rq.respond(tiny_http::Response::from_string(json!({"ok": true, "texte": texte}).to_string()));
                if i == 2 {
                    break;
                }
            }
        });
        let base = std::env::temp_dir().join(format!("jarvis-test-lecons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let ctx = Ctx::nouveau(json!({"givre": {"url": "http://127.0.0.1:47852"}}), base.clone(), base.clone(), Arc::new(jarvis_registre::HoteMuet::default()), Arc::new(jarvis_registre::Pont::new()));
        let mut reg = Registre::new(ctx.clone());
        Lecons.installer(&mut reg);
        // on enregistre une lecon directement dans le stockage (le presse-papiers reel n'est pas touche)
        ctx.stockage("lecons", json!({"lecons": []})).avec(|d| d["lecons"].as_array_mut().unwrap().push(json!({"matiere": "geo", "texte": "Paris est la capitale de la France.", "cree": "2026-11-28"})));
        let r = reg.executer("reciter_lecon", json!({"matiere": "geo"}));
        assert_eq!(r.dire, "C'est parti pour ta leçon de geo ! Dis « stop » pour arrêter. Quelle est la capitale de la France ?");
        assert_eq!(reg.avant("Paris"), Avant::Dire("Oui ! Et celle de l'Italie ?".into()));
        assert_eq!(reg.avant("Milan"), Avant::Dire("Non, c'est Rome. Et l'Espagne ?".into()));
        assert_eq!(reg.avant("stop"), Avant::Dire("Fin de la révision : 1 bonne réponse sur 2. Pas mal, continue comme ça !".into()));
        assert_eq!(reg.avant("Paris"), Avant::Rien);
        assert_eq!(reg.fin(), None);
        fil.join().unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }
}
