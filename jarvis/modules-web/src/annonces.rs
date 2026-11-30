//! Annonces à voix haute de ce qui arrive dans la barre : nouvelle note, mail important, message Discord, SMS ou
//! appel sur le téléphone, fin de minuteur… (réglable dans config.toml, section [annonces]). Les codes de
//! vérification ne sont jamais lus à voix haute, et le contenu des messages n'est pas écrit dans le journal.
//! (modules/annonces.py)

use crate::horloge::{Dt, strptime};
use crate::partage::{concentration_jusqua, maintenant_s};
use jarvis_registre::{Ctx, Module, Registre, masquer_codes};
use regex_lite::Regex;
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

pub struct Annonces;

/// Au-delà, on résume (« Et 4 autres notifications. ») au lieu de tout lire.
const MAX_PAR_TOUR: usize = 3;

/// « 22:00-07:00 » -> vrai si l'heure actuelle est dans ce créneau.
pub fn dans_creneau(creneau: &str, maintenant: &Dt) -> bool {
    let parts: Vec<&str> = creneau.split('-').collect();
    if parts.len() != 2 {
        return false;
    }
    let lire = |x: &str| strptime(x.trim(), "H:M").map(|d| d.heure * 60 + d.minute);
    let (Some(debut), Some(fin)) = (lire(parts[0]), lire(parts[1])) else { return false };
    // l'heure « courante » compte les secondes : debut <= h < fin
    let h = maintenant.heure * 60 + maintenant.minute;
    let h_sec = h * 60 + maintenant.seconde;
    let (debut_s, fin_s) = (debut * 60, fin * 60);
    let _ = h_sec;
    if debut_s <= fin_s { debut_s <= h_sec && h_sec < fin_s } else { h_sec >= debut_s || h_sec < fin_s }
}

fn court(texte: &str) -> String {
    let n = 180;
    let mut s: String = texte.chars().take(n).collect();
    if texte.chars().count() > n {
        s.push('…');
    }
    s
}

fn pourcent(texte: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\d+\s*%").unwrap()).find(texte).map(|m| m.as_str().to_string())
}

/// Notification de « Mobile connecté » (sms, appel, appli, batterie).
pub fn phrase_telephone(genre: &str, titre: &str, texte: &str) -> String {
    let code = |t: &str| masquer_codes(t, "(code masqué)");
    match genre {
        "appel" => {
            if texte.to_lowercase().contains("manqu") { format!("Appel manqué de {titre}.") } else { format!("{titre} t'appelle sur ton téléphone.") }
        }
        "batterie" => match pourcent(texte) {
            Some(p) => format!("Ton téléphone n'a plus que {p} de batterie."),
            None => "Ton téléphone n'a presque plus de batterie.".to_string(),
        },
        "appli" => {
            let (appli, de) = match titre.split_once(" — ") {
                Some((a, d)) => (a, d),
                None => (titre, ""),
            };
            if !de.is_empty() {
                format!("{appli} sur ton téléphone, de {} : {texte}", code(de))
            } else {
                format!("Notification sur ton téléphone : {}. {texte}", code(appli)).trim().to_string()
            }
        }
        _ => format!("SMS de {titre} : {texte}"),
    }
}

fn txt(n: &Value, cle: &str) -> String {
    n[cle].as_str().unwrap_or("").to_string()
}

pub fn phrase(n: &Value) -> String {
    let source = txt(n, "source");
    let titre = txt(n, "titre").trim().to_string();
    let texte = court(&masquer_codes(txt(n, "texte").trim(), "(code masqué)"));
    match source.as_str() {
        "pronote" => format!("Pronote : {titre}. {texte}").trim().to_string(),
        "mail" => {
            let titre = masquer_codes(&titre, "(code masqué)");
            if !texte.is_empty() { format!("Mail important de {titre} : {texte}").trim().to_string() } else { format!("Nouveau mail important : {titre}.") }
        }
        "discord" => format!("Message Discord de {titre} : {texte}"),
        "telephone" => phrase_telephone(&txt(n, "type"), &titre, &texte),
        _ => format!("{}.", format!("{titre}. {texte}").trim_matches(|c| c == ' ' || c == '.')),
    }
}

