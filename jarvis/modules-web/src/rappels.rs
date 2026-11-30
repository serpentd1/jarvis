//! Rappels : « rappelle-moi dans 20 minutes de sortir le chien », « rappelle-moi demain à 18 h d'appeler mamie ».
//! (modules/rappels.py ; fichier d'état : %APPDATA%\Jarvis\donnees\rappels.json)

use crate::horloge::{Dt, debut, strptime};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, duree_en_secondes};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;

pub struct Rappels;

const REPETITIONS: [&str; 3] = ["", "jour", "semaine"];

fn pas_secondes(repetition: &str) -> Option<i64> {
    match repetition {
        "jour" => Some(86400),
        "semaine" => Some(7 * 86400),
        _ => None,
    }
}

/// « 2026-11-16 18:00 » -> Dt (ou None).
pub fn lire_date(texte: &str) -> Option<Dt> {
    let t = texte.trim();
    for (f, avec_s) in [("Y-m-d H:M", false), ("Y-m-dTH:M", false), ("Y-m-d H:M:S", true), ("Y-m-dTH:M:S", true)] {
        if let Some(d) = strptime(&debut(t, if avec_s { 19 } else { 16 }), f) {
            return Some(d);
        }
    }
    None
}

pub fn dire_quand(d: &Dt, maintenant: &Dt) -> String {
    let jour = if d.memes_jour(maintenant) {
        "aujourd'hui".to_string()
    } else if d.memes_jour(&maintenant.ajouter(86400)) {
        "demain".to_string()
    } else {
        format!("le {}/{}", d.jour, d.mois)
    };
    format!("{jour} à {}h{:02}", d.heure, d.minute)
}

fn texte_de(v: &Value, cle: &str) -> String {
    v[cle].as_str().unwrap_or("").to_string()
}

fn vrai(v: &Value) -> bool {
    crate::partage::vrai(&Some(v.clone()))
}

fn ajouter(ctx: &Ctx, texte: &str, quand: &Dt, repetition: &str) {
    ctx.stockage("rappels", json!([])).avec(|d| {
        if let Some(l) = d.as_array_mut() {
            l.push(json!({"id": nouvel_id(), "texte": texte.trim().trim_end_matches('.'), "quand": quand.format_minute(),
                "repetition": if REPETITIONS.contains(&repetition) { repetition } else { "" }, "fait": false}));
        }
    });
}

/// `uuid.uuid4().hex[:8]`
pub fn nouvel_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut x = t ^ (N.fetch_add(1, Ordering::SeqCst).wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ ((std::process::id() as u64) << 32);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    format!("{:08x}", (x & 0xffff_ffff) as u32)
}

fn ajouter_rappel(ctx: &Ctx, texte: &str, date_heure: &str, dans_minutes: f64, repetition: &str) -> Resultat {
    let maintenant = Dt::maintenant();
    let mut quand = if date_heure.is_empty() { None } else { lire_date(date_heure) };
    if quand.is_none() && dans_minutes != 0.0 {
        quand = Some(maintenant.ajouter((dans_minutes * 60.0) as i64));
    }
    let Some(quand) = quand else {
        return Resultat::echec("Pour quand ? Dis-moi l'heure ou dans combien de temps.");
    };
    if quand < maintenant.ajouter(-60) {
        return Resultat::echec("Cette heure est déjà passée.");
    }
    ajouter(ctx, texte, &quand, repetition);
    Resultat::dire(format!("Je te le rappellerai {} : {texte}.", dire_quand(&quand, &maintenant)))
}

/// Un tour de la boucle de fond : dit et notifie les rappels échus. Renvoie les textes annoncés.
pub fn tour(ctx: &Ctx, maintenant: &Dt) -> Vec<String> {
    let mut dits = Vec::new();
    ctx.stockage("rappels", json!([])).avec(|d| {
        let Some(l) = d.as_array_mut() else { return };
        for r in l.iter_mut() {
            let q = lire_date(&texte_de(r, "quand"));
            let Some(q) = q.filter(|q| !vrai(&r["fait"]) && *q <= *maintenant) else { continue };
            let texte = texte_de(r, "texte");
            ctx.dire(&format!("Rappel : {texte}"));
            ctx.barre().notif("Rappel", &texte, "jarvis");
            dits.push(texte);
            match pas_secondes(&texte_de(r, "repetition")) {
                Some(pas) => {
                    let mut q = q;
                    while q <= *maintenant {
                        q = q.ajouter(pas);
                    }
                    r["quand"] = json!(q.format_minute());
                }
                None => r["fait"] = json!(true),
            }
        }
    });
    dits
}

