//! `modules/habitudes.py` : « j'ai fait mes 20 pompes », « crée l'habitude lire 10 pages », « où j'en suis de mes
//! habitudes ? ». Même fichier que le Python (donnees\habitudes.json).

use crate::util::{self, aujourdhui, capitalize, iso_depuis_jours, py_str, texte_vrai, uuid8};
use jarvis_registre::{Module, Param, Registre, Resultat, appel, normaliser};
use serde_json::{Value, json};
use std::collections::HashSet;

/// `serie` : nombre de jours d'affilée (jusqu'à aujourd'hui, ou hier si pas encore fait aujourd'hui).
pub fn serie(jours: &Value, aujourdhui: i64) -> i64 {
    let faits: HashSet<i64> = jours.as_array().into_iter().flatten().filter_map(|j| j.as_str()).filter_map(util::jours_depuis_iso).collect();
    let mut j = if faits.contains(&aujourdhui) { aujourdhui } else { aujourdhui - 1 };
    let mut n = 0;
    while faits.contains(&j) {
        n += 1;
        j -= 1;
    }
    n
}

fn contient(jours: &Value, jour: &str) -> bool {
    jours.as_array().into_iter().flatten().any(|j| j.as_str() == Some(jour))
}

/// `trouver` : l'indice de l'habitude (nom égal, sinon l'un contient l'autre).
fn trouver(d: &Value, nom: &str) -> Option<usize> {
    let n = normaliser(nom);
    let noms: Vec<String> = d.as_array().into_iter().flatten().map(|h| normaliser(&py_str(&h["nom"]))).collect();
    noms.iter().position(|x| *x == n).or_else(|| noms.iter().position(|x| x.contains(&n) || n.contains(x.as_str())))
}

fn nouvelle(nom: &str) -> Value {
    json!({"id": uuid8(), "nom": nom, "jours": []})
}

pub struct Habitudes;

impl Module for Habitudes {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let base = ctx.stockage("habitudes", json!([]));