fn vrai(v: &Value) -> bool {
    crate::partage::vrai(&Some(v.clone()))
}

pub fn a_annoncer(cfg: &Value, n: &Value) -> bool {
    let source = txt(n, "source");
    if source == "jarvis" || !vrai(&cfg[source.as_str()]) {
        return false;
    }
    if source == "telephone" && n["type"] == "appli" {
        return vrai(&cfg["telephone_applis"]); // Instagram, jeux… : seulement si demandé
    }
    true
}

/// Un tour de la boucle (toutes les 5 s) : `dernier` = id de la dernière notification vue. Renvoie les phrases dites.
pub fn tour(ctx: &Ctx, dernier: &mut Option<i64>, maintenant: &Dt) -> Vec<String> {
    let cfg = ctx.config().get("annonces").cloned().unwrap_or(Value::Null);
    let Some(r) = ctx.barre().get(&format!("/notifs?depuis={}", dernier.unwrap_or(0))).filter(|r| vrai(&r["ok"])) else {
        return Vec::new();
    };
    let Some(mut d) = *dernier else {
        *dernier = Some(r["dernier"].as_i64().unwrap_or(0)); // au démarrage : on n'annonce pas ce qui est déjà arrivé
        return Vec::new();
    };
    let nouvelles: Vec<Value> = r["notifs"].as_array().cloned().unwrap_or_default();
    for n in &nouvelles {
        d = d.max(n["id"].as_i64().unwrap_or(0));
    }
    d = d.max(r["dernier"].as_i64().unwrap_or(d));
    *dernier = Some(d);
    if !vrai(&cfg["actif"]) || dans_creneau(cfg["ne_pas_deranger"].as_str().unwrap_or(""), maintenant) || concentration_jusqua() > maintenant_s() {
        return Vec::new();
    }
    let a_dire: Vec<&Value> = nouvelles.iter().filter(|n| a_annoncer(&cfg, n)).collect();
    let mut dits = Vec::new();
    for n in a_dire.iter().take(MAX_PAR_TOUR) {
        let p = phrase(n);
        ctx.dire(&p);
        dits.push(p);
    }
    if a_dire.len() > MAX_PAR_TOUR {
        let reste = a_dire.len() - MAX_PAR_TOUR;
        let s = if reste > 1 { "s" } else { "" };
        let p = format!("Et {reste} autre{s} notification{s}.");
        ctx.dire(&p);
        dits.push(p);
    }
    dits
}

