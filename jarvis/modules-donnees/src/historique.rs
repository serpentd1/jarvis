//! `modules/historique.py` : l'historique des conversations (donnees\historique.json, les 1000 derniers échanges),
//! consultable dans la grande île. Les codes reçus par SMS ou mail sont masqués.

use crate::util::{self, date_heure, py_str, tronquer};
use jarvis_registre::{Module, Registre, Resultat, appel, masquer_codes};
use serde_json::{Value, json};

const MAX: usize = 1000;

pub struct Historique;

impl Module for Historique {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let base = ctx.stockage("historique", json!({"echanges": []}));

        if !ctx.simulation() {
            let b = base.clone();
            reg.apres_echange(move |question, reponse| {
                if question.trim().is_empty() {
                    return;
                }
                b.avec(|d| {
                    let mut e: Vec<Value> = d["echanges"].as_array().cloned().unwrap_or_default();
                    e.push(json!({
                        "date": date_heure(),
                        "question": tronquer(&masquer_codes(question, "(code masqué)"), 600),
                        "reponse": tronquer(&masquer_codes(reponse, "(code masqué)"), 1500),
                    }));
                    let debut = e.len().saturating_sub(MAX);
                    d["echanges"] = Value::Array(e.split_off(debut));
                });
            });
        }

        let b = base.clone();
        reg.api("historique", move |methode, p| {
            if methode == "POST" && p.get("action").and_then(Value::as_str) == Some("effacer") {
                b.avec(|d| d["echanges"] = json!([]));
            }
            let tous = b.lire()["echanges"].as_array().cloned().unwrap_or_default();
            let mut echanges: Vec<Value> = tous.iter().rev().cloned().collect(); // le plus récent d'abord
            let cherche = if p.is_object() { p.get("cherche").filter(|v| util::vrai(v)).map(py_str).unwrap_or_default().to_lowercase().trim().to_string() } else { String::new() };
            if !cherche.is_empty() {
                echanges.retain(|e| format!("{} {}", py_str(&e["question"]), py_str(&e["reponse"])).to_lowercase().contains(&cherche));
            }
            let total = tous.len();
            echanges.truncate(300);
            Ok(json!({"ok": true, "echanges": echanges, "total": total}))
        });

        let b = base.clone();
        reg.outil("repeter", "Redit la dernière réponse de Jarvis mot pour mot (« répète », « tu peux répéter ? »).", vec![], &[], move |_| {
            let echanges = b.lire()["echanges"].as_array().cloned().unwrap_or_default();
            let derniere = echanges.iter().rev().filter_map(|e| e.get("reponse").filter(|r| util::vrai(r)).map(py_str)).next().unwrap_or_default();
            Resultat::dire(if derniere.is_empty() { "Je n'ai encore rien dit.".to_string() } else { derniere })
        });
        reg.regle(
            r"^(?:repete|repete ca|tu peux repeter|peux tu repeter|redis(?: le| moi ca| ca)?|qu'est ce que tu as dit|t'as dit quoi|tu as dit quoi)(?: jarvis| s'il te plait| stp| svp)?$",
            19,
            |_, _| Some(vec![appel("repeter", json!({}))]),
        );
        reg.outil("ouvrir_historique", "Ouvre l'historique des conversations avec Jarvis dans la grande île.", vec![], &[], move |_| {
            if util::reponse_ok(&util::ouvrir_ile(&ctx, "historique")) {
                Resultat::dire("J'ouvre l'historique de nos conversations.")
            } else {
                Resultat::echec("Il faut que la barre de Jarvis soit lancée pour ça.")
            }
        });
        reg.regle(
            r"^(?:ouvre|affiche|montre)(?: moi)? (?:l'|l |mon |notre |ton )?historique(?: des| de nos| de mes)?(?: conversations?| discussions?| echanges?)?$",
            25,
            |_, _| Some(vec![appel("ouvrir_historique", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn note_cherche_repete_efface() {
        let (ctx, d, _) = ctx_tmp("historique");
        let mut reg = Registre::new(ctx);
        Historique.installer(&mut reg);
        assert_eq!(reg.executer("repeter", json!({})).dire, "Je n'ai encore rien dit.");
        reg.lancer_apres_echange("Mon code est 482913", "D'accord, je retiens 482913.");
        reg.lancer_apres_echange("   ", "ignoré");
        std::thread::sleep(std::time::Duration::from_millis(400));
        reg.lancer_apres_echange("Quelle heure ?", "Il est 14 heures.");
        std::thread::sleep(std::time::Duration::from_millis(400));
        let r = reg.appeler_api("historique", "GET", json!({})).unwrap().unwrap();
        assert_eq!(r["total"], 2);
        assert_eq!(r["echanges"][1]["question"], "Mon code est (code masqué)");
        assert_eq!(r["echanges"][0]["reponse"], "Il est 14 heures.");
        assert_eq!(reg.executer("repeter", json!({})).dire, "Il est 14 heures.");
        let r = reg.appeler_api("historique", "GET", json!({"cherche": "RETIENS"})).unwrap().unwrap();
        assert_eq!((r["echanges"].as_array().unwrap().len(), r["total"].clone()), (1, json!(2)));
        let r = reg.appeler_api("historique", "POST", json!({"action": "effacer"})).unwrap().unwrap();
        assert_eq!(r, json!({"ok": true, "echanges": [], "total": 0}));
        assert_eq!(reg.executer("ouvrir_historique", json!({})).dire, "Il faut que la barre de Jarvis soit lancée pour ça.");
        for (p, prio) in [("répète", 19), ("tu peux répéter ?", 19), ("ouvre l'historique", 25), ("montre moi l'historique de nos conversations", 25)] {
            assert!(matches!(reg.avant(p), Avant::Appels { priorite, .. } if priorite == prio), "{p}");
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
