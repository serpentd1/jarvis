//! `modules/routines.py` : une phrase (ou une heure) déclenche plusieurs commandes à la suite. Même fichier que le
//! Python (donnees\routines.json). Chaque étape est posée à Jarvis comme une question (POST /demander de l'hôte,
//! source « routine »), comme `ctx.cerveau.repondre(etape, "routine")`.

use crate::util::{self, py_str, uuid8, vrai};
use jarvis_registre::temps::maintenant;
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, normaliser};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

fn exemples() -> Value {
    let etapes_matin = ["Quelle heure est-il ?", "Quel temps fait-il aujourd'hui ?", "Quels cours j'ai aujourd'hui ?", "Qu'est-ce que j'ai à faire ?"];
    let etapes_devoirs = ["Mets la vidéo en pause", "Quels devoirs j'ai pour demain ?", "Lance un minuteur de 25 minutes pour les devoirs"];
    json!([
        {"nom": "Routine du matin", "declencheur": "bonjour", "heure": "", "active": true, "etapes": etapes_matin, "id": uuid8()},
        {"nom": "Mode devoirs", "declencheur": "mode devoirs", "heure": "", "active": true, "etapes": etapes_devoirs, "id": uuid8()},
    ])
}

/// Pose une étape à Jarvis et rend sa réponse ; None si le cerveau ne répond pas encore.
fn demander(ctx: &Ctx, texte: &str) -> Option<String> {
    let (code, v) = util::hote(ctx, "POST", "/demander", Some(&json!({"texte": texte, "source": "routine"})), Duration::from_secs(420))?;
    (code == 200).then(|| v.get("reponse").map(py_str).unwrap_or_default())
}

/// `executer(routine)` : les réponses de chaque étape, mises bout à bout.
pub fn executer(ctx: &Ctx, routine: &Value) -> String {
    let mut reponses = Vec::new();
    for etape in routine.get("etapes").and_then(Value::as_array).into_iter().flatten() {
        let etape = py_str(etape);
        if !etape.trim().is_empty() {
            match demander(ctx, &etape) {
                Some(r) => reponses.push(r),
                None => return "Je démarre encore.".to_string(),
            }
        }
    }
    if reponses.is_empty() { "Cette routine est vide.".into() } else { reponses.join(" ") }
}

/// Les routines actives dont c'est l'heure (« HH:MM »), pas encore lancées cette minute.
pub fn prevues(d: &Value, hhmm: &str) -> Vec<Value> {
    d.as_array().into_iter().flatten().filter(|r| r.get("active").is_some_and(vrai) && r.get("heure").and_then(Value::as_str) == Some(hhmm)).cloned().collect()
}

pub struct Routines;

impl Module for Routines {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let base = ctx.stockage("routines", exemples());

        let (b, c) = (base.clone(), ctx.clone());
        reg.api("routines", move |methode, p| {
            Ok(b.avec(|d| {
                if methode == "POST" {
                    let a = p.get("action").and_then(Value::as_str).unwrap_or("");
                    let id = p.get("id").cloned().unwrap_or(Value::Null);
                    if a == "enregistrer" && util::texte_vrai(&p, "nom").is_some() {
                        let i = match d.as_array().unwrap().iter().position(|r| r["id"] == id) {
                            Some(i) => i,
                            None => {
                                d.as_array_mut().unwrap().push(json!({"id": uuid8()}));
                                d.as_array().unwrap().len() - 1
                            }
                        };
                        let etapes: Vec<Value> = p.get("etapes").and_then(Value::as_array).into_iter().flatten().map(py_str).map(|e| e.trim().to_string()).filter(|e| !e.is_empty()).map(Value::from).collect();
                        let r = &mut d[i];
                        r["nom"] = json!(py_str(&p["nom"]).trim());
                        r["declencheur"] = json!(p.get("declencheur").map(py_str).unwrap_or_default().trim());
                        r["etapes"] = Value::Array(etapes);
                        r["heure"] = json!(util::tronquer(&p.get("heure").map(py_str).unwrap_or_default(), 5));
                        r["active"] = json!(p.get("active").is_none_or(vrai));
                    } else if a == "supprimer" {
                        d.as_array_mut().unwrap().retain(|r| r["id"] != id);
                    } else if a == "lancer" {
                        if let Some(r) = d.as_array().unwrap().iter().find(|r| r["id"] == id).cloned() {
                            let c = c.clone();
                            std::thread::spawn(move || {
                                let phrase = executer(&c, &r);
                                c.dire(&phrase);
                            });
                        }
                    }
                }
                json!({"ok": true, "routines": d})
            }))
        });

        if !ctx.simulation() {
            let b = base.clone();
            reg.tache(move |c| {
                let mut deja: HashSet<(String, String)> = HashSet::new();
                loop {
                    std::thread::sleep(Duration::from_secs(20));
                    let m = maintenant();
                    let cle_jour = format!("{:04}-{:02}-{:02} {:02}:{:02}", m.annee, m.mois, m.jour, m.heure, m.minute);
                    let hhmm = format!("{:02}:{:02}", m.heure, m.minute);
                    let prevues = b.avec(|d| prevues(d, &hhmm));
                    for r in prevues {
                        if !deja.insert((py_str(&r["id"]), cle_jour.clone())) {
                            continue;
                        }
                        let c = c.clone();
                        std::thread::spawn(move || {
                            let phrase = executer(&c, &r);
                            c.dire(&phrase);
                        });
                    }
                }
            });
        }