fn trie(d: &Value) -> Vec<Value> {
    let mut l: Vec<Value> = d.as_array().cloned().unwrap_or_default();
    l.sort_by(|a, b| (vrai(&a["fait"]), texte_de(a, "quand")).cmp(&(vrai(&b["fait"]), texte_de(b, "quand"))));
    l
}

fn api(ctx: &Ctx, methode: &str, p: &Value) -> Value {
    ctx.stockage("rappels", json!([])).avec(|d| {
        if methode == "POST" && d.is_array() {
            let l = d.as_array_mut().unwrap();
            match p["action"].as_str().unwrap_or("") {
                "ajouter" if vrai(&p["texte"]) && lire_date(p["quand"].as_str().unwrap_or("")).is_some() => {
                    let rep = p["repetition"].as_str().unwrap_or("");
                    l.push(json!({"id": nouvel_id(), "texte": p["texte"].as_str().unwrap_or("").trim(),
                        "quand": debut(p["quand"].as_str().unwrap_or(""), 16).replace('T', " "),
                        "repetition": if REPETITIONS.contains(&rep) { rep } else { "" }, "fait": false}));
                }
                "supprimer" => l.retain(|r| r["id"] != p["id"]),
                "nettoyer" => l.retain(|r| !vrai(&r["fait"])),
                _ => {}
            }
        }
        json!({"ok": true, "rappels": trie(d)})
    })
}

