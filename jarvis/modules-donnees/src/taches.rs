//! `modules/taches.py` : des listes de choses à faire. Même fichier que le Python (donnees\taches.json).

use crate::util::{capitalize, epoch, py_str, texte_vrai, uuid8, vrai};
use jarvis_registre::{Module, Param, Registre, Resultat, appel, normaliser};
use serde_json::{Value, json};

/// `trouver_liste` : l'indice de la liste (créée au besoin), la première si rien ne correspond.
fn trouver_liste(d: &mut Value, nom: &str, creer: bool) -> usize {
    let n = normaliser(nom);
    let listes = d["listes"].as_array_mut().unwrap();
    for (i, l) in listes.iter().enumerate() {
        if n.is_empty() || normaliser(l["nom"].as_str().unwrap_or("")) == n {
            return i;
        }
    }
    if creer && !nom.is_empty() {
        listes.push(json!({"nom": capitalize(nom.trim()), "taches": []}));
        return listes.len() - 1;
    }
    0
}

fn nouvelle_tache(texte: &str) -> Value {
    json!({"id": uuid8(), "texte": texte, "fait": false, "cree": epoch()})
}

/// `toutes` : (indice de liste, indice de tâche) de toutes les tâches.
fn toutes(d: &Value) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    for (i, l) in d["listes"].as_array().into_iter().flatten().enumerate() {
        for j in 0..l["taches"].as_array().map_or(0, Vec::len) {
            v.push((i, j));
        }
    }
    v
}

fn tache<'a>(d: &'a Value, (i, j): (usize, usize)) -> &'a Value {
    &d["listes"][i]["taches"][j]
}

fn restantes(d: &Value, filtre: &str) -> Vec<String> {
    let f = normaliser(filtre);
    let mut r = Vec::new();
    for l in d["listes"].as_array().into_iter().flatten() {
        if !f.is_empty() && !normaliser(l["nom"].as_str().unwrap_or("")).contains(&f) {
            continue;
        }
        for t in l["taches"].as_array().into_iter().flatten() {
            if !vrai(&t["fait"]) {
                r.push(py_str(&t["texte"]));
            }
        }
    }
    r
}

pub struct Taches;

impl Module for Taches {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let base = ctx.stockage("taches", json!({"listes": [{"nom": "À faire", "taches": []}]}));

        let b = base.clone();
        reg.api("taches", move |methode, p| {
            Ok(b.avec(|d| {
                if methode == "POST" {
                    let a = p.get("action").and_then(Value::as_str).unwrap_or("");
                    if a == "ajouter" && texte_vrai(&p, "texte").is_some() {
                        let i = trouver_liste(d, &p.get("liste").map(py_str).unwrap_or_default(), true);
                        let t = nouvelle_tache(py_str(&p["texte"]).trim());
                        d["listes"][i]["taches"].as_array_mut().unwrap().push(t);
                    } else if ["cocher", "supprimer", "renommer"].contains(&a) {
                        let id = p.get("id").cloned().unwrap_or(Value::Null);
                        if let Some((i, j)) = toutes(d).into_iter().find(|&c| tache(d, c)["id"] == id) {
                            match a {
                                "cocher" => {
                                    let t = &mut d["listes"][i]["taches"][j];
                                    t["fait"] = json!(!vrai(&t["fait"]));
                                }
                                "renommer" => {
                                    let t = &mut d["listes"][i]["taches"][j];
                                    let nouveau = p.get("texte").map_or_else(|| py_str(&t["texte"]), py_str);
                                    t["texte"] = json!(nouveau);
                                }
                                _ => {
                                    d["listes"][i]["taches"].as_array_mut().unwrap().remove(j);
                                }
                            }
                        }
                    } else if a == "nouvelle_liste" && texte_vrai(&p, "nom").is_some() {
                        trouver_liste(d, &py_str(&p["nom"]), true);
                    } else if a == "supprimer_liste" && d["listes"].as_array().map_or(0, Vec::len) > 1 {
                        let nom = p.get("nom").cloned().unwrap_or(Value::Null);
                        d["listes"].as_array_mut().unwrap().retain(|l| l["nom"] != nom);
                    }
                }
                json!({"ok": true, "listes": d["listes"]})
            }))
        });

        let b = base.clone();
        reg.contexte(move |_| {
            let d = b.lire();
            let mut r = Vec::new();
            for (i, j) in toutes(&d) {
                let t = tache(&d, (i, j));
                if !vrai(&t["fait"]) {
                    r.push(format!("{} ({})", py_str(&t["texte"]), py_str(&d["listes"][i]["nom"])));
                }
            }
            if r.is_empty() { String::new() } else { format!("TÂCHES À FAIRE : {}.", r.into_iter().take(10).collect::<Vec<_>>().join(" ; ")) }
        });

        let b = base.clone();
        reg.outil(
            "ajouter_tache",
            "Ajoute une tâche (chose à faire) dans une liste.",
            vec![("texte", Param::texte("la tâche")), ("liste", Param::texte("nom de la liste (facultatif : courses, devoirs…)"))],
            &["texte"],
            move |a| {
                let (texte, liste) = (a.texte("texte").unwrap_or_default(), a.texte("liste").unwrap_or_default());
                let nom = b.avec(|d| {
                    let i = trouver_liste(d, &liste, true);
                    let t = nouvelle_tache(texte.trim().trim_end_matches('.'));
                    d["listes"][i]["taches"].as_array_mut().unwrap().push(t);
                    py_str(&d["listes"][i]["nom"])
                });
                Resultat::dire(format!("C'est noté dans « {nom} » : {texte}."))
            },
        );

