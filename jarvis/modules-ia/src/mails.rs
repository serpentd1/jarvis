//! Mails : « resume-moi ce mail », « que repondre ? » (port de modules/mails.py).
//! Le contenu complet vient de la barre (`GET /mail?n=`), l'IA (via la barre) le resume : rien de reimplemente ici.

use crate::commun::{maintenant_s, py_str};
use crate::ia;
use jarvis_registre::{Args, Ctx, Module, Param, Registre, Resultat, appel, http, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;

pub struct Mails;

const VALIDITE_SELECTION: f64 = 300.0; // « ce mail » = celui ouvert dans l'ile il y a moins de 5 min

fn selection(ctx: &Ctx) -> Option<Value> {
    let s = ctx.hote().selection()?;
    let t = s.get("t").and_then(Value::as_f64).unwrap_or(0.0);
    if s.get("type").and_then(Value::as_str) == Some("mail") && maintenant_s() - t < VALIDITE_SELECTION { Some(s) } else { None }
}

fn get_ou_none(v: &Value, cle: &str) -> String {
    v.get(cle).map(py_str).unwrap_or_else(|| "None".into())
}

/// `ctx.givre.mail(n)` : le contenu complet du mail n (GET /mail?n=), None si indisponible.
fn mail_complet(ctx: &Ctx, n: i64) -> Option<Value> {
    let (_, v) = http::requete("GET", ia::port_barre(ctx), &format!("/mail?n={n}"), None, &[], Duration::from_secs(15)).ok()?;
    if v.get("ok").is_some_and(|o| o.as_bool().unwrap_or(false)) { Some(v) } else { None }
}

/// Quel mail ? Le numero donne, sinon l'expediteur, sinon celui ouvert dans l'ile, sinon le premier.
fn trouver(ctx: &Ctx, n: Option<i64>, de: &str, texte: &str) -> (Option<i64>, Vec<Value>) {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"(?i)(?:n°|numero|numéro|mail)\s*(\d+)").unwrap());
    let mut n = n;
    if n.is_none_or(|x| x < 0) {
        if let Some(m) = r.captures(texte) {
            n = m[1].parse().ok();
        }
    }
    let mails: Vec<Value> = ctx.barre().get("/etat").and_then(|e| e.get("mails").and_then(Value::as_array).cloned()).unwrap_or_default();
    if n.is_none_or(|x| x < 0) && !de.is_empty() {
        let cherche = normaliser(de);
        n = mails.iter().find(|x| normaliser(&x.get("de").map(py_str).unwrap_or_default()).contains(&cherche)).and_then(|x| x.get("n").and_then(Value::as_i64));
    }
    if n.is_none_or(|x| x < 0) {
        n = match selection(ctx) {
            Some(s) => s.get("n").and_then(Value::as_i64),
            None => mails.first().and_then(|m| m.get("n").and_then(Value::as_i64)),
        };
    }
    (n, mails)
}

fn resumer_mail(ctx: &Ctx, n: i64, de: &str, demande: &str) -> Resultat {
    let (n, mails) = trouver(ctx, Some(n), de, demande);
    let Some(n) = n else { return Resultat::echec("Je ne vois aucun mail : la barre Givre n'a pas de boîte mail connectée.") };
    let (entete, corps);
    if let Some(c) = mail_complet(ctx, n) {
        entete = format!("De : {}\nSujet : {}\nDate : {}", get_ou_none(&c, "de"), get_ou_none(&c, "sujet"), get_ou_none(&c, "date"));
        corps = crate::commun::debut(&c.get("texte").map(py_str).unwrap_or_default(), 8000);
    } else {
        // vieux Givre : on se contente de l'extrait
        let Some(x) = mails.iter().find(|x| x.get("n").and_then(Value::as_i64) == Some(n)) else { return Resultat::echec("Je ne trouve pas ce mail.") };
        entete = format!("De : {}\nSujet : {}\nDate : {}", get_ou_none(x, "de"), get_ou_none(x, "sujet"), get_ou_none(x, "date"));
        corps = format!("(seulement le début du mail) {}", x.get("extrait").map(py_str).unwrap_or_default());
    }
    let reponse = ia::discuter(
        ctx,
        &[
            json!({"role": "system", "content": "Tu es Jarvis, l'assistant d'un collégien. Tu réponds en français, en le tutoyant, en 2 à 4 phrases courtes faites pour être lues à voix haute (pas de liste, pas de markdown). Si le mail est une publicité ou une arnaque probable, dis-le. Si on te demande quoi répondre, propose une réponse courte qu'il pourrait envoyer lui-même (ou dis qu'il vaut mieux ne pas répondre)."}),
            json!({"role": "user", "content": format!("{entete}\n\n{corps}\n\n---\nÀ propos de ce mail : {demande}")}),
        ],
        0.3,
        300,
        false,
    );
    match reponse {
        Some(r) => Resultat::dire(r),
        None => Resultat::echec("Je n'arrive pas à lire ce mail."),
    }
}