impl Module for Rappels {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let c = ctx.clone();
        reg.api("rappels", move |methode, p| Ok(api(&c, methode, &p)));
        let c = ctx.clone();
        reg.contexte(move |_q| {
            let d = c.stockage("rappels", json!([])).lire();
            let mut futurs: Vec<Value> = d.as_array().cloned().unwrap_or_default().into_iter().filter(|r| !vrai(&r["fait"])).collect();
            futurs.sort_by_key(|r| texte_de(r, "quand"));
            futurs.truncate(6);
            if futurs.is_empty() {
                return String::new();
            }
            format!("RAPPELS PRÉVUS : {}.", futurs.iter().map(|r| format!("{} {}", texte_de(r, "quand"), texte_de(r, "texte"))).collect::<Vec<_>>().join(" ; "))
        });
        if !ctx.simulation() {
            reg.tache(|ctx| loop {
                std::thread::sleep(Duration::from_secs(15));
                tour(&ctx, &Dt::maintenant());
            });
        }
        let c = ctx.clone();
        reg.outil(
            "ajouter_rappel",
            "Crée un rappel : Jarvis le dira à voix haute au bon moment.",
            vec![
                ("texte", Param::texte("ce qu'il faut rappeler")),
                ("date_heure", Param::texte("date et heure au format AAAA-MM-JJ HH:MM (utilise la date du jour donnée plus haut)")),
                ("dans_minutes", Param::schema(json!({"type": "number", "description": "ou bien : dans combien de minutes"}))),
                ("repetition", Param::schema(json!({"type": "string", "enum": ["", "jour", "semaine"]}))),
            ],
            &["texte"],
            move |a| {
                ajouter_rappel(&c, &a.texte("texte").unwrap_or_default(), &a.texte("date_heure").unwrap_or_default(), a.nombre("dans_minutes").unwrap_or(0.0), &a.texte("repetition").unwrap_or_default())
            },
        );
        reg.regle(r"^rappelle(?: moi)? dans (?P<d>.+?(?:minutes?|heures?|secondes?|h|min)) (?:de |d'|qu|que )", 19, |m, texte| {
            static SEP: OnceLock<Regex> = OnceLock::new();
            let d = m.name("d")?.as_str();
            let dernier = d.split_whitespace().last()?;
            let secondes = duree_en_secondes(d).filter(|s| *s != 0)?;
            let reste = texte.split_once(dernier).map(|(_, r)| r).unwrap_or(texte);
            let sep = SEP.get_or_init(|| Regex::new(r"\b(?:de|d'|qu'|que)\s*").unwrap());
            let coupe = sep.find(reste)?;
            let quoi = reste[coupe.end()..].trim();
            if quoi.is_empty() {
                return None;
            }
            Some(vec![appel("ajouter_rappel", json!({"texte": quoi.trim_matches(|c| " .!?".contains(c)), "dans_minutes": secondes as f64 / 60.0}))])
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{HoteMuet, Pont};
    use std::sync::Arc;

    fn banc(nom: &str) -> (Registre, Ctx, Arc<HoteMuet>) {
        let dossier = std::env::temp_dir().join(format!("jarvis-web-rappels-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dossier);
        let hote = Arc::new(HoteMuet::default());
        let ctx = Ctx::nouveau(json!({"givre": {"url": "http://127.0.0.1:47836"}}), dossier.clone(), dossier, hote.clone(), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx.clone());
        Rappels.installer(&mut reg);
        (reg, ctx, hote)
    }

    #[test]
    fn dates() {
        assert_eq!(lire_date("2026-11-16 18:00").unwrap().heure, 18);
        assert_eq!(lire_date("2026-11-16T18:00:30").unwrap().minute, 0);
        assert!(lire_date("demain").is_none());
        let m = Dt { annee: 2026, mois: 11, jour: 28, heure: 9, minute: 0, seconde: 0 };
        assert_eq!(dire_quand(&m.ajouter(3600), &m), "aujourd'hui à 10h00");
        assert_eq!(dire_quand(&m.ajouter(86400), &m), "demain à 9h00");
        assert_eq!(dire_quand(&m.ajouter(86400 * 5), &m), "le 3/12 à 9h00");
    }

    #[test]
    fn ajout_contexte_api_et_boucle() {
        let (reg, ctx, hote) = banc("a");
        let r = reg.executer("ajouter_rappel", json!({"texte": "sortir le chien.", "dans_minutes": 20}));
        assert!(r.dire.starts_with("Je te le rappellerai ") && r.dire.ends_with(" : sortir le chien.."), "{}", r.dire);
        assert!(!reg.executer("ajouter_rappel", json!({"texte": "x"})).ok);
        assert_eq!(reg.executer("ajouter_rappel", json!({"texte": "x", "date_heure": "2001-01-01 10:00"})).dire, "Cette heure est déjà passée.");
        assert!(reg.contexte_texte("").starts_with("RAPPELS PRÉVUS : "));
        let fichier = std::fs::read_to_string(ctx.dossier_donnees().join("donnees").join("rappels.json")).unwrap();
        assert!(fichier.contains("\"texte\": \"sortir le chien\"") && fichier.contains("\"fait\": false"));
        // l'API
        let l = reg.appeler_api("rappels", "POST", json!({"action": "ajouter", "texte": " lire ", "quand": "2030-01-02T08:30", "repetition": "jour"})).unwrap().unwrap();
        assert_eq!(l["rappels"].as_array().unwrap().len(), 2);
        assert_eq!(l["rappels"][1]["quand"], "2030-01-02 08:30");
        // la boucle : rien d'échu maintenant, puis dans 3 jours le rappel répétitif est repoussé et l'autre est « fait »
        assert!(tour(&ctx, &Dt::maintenant()).is_empty());
        let plus_tard = Dt::maintenant().ajouter(86400 * 3650);
        assert_eq!(tour(&ctx, &plus_tard).len(), 2);
        assert_eq!(hote.dit.lock().unwrap().len(), 2);
        let l = reg.appeler_api("rappels", "GET", json!({})).unwrap().unwrap();
        let rep = l["rappels"].as_array().unwrap().iter().find(|r| r["repetition"] == "jour").unwrap();
        assert_eq!(rep["fait"], false);
        assert!(rep["quand"].as_str().unwrap() > plus_tard.format_minute().as_str());
        let l = reg.appeler_api("rappels", "POST", json!({"action": "nettoyer"})).unwrap().unwrap();
        assert_eq!(l["rappels"].as_array().unwrap().len(), 1);
        let id = l["rappels"][0]["id"].clone();
        let l = reg.appeler_api("rappels", "POST", json!({"action": "supprimer", "id": id})).unwrap().unwrap();
        assert!(l["rappels"].as_array().unwrap().is_empty());
    }

    #[test]
    fn regle_dans() {
        let (reg, _, _) = banc("b");
        assert_eq!(reg.avant("Rappelle-moi dans 20 minutes de sortir le chien").json(), json!({"appels": [["ajouter_rappel", {"texte": "sortir le chien", "dans_minutes": 20.0}]]}));
        assert_eq!(reg.avant("rappelle moi dans 1 heure que le four est allumé !").json(), json!({"appels": [["ajouter_rappel", {"texte": "le four est allumé", "dans_minutes": 60.0}]]}));
        assert_eq!(reg.avant("rappelle moi demain d'appeler mamie").json(), json!({}));
    }
}