        let b = base.clone();
        reg.outil("terminer_tache", "Coche une tâche comme faite.", vec![("texte", Param::texte("la tâche (ou un mot de la tâche)"))], &["texte"], move |a| {
            let texte = a.texte("texte").unwrap_or_default();
            b.avec(|d| {
                let n = normaliser(&texte);
                let cible = toutes(d).into_iter().find(|&c| {
                    let t = tache(d, c);
                    !vrai(&t["fait"]) && normaliser(&py_str(&t["texte"])).contains(&n)
                });
                match cible {
                    None => Resultat::echec(format!("Je ne trouve pas la tâche « {texte} ».")),
                    Some((i, j)) => {
                        let t = &mut d["listes"][i]["taches"][j];
                        t["fait"] = json!(true);
                        Resultat::dire(format!("Bravo, « {} » est terminé !", py_str(&t["texte"])))
                    }
                }
            })
        });

        let b = base.clone();
        reg.outil("lire_taches", "Dit les tâches qui restent à faire.", vec![("liste", Param::texte("nom de la liste (facultatif)"))], &[], move |a| {
            let r = b.avec(|d| restantes(d, &a.texte("liste").unwrap_or_default()));
            if r.is_empty() {
                return Resultat::dire("Tu n'as rien à faire, profite !");
            }
            Resultat::dire(format!("Tu as {} chose{} à faire : {}.", r.len(), if r.len() > 1 { "s" } else { "" }, r.iter().take(8).cloned().collect::<Vec<_>>().join(", ")))
        });
        reg.regle(
            r"^(?:qu'est ce que|qu est ce que|qu'est-ce que) j'ai a faire|^(?:lis|dis|donne)(?: moi)? mes taches|^mes taches$",
            30,
            |_, _| Some(vec![appel("lire_taches", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn outils_api_contexte() {
        let (ctx, d, _) = ctx_tmp("taches");
        let mut reg = Registre::new(ctx);
        Taches.installer(&mut reg);
        assert_eq!(reg.executer("lire_taches", json!({})).dire, "Tu n'as rien à faire, profite !");
        assert_eq!(reg.executer("ajouter_tache", json!({"texte": "payer les factures."})).dire, "C'est noté dans « À faire » : payer les factures..");
        reg.executer("ajouter_tache", json!({"texte": "lait", "liste": "COURSES"}));
        reg.executer("ajouter_tache", json!({"texte": "pain", "liste": "courses"}));
        assert_eq!(reg.contexte_texte(""), "TÂCHES À FAIRE : payer les factures (À faire) ; lait (Courses) ; pain (Courses).");
        assert_eq!(reg.executer("lire_taches", json!({})).dire, "Tu as 3 choses à faire : payer les factures, lait, pain.");
        assert_eq!(reg.executer("lire_taches", json!({"liste": "course"})).dire, "Tu as 2 choses à faire : lait, pain.");
        assert_eq!(reg.executer("terminer_tache", json!({"texte": "LAIT"})).dire, "Bravo, « lait » est terminé !");
        assert_eq!(reg.executer("terminer_tache", json!({"texte": "lait"})).dire, "Je ne trouve pas la tâche « lait ».");
        // l'API de la grande appli
        let r = reg.appeler_api("taches", "POST", json!({"action": "ajouter", "texte": " ranger ", "liste": ""})).unwrap().unwrap();
        let id = r["listes"][0]["taches"][1]["id"].clone();
        assert_eq!(r["listes"][0]["taches"][1]["texte"], "ranger");
        let r = reg.appeler_api("taches", "POST", json!({"action": "renommer", "id": id, "texte": "ranger la chambre"})).unwrap().unwrap();
        assert_eq!(r["listes"][0]["taches"][1]["texte"], "ranger la chambre");
        let r = reg.appeler_api("taches", "POST", json!({"action": "cocher", "id": id})).unwrap().unwrap();
        assert_eq!(r["listes"][0]["taches"][1]["fait"], true);
        let r = reg.appeler_api("taches", "POST", json!({"action": "supprimer", "id": id})).unwrap().unwrap();
        assert_eq!(r["listes"][0]["taches"].as_array().unwrap().len(), 1);
        let r = reg.appeler_api("taches", "POST", json!({"action": "supprimer_liste", "nom": "Courses"})).unwrap().unwrap();
        assert_eq!(r["listes"].as_array().unwrap().len(), 1);
        let r = reg.appeler_api("taches", "POST", json!({"action": "supprimer_liste", "nom": "À faire"})).unwrap().unwrap();
        assert_eq!(r["listes"].as_array().unwrap().len(), 1, "on garde toujours une liste");
        // le fichier est celui du Python : donnees\taches.json, indentation d'un espace
        let f = std::fs::read_to_string(d.join("appdata/donnees/taches.json")).unwrap();
        assert!(f.starts_with("{\n \"listes\": [\n  {\n   \"nom\": \"À faire\","));
        assert!(matches!(reg.avant("Qu'est-ce que j'ai à faire ?"), Avant::Appels { priorite: 30, .. }));
        assert!(matches!(reg.avant("mes tâches"), Avant::Appels { .. }));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn schemas() {
        let mut reg = Registre::new(jarvis_registre::Ctx::pour_tests());
        Taches.installer(&mut reg);
        let s = reg.schemas();
        assert_eq!(s[0]["function"]["parameters"], json!({"type": "object", "properties": {"texte": {"type": "string", "description": "la tâche"}, "liste": {"type": "string", "description": "nom de la liste (facultatif : courses, devoirs…)"}}, "required": ["texte"]}));
        assert_eq!(s.len(), 3);
    }
}