impl Module for Mails {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let c = ctx.clone();
        reg.contexte(move |_| match selection(&c) {
            None => String::new(),
            Some(s) => format!(
                "L'UTILISATEUR REGARDE en ce moment, dans la barre, le mail n°{} {} : « ce mail », « résume-le » parlent de celui-là (outil resumer_mail).",
                get_ou_none(&s, "n"),
                jarvis_registre::securite::non_fiable("mail", &format!("de {} (« {} »)", get_ou_none(&s, "de"), get_ou_none(&s, "sujet")))
            ),
        });
        let c = ctx.clone();
        reg.outil(
            "resumer_mail",
            "Résume un mail, ou répond à une question sur un mail (que répondre, est-ce important…).",
            vec![
                ("n", Param::schema(json!({"type": "integer", "description": "numéro du mail (n°) dans les données ; -1 = celui ouvert"}))),
                ("de", Param::texte("expéditeur, si l'utilisateur le cite")),
                ("demande", Param::texte("ce que l'utilisateur veut savoir (par défaut : un résumé)")),
            ],
            &[],
            move |a: Args| resumer_mail(&c, a.entier("n").unwrap_or(-1), &a.texte("de").unwrap_or_default(), &a.texte("demande").unwrap_or_else(|| "Fais-moi un résumé".into())),
        );
        let repondre = r"que repondre|quoi repondre|que dois je repondre|que je (?:lui )?reponds|comment (?:lui )?repondre|que lui repondre|reponse";
        reg.regle(
            &format!(r"\b(resume|resumer|resume moi|fais moi un resume|fais un resume|explique moi)\b.*\b(mail|mails|courriel)\b|\b(mail|mails)\b.*\b(resume|resumer|dit quoi|parle de quoi|important|{repondre})\b"),
            24,
            |_, texte| {
                static R: OnceLock<Regex> = OnceLock::new();
                let r = R.get_or_init(|| Regex::new(r"\b(?:de|d'|du)\s*([A-Za-zÀ-ÿ0-9][\wÀ-ÿ&.\- ]{1,30})\s*[?.!]*$").unwrap());
                let de = r.captures(texte).map(|m| m[1].trim().to_string()).filter(|g| !g.to_lowercase().contains("mail")).unwrap_or_default();
                Some(vec![appel("resumer_mail", json!({"de": de, "demande": texte}))])
            },
        );
        let c = ctx;
        reg.regle(r"^(?:fais|fait) (?:moi )?un resume$|^resume (?:le|la|moi ca|ca)$|^(?:qu'est ce que|que) je (?:lui )?reponds$", 24, move |_, t| {
            if selection(&c).is_some() { Some(vec![appel("resumer_mail", json!({"demande": t}))]) } else { None }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::Avant;

    #[test]
    fn regles_mails() {
        let mut reg = Registre::new(crate::commun::ctx_test());
        Mails.installer(&mut reg);
        match reg.avant("Résume-moi le mail d'AliExpress") {
            Avant::Appels { appels, .. } => {
                assert_eq!(appels[0].0, "resumer_mail");
                assert_eq!(appels[0].1["de"], "AliExpress");
            }
            autre => panic!("{autre:?}"),
        }
        // « fais-moi un resume » sans mail ouvert dans l'ile : l'IA decide
        assert_eq!(reg.avant("fais moi un resume"), Avant::Rien);
    }

    #[test]
    fn sans_barre_pas_de_mail() {
        let mut reg = Registre::new(crate::commun::ctx_test());
        Mails.installer(&mut reg);
        let r = reg.executer("resumer_mail", json!({"n": 3}));
        assert!(!r.ok);
    }
}