        let b = base.clone();
        reg.api("habitudes", move |methode, p| {
            Ok(b.avec(|d| {
                if methode == "POST" {
                    let a = p.get("action").and_then(Value::as_str).unwrap_or("").to_string();
                    if a == "ajouter" {
                        if let Some(nom) = texte_vrai(&p, "nom") {
                            if trouver(d, &nom).is_none() {
                                d.as_array_mut().unwrap().push(nouvelle(nom.trim()));
                            }
                        }
                    }
                    let id = p.get("id").cloned().unwrap_or(Value::Null);
                    if let Some(i) = d.as_array().unwrap().iter().position(|h| h["id"] == id) {
                        let jour = texte_vrai(&p, "date").unwrap_or_else(|| iso_depuis_jours(aujourdhui()));
                        if a == "cocher" {
                            let jours = d[i]["jours"].as_array_mut().unwrap();
                            match jours.iter().position(|j| j.as_str() == Some(jour.as_str())) {
                                Some(k) => {
                                    jours.remove(k);
                                }
                                None => jours.push(json!(jour)),
                            }
                        } else if a == "supprimer" {
                            d.as_array_mut().unwrap().remove(i);
                        }
                    }
                }
                let auj = aujourdhui();
                let jour = iso_depuis_jours(auj);
                let liste: Vec<Value> = d
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| {
                        let mut h = h.clone();
                        h["serie"] = json!(serie(&h["jours"], auj));
                        h["aujourdhui"] = json!(contient(&h["jours"], &jour));
                        h
                    })
                    .collect();
                json!({"ok": true, "habitudes": liste})
            }))
        });

        let b = base.clone();
        reg.contexte(move |_| {
            let d = b.lire();
            let h = d.as_array().cloned().unwrap_or_default();
            if h.is_empty() {
                return String::new();
            }
            let (auj, jour) = (aujourdhui(), iso_depuis_jours(aujourdhui()));
            let morceaux: Vec<String> = h
                .iter()
                .map(|h| format!("{} (série {} j, aujourd'hui : {})", py_str(&h["nom"]), serie(&h["jours"], auj), if contient(&h["jours"], &jour) { "fait" } else { "pas encore" }))
                .collect();
            format!("HABITUDES : {}", morceaux.join(" ; "))
        });

        let b = base.clone();
        reg.outil(
            "cocher_habitude",
            "Note qu'une habitude a été faite aujourd'hui (la crée si besoin).",
            vec![("nom", Param::texte("l'habitude (ex : pompes, lecture, réviser)"))],
            &["nom"],
            move |a| {
                let nom = a.texte("nom").unwrap_or_default();
                let (nom_h, s) = b.avec(|d| {
                    let i = trouver(d, &nom).unwrap_or_else(|| {
                        d.as_array_mut().unwrap().push(nouvelle(&capitalize(nom.trim())));
                        d.as_array().unwrap().len() - 1
                    });
                    let (auj, jour) = (aujourdhui(), iso_depuis_jours(aujourdhui()));
                    if !contient(&d[i]["jours"], &jour) {
                        d[i]["jours"].as_array_mut().unwrap().push(json!(jour));
                    }
                    (py_str(&d[i]["nom"]), serie(&d[i]["jours"], auj))
                });
                Resultat::dire(format!("Bien joué pour « {nom_h} » ! Ça fait {s} jour{} d'affilée.", if s > 1 { "s" } else { "" }))
            },
        );
        let b = base.clone();
        reg.outil("creer_habitude", "Crée une nouvelle habitude à suivre chaque jour.", vec![("nom", Param::texte("l'habitude"))], &["nom"], move |a| {
            let nom = a.texte("nom").unwrap_or_default();
            b.avec(|d| {
                if trouver(d, &nom).is_none() {
                    d.as_array_mut().unwrap().push(nouvelle(&capitalize(nom.trim())));
                }
            });
            Resultat::dire(format!("Nouvelle habitude : {nom}. Dis-moi quand tu l'as faite."))
        });
        let b = base.clone();
        reg.outil("etat_habitudes", "Dit où en sont les habitudes du jour.", vec![], &[], move |_| {
            let d = b.avec(|d| d.clone());
            let h = d.as_array().cloned().unwrap_or_default();
            if h.is_empty() {
                return Resultat::dire("Tu n'as pas encore d'habitude. Dis par exemple : crée l'habitude lire 10 pages.");
            }
            let jour = iso_depuis_jours(aujourdhui());
            let faites: Vec<String> = h.iter().filter(|h| contient(&h["jours"], &jour)).map(|h| py_str(&h["nom"])).collect();
            let restent: Vec<String> = h.iter().filter(|h| !contient(&h["jours"], &jour)).map(|h| py_str(&h["nom"])).collect();
            let texte = if faites.is_empty() { String::new() } else { format!("Aujourd'hui tu as fait : {}. ", faites.join(", ")) };
            Resultat::dire(texte + &if restent.is_empty() { "Tout est fait, bravo !".to_string() } else { format!("Il te reste : {}.", restent.join(", ")) })
        });
        reg.regle(r"\b(mes habitudes|ou j'en suis de mes habitudes|ou j en suis de mes habitudes)\b", 30, |_, _| Some(vec![appel("etat_habitudes", json!({}))]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn la_serie() {
        let j = |s: &str| util::jours_depuis_iso(s).unwrap();
        let jours = json!(["2026-11-25", "2026-11-26", "2026-11-27"]);
        assert_eq!(serie(&jours, j("2026-11-27")), 3);
        assert_eq!(serie(&jours, j("2026-11-28")), 3, "pas encore fait aujourd'hui : on compte jusqu'à hier");
        assert_eq!(serie(&jours, j("2026-11-29")), 0);
        assert_eq!(serie(&json!(["2026-11-25", "2026-11-27"]), j("2026-11-27")), 1);
        assert_eq!(serie(&json!([]), j("2026-11-27")), 0);
    }

    #[test]
    fn outils_et_api() {
        let (ctx, d, _) = ctx_tmp("habitudes");
        let mut reg = Registre::new(ctx);
        Habitudes.installer(&mut reg);
        assert_eq!(reg.executer("etat_habitudes", json!({})).dire, "Tu n'as pas encore d'habitude. Dis par exemple : crée l'habitude lire 10 pages.");
        assert_eq!(reg.contexte_texte(""), "");
        assert_eq!(reg.executer("creer_habitude", json!({"nom": "LIRE 10 pages"})).dire, "Nouvelle habitude : LIRE 10 pages. Dis-moi quand tu l'as faite.");
        assert_eq!(reg.executer("cocher_habitude", json!({"nom": "lire"})).dire, "Bien joué pour « Lire 10 pages » ! Ça fait 1 jour d'affilée.");
        assert_eq!(reg.executer("cocher_habitude", json!({"nom": "pompes"})).dire, "Bien joué pour « Pompes » ! Ça fait 1 jour d'affilée.");
        assert_eq!(reg.executer("etat_habitudes", json!({})).dire, "Aujourd'hui tu as fait : Lire 10 pages, Pompes. Tout est fait, bravo !");
        assert!(reg.contexte_texte("").starts_with("HABITUDES : Lire 10 pages (série 1 j, aujourd'hui : fait) ; Pompes"));
        let r = reg.appeler_api("habitudes", "POST", json!({"action": "ajouter", "nom": "méditer"})).unwrap().unwrap();
        assert_eq!(r["habitudes"].as_array().unwrap().len(), 3);
        let id = r["habitudes"][2]["id"].clone();
        assert_eq!(r["habitudes"][2], json!({"id": id, "nom": "méditer", "jours": [], "serie": 0, "aujourdhui": false}));
        let r = reg.appeler_api("habitudes", "POST", json!({"action": "cocher", "id": id, "date": "2026-01-02"})).unwrap().unwrap();
        assert_eq!(r["habitudes"][2]["jours"], json!(["2026-01-02"]));
        let r = reg.appeler_api("habitudes", "POST", json!({"action": "cocher", "id": id, "date": "2026-01-02"})).unwrap().unwrap();
        assert_eq!(r["habitudes"][2]["jours"], json!([]));
        let r = reg.appeler_api("habitudes", "POST", json!({"action": "supprimer", "id": id})).unwrap().unwrap();
        assert_eq!(r["habitudes"].as_array().unwrap().len(), 2);
        assert!(matches!(reg.avant("où j'en suis de mes habitudes"), Avant::Appels { priorite: 30, .. }));
        assert!(d.join("appdata/donnees/habitudes.json").is_file());
        let _ = std::fs::remove_dir_all(d);
    }
}