        let (b, c) = (base.clone(), ctx.clone());
        reg.outil("lancer_routine", "Lance une routine (plusieurs commandes à la suite).", vec![("nom", Param::texte("nom de la routine"))], &["nom"], move |a| {
            let nom = a.texte("nom").unwrap_or_default();
            let n = normaliser(&nom);
            let trouvee = b.avec(|d| {
                let l = d.as_array().unwrap();
                l.iter()
                    .find(|r| n == normaliser(&py_str(&r["nom"])) || n == normaliser(&py_str(&r["declencheur"])))
                    .or_else(|| l.iter().find(|r| normaliser(&py_str(&r["nom"])).contains(&n) || n.contains(&normaliser(&py_str(&r["nom"])))))
                    .cloned()
            });
            match trouvee {
                None => Resultat::echec(format!("Je ne connais pas la routine « {nom} ».")),
                Some(r) => Resultat::dire(executer(&c, &r)),
            }
        });

        let b: Arc<_> = base.clone();
        reg.regle(r".", 8, move |_m, texte| {
            let n = normaliser(texte);
            let r = b.avec(|d| {
                d.as_array().unwrap().iter().find(|r| r.get("active").is_some_and(vrai) && r.get("declencheur").is_some_and(vrai) && normaliser(&py_str(&r["declencheur"])) == n).cloned()
            });
            r.map(|r| vec![appel("lancer_routine", json!({"nom": r["nom"]}))])
        });
        reg.regle(r"^(?:lance|demarre|active|fais)(?: moi)? (?:la |ma )?routine (?P<nom>.+)$", 9, |m, _| Some(vec![appel("lancer_routine", json!({"nom": &m["nom"]}))]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp_cfg;
    use jarvis_registre::Avant;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Faux hote : repond « reponse N » a chaque POST /demander et garde les textes recus.
    fn faux_hote(port: u16, n: usize) -> std::thread::JoinHandle<Vec<String>> {
        let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut vus = Vec::new();
            for i in 0..n {
                let (mut s, _) = l.accept().unwrap();
                let mut t = [0u8; 4096];
                let k = s.read(&mut t).unwrap();
                vus.push(String::from_utf8_lossy(&t[..k]).to_string());
                let corps = format!(r#"{{"ok":true,"reponse":"reponse {}"}}"#, i + 1);
                let _ = write!(s, "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{}", corps.len(), corps);
            }
            vus
        })
    }

    #[test]
    fn exemples_regles_et_execution() {
        let (ctx, d, _) = ctx_tmp_cfg("routines", json!({"serveur": {"port": 47845}}));
        let mut reg = Registre::new(ctx);
        Routines.installer(&mut reg);
        // sans hote : « Je démarre encore. »
        assert_eq!(reg.executer("lancer_routine", json!({"nom": "bonjour"})).dire, "Je démarre encore.");
        assert_eq!(reg.executer("lancer_routine", json!({"nom": "inconnue"})).dire, "Je ne connais pas la routine « inconnue ».");
        // la phrase declencheur est une regle de priorite 8
        let Avant::Appels { appels, priorite } = reg.avant("Bonjour !") else { panic!() };
        assert_eq!((appels[0].0.as_str(), appels[0].1.clone(), priorite), ("lancer_routine", json!({"nom": "Routine du matin"}), 8));
        let Avant::Appels { appels, priorite } = reg.avant("lance la routine mode devoirs") else { panic!() };
        assert_eq!((appels[0].1.clone(), priorite), (json!({"nom": "mode devoirs"}), 9));
        assert_eq!(reg.avant("autre chose"), Avant::Rien);
        // execution : une question par etape, reponses mises bout a bout
        let h = faux_hote(47845, 3);
        let r = reg.executer("lancer_routine", json!({"nom": "Devoirs"}));
        assert_eq!(r.dire, "reponse 1 reponse 2 reponse 3");
        let vus = h.join().unwrap();
        assert!(vus[0].starts_with("POST /demander") && vus[0].contains("Mets la vidéo en pause") && vus[0].contains(r#""source":"routine""#));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn api_et_horaire() {
        let (ctx, d, _) = ctx_tmp_cfg("routines2", json!({}));
        let mut reg = Registre::new(ctx);
        Routines.installer(&mut reg);
        let r = reg.appeler_api("routines", "GET", json!({})).unwrap().unwrap();
        assert_eq!(r["routines"].as_array().unwrap().len(), 2);
        assert_eq!(r["routines"][0]["id"].as_str().unwrap().len(), 8);
        let r = reg.appeler_api("routines", "POST", json!({"action": "enregistrer", "nom": " Soir ", "declencheur": "bonne nuit", "etapes": ["éteins", " ", "dors"], "heure": "22:30:00", "active": 0})).unwrap().unwrap();
        let nouvelle = &r["routines"][2];
        assert_eq!(nouvelle["nom"], "Soir");
        assert_eq!(nouvelle["etapes"], json!(["éteins", "dors"]));
        assert_eq!((nouvelle["heure"].clone(), nouvelle["active"].clone()), (json!("22:30"), json!(false)));
        assert_eq!(nouvelle.as_object().unwrap().keys().collect::<Vec<_>>(), ["id", "nom", "declencheur", "etapes", "heure", "active"]);
        assert!(prevues(&r["routines"], "22:30").is_empty(), "inactive");
        let id = nouvelle["id"].clone();
        let r = reg.appeler_api("routines", "POST", json!({"action": "enregistrer", "id": id, "nom": "Soir", "heure": "22:30"})).unwrap().unwrap();
        assert_eq!(r["routines"][2]["active"], true);
        assert_eq!(prevues(&r["routines"], "22:30").len(), 1);
        let r = reg.appeler_api("routines", "POST", json!({"action": "supprimer", "id": id})).unwrap().unwrap();
        assert_eq!(r["routines"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(d);
    }
}