impl Module for Annonces {
    fn installer(&self, reg: &mut Registre) {
        if !reg.ctx().simulation() {
            reg.tache(|ctx| {
                let mut dernier = None;
                loop {
                    std::thread::sleep(Duration::from_secs(5));
                    tour(&ctx, &mut dernier, &Dt::maintenant());
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partage::faux;
    use jarvis_registre::{HoteMuet, Pont};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn creneaux() {
        let a = |h, m| Dt { annee: 2026, mois: 1, jour: 1, heure: h, minute: m, seconde: 0 };
        assert!(dans_creneau("22:00-07:00", &a(23, 0)));
        assert!(dans_creneau("22:00-07:00", &a(6, 59)));
        assert!(!dans_creneau("22:00-07:00", &a(7, 0)));
        assert!(!dans_creneau("22:00-07:00", &a(12, 0)));
        assert!(dans_creneau("12:00-13:00", &a(12, 30)));
        assert!(!dans_creneau("", &a(12, 30)));
        assert!(!dans_creneau("abc", &a(12, 30)));
    }

    #[test]
    fn phrases() {
        assert_eq!(phrase(&json!({"source": "pronote", "titre": "Nouvelle note", "texte": "Maths 15/20"})), "Pronote : Nouvelle note. Maths 15/20");
        assert_eq!(phrase(&json!({"source": "mail", "titre": "Prof", "texte": ""})), "Nouveau mail important : Prof.");
        assert_eq!(phrase(&json!({"source": "mail", "titre": "Prof", "texte": "code 482913"})), "Mail important de Prof : code (code masqué)");
        assert_eq!(phrase(&json!({"source": "discord", "titre": "Tom", "texte": "salut"})), "Message Discord de Tom : salut");
        assert_eq!(phrase(&json!({"source": "telephone", "type": "appel", "titre": "Maman", "texte": "Appel manqué"})), "Appel manqué de Maman.");
        assert_eq!(phrase(&json!({"source": "telephone", "type": "appel", "titre": "Maman", "texte": ""})), "Maman t'appelle sur ton téléphone.");
        assert_eq!(phrase(&json!({"source": "telephone", "type": "batterie", "titre": "", "texte": "Il reste 15 %"})), "Ton téléphone n'a plus que 15 % de batterie.");
        assert_eq!(phrase(&json!({"source": "telephone", "type": "appli", "titre": "WhatsApp — Tom", "texte": "yo"})), "WhatsApp sur ton téléphone, de Tom : yo");
        assert_eq!(phrase(&json!({"source": "telephone", "type": "sms", "titre": "Tom", "texte": "yo"})), "SMS de Tom : yo");
        assert_eq!(phrase(&json!({"source": "minuteur", "titre": "Minuteur", "texte": "terminé"})), "Minuteur. terminé.");
        assert_eq!(phrase(&json!({"source": "x", "titre": "Seul", "texte": ""})), "Seul.");
    }

    #[test]
    fn tri_et_boucle() {
        let cfg = json!({"actif": true, "pronote": true, "discord": true, "telephone": true, "telephone_applis": false, "ne_pas_deranger": ""});
        assert!(!a_annoncer(&cfg, &json!({"source": "jarvis"})));
        assert!(!a_annoncer(&cfg, &json!({"source": "mail"})));
        assert!(!a_annoncer(&cfg, &json!({"source": "telephone", "type": "appli"})));
        assert!(a_annoncer(&cfg, &json!({"source": "telephone", "type": "sms"})));
        let notifs = Arc::new(std::sync::Mutex::new(json!({"ok": true, "dernier": 5, "notifs": []})));
        let n2 = notifs.clone();
        let journal = faux::demarrer(47835, move |_m, _c, _b| n2.lock().unwrap().clone());
        let hote = Arc::new(HoteMuet::default());
        let dossier = std::env::temp_dir().join("jarvis-web-annonces");
        let ctx = Ctx::nouveau(json!({"givre": {"url": "http://127.0.0.1:47835"}, "annonces": cfg}), dossier.clone(), dossier, hote.clone(), Arc::new(Pont::new()));
        let mut dernier = None;
        let maintenant = Dt::maintenant();
        assert!(tour(&ctx, &mut dernier, &maintenant).is_empty());
        assert_eq!(dernier, Some(5));
        *notifs.lock().unwrap() = json!({"ok": true, "dernier": 10, "notifs": [
            {"id": 6, "source": "discord", "titre": "Tom", "texte": "a"}, {"id": 7, "source": "discord", "titre": "Tom", "texte": "b"},
            {"id": 8, "source": "discord", "titre": "Tom", "texte": "c"}, {"id": 9, "source": "discord", "titre": "Tom", "texte": "d"},
            {"id": 10, "source": "discord", "titre": "Léa", "texte": "e"}, {"id": 11, "source": "jarvis", "titre": "x", "texte": "y"}]});
        let dits = tour(&ctx, &mut dernier, &maintenant);
        assert_eq!(dits.len(), 4);
        assert_eq!(dits[3], "Et 2 autres notifications.");
        assert_eq!(dernier, Some(11));
        assert!(journal.lock().unwrap().iter().any(|(_, c, _)| c == "/notifs?depuis=5"));
        // concentration : plus d'annonce
        crate::partage::definir_concentration_jusqua(maintenant_s() + 60.0);
        *notifs.lock().unwrap() = json!({"ok": true, "dernier": 12, "notifs": [{"id": 12, "source": "discord", "titre": "Tom", "texte": "f"}]});
        assert!(tour(&ctx, &mut dernier, &maintenant).is_empty());
        assert_eq!(dernier, Some(12));
        crate::partage::definir_concentration_jusqua(0.0);
    }
}
