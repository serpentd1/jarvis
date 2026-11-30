//! Pont vers les POUVOIRS SUR LE PC, ecrits en Rust dans JarvisBarre.exe (barre\src\pouvoirs.rs) : port de
//! `modules/pc_rust.py`. Aucune logique ici : on recupere la liste des outils de la barre (`GET /outils`), on les
//! appelle (`POST /outil`, delai de 330 s) et on transmet le « oui » (`POST /outil/confirmer`).
//!
//! Le registre est fige apres l'installation et la barre demarre en meme temps que la voix : si elle ne repond pas
//! au demarrage, on enregistre la liste embarquee (`pc_rust_snapshot.json`, relevee sur la barre) ; la tache de fond
//! compare ensuite avec la vraie liste et previent dans le journal si elles different.

use crate::barre;
use jarvis_registre::{Ctx, Module, Param, Registre, appel};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

/// Ce que la voix sait deja faire elle-meme (applis.py, pc.py) : on ne double pas.
const DEJA_LA: [(&str, &str); 2] = [("lancer_programme", "lancer_application"), ("alimentation_pc", "action_pc")];
const SNAPSHOT: &str = include_str!("pc_rust_snapshot.json");

pub struct PcRust {
    interroger_la_barre: bool,
}

impl PcRust {
    /// Demande la liste a la barre au demarrage (liste embarquee si elle ne repond pas).
    pub fn reel() -> PcRust {
        PcRust { interroger_la_barre: true }
    }
    /// Sans jamais parler a la barre pendant l'installation (tests).
    pub fn liste_embarquee() -> PcRust {
        PcRust { interroger_la_barre: false }
    }
}

fn snapshot() -> Value {
    serde_json::from_str(SNAPSHOT).expect("pc_rust_snapshot.json")
}

/// Remplace « $x » par le groupe x du motif, « $$ » par toute la phrase (raccourcis definis cote Rust).
fn arguments_regle(modele: &Value, m: &regex_lite::Captures, texte: &str) -> Value {
    let mut args = Map::new();
    if let Some(o) = modele.as_object() {
        for (k, v) in o {
            let v = match v.as_str() {
                Some("$$") => json!(texte),
                Some(s) if s.starts_with('$') => json!(m.name(&s[1..]).map(|g| g.as_str()).unwrap_or("")),
                _ => v.clone(),
            };
            args.insert(k.clone(), v);
        }
    }
    Value::Object(args)
}

fn noms_outils(donnees: &Value) -> Vec<String> {
    donnees["outils"].as_array().map(|a| a.iter().filter_map(|o| o["function"]["name"].as_str().map(String::from)).collect()).unwrap_or_default()
}

impl Module for PcRust {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let (donnees, vivante) = match self.interroger_la_barre.then(|| ctx.barre().get("/outils")).flatten().filter(|d| d["outils"].is_array()) {
            Some(d) => (d, true),
            None => (snapshot(), false),
        };

        let mut nb_outils = 0;
        for o in donnees["outils"].as_array().cloned().unwrap_or_default() {
            let f = &o["function"];
            let Some(nom) = f["name"].as_str().filter(|n| !n.is_empty()) else { continue };
            if reg.a_outil(nom) || DEJA_LA.iter().any(|(n, la)| *n == nom && reg.a_outil(la)) {
                continue;
            }
            let proprietes: Vec<(String, Value)> = f["parameters"]["properties"].as_object().map(|p| p.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
            let requis: Vec<String> = f["parameters"]["required"].as_array().map(|r| r.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let params: Vec<(&str, Param)> = proprietes.iter().map(|(k, v)| (k.as_str(), Param::schema(v.clone()))).collect();
            let requis_ref: Vec<&str> = requis.iter().map(String::as_str).collect();
            let (c, n) = (ctx.clone(), nom.to_string());
            reg.outil(nom, f["description"].as_str().unwrap_or(""), params, &requis_ref, move |a| {
                barre::appeler(&c, &n, &a.0, "La barre de Jarvis ne répond pas : je ne peux pas toucher aux fichiers.")
            });
            nb_outils += 1;
        }

        // raccourcis fixes (priorite 20)
        let pc = r"(?:le pc|l'ordi|l'ordinateur|mon pc|mon ordi|mon ordinateur)";
        reg.regle(&format!(r"^(?:eteins|arrete|coupe) {pc}$"), 20, |_, _| Some(vec![appel("action_pc", json!({"action": "eteindre"}))]));
        reg.regle(&format!(r"^(?:redemarre|relance) {pc}$"), 20, |_, _| Some(vec![appel("action_pc", json!({"action": "redemarrer"}))]));
        reg.regle(r"^mets? (?:le pc|l'ordi|l'ordinateur|mon pc|mon ordi) en veille$", 20, |_, _| Some(vec![appel("action_pc", json!({"action": "veille"}))]));
        reg.regle(
            r"^(?:qu'est ce qu'il y a|montre moi ce qu'il y a|liste ce qu'il y a|liste les fichiers) (?:sur|dans) (?:le |mon |mes )?(bureau|documents|telechargements|images|musique|videos)$",
            20,
            |m, _| Some(vec![appel("lister_dossier", json!({"chemin_dossier": &m[1]}))]),
        );
        reg.regle(r"^(?:tue|force la fermeture de|ferme de force) (?:le processus )?(?P<n>[\w.-]+)$", 20, |m, _| Some(vec![appel("fermer_processus", json!({"nom": &m["n"]}))]));

        // raccourcis vocaux definis cote barre
        let mut nb_regles = 0;
        for r in donnees["regles"].as_array().cloned().unwrap_or_default() {
            let (Some(motif), Some(outil)) = (r["motif"].as_str(), r["outil"].as_str()) else {
                ctx.avert(&format!("raccourci Rust invalide : {r}"));
                continue;
            };
            if Regex::new(&format!("(?i){motif}")).is_err() {
                ctx.avert(&format!("raccourci Rust invalide : {r}"));
                continue;
            }
            let (outil, modele) = (outil.to_string(), r["args"].clone());
            reg.regle(motif, r["priorite"].as_i64().unwrap_or(10) as i32, move |m, texte| Some(vec![appel(&outil, arguments_regle(&modele, m, texte))]));
            nb_regles += 1;
        }
        ctx.info(&format!("pouvoirs sur le PC (Rust) : {nb_outils} outils, {nb_regles} raccourcis ({})", if vivante { "liste de la barre" } else { "liste embarquee" }));

        if !vivante && self.interroger_la_barre {
            // la barre demarre en meme temps que nous : on attend qu'elle reponde (2 min au plus) et on compare
            let connus = noms_outils(&donnees);
            reg.tache(move |ctx: Ctx| {
                let fin = Instant::now() + Duration::from_secs(120);
                while Instant::now() < fin {
                    if let Some(d) = ctx.barre().get("/outils").filter(|d| d["outils"].is_array()) {
                        let vrais = noms_outils(&d);
                        let en_plus: Vec<_> = vrais.iter().filter(|n| !connus.contains(n) && !DEJA_LA.iter().any(|(d, _)| d == n)).collect();
                        if en_plus.is_empty() {
                            ctx.info("pouvoirs sur le PC : la liste embarquee est a jour");
                        } else {
                            ctx.avert(&format!("la barre a des outils que la liste embarquee ne connait pas : {en_plus:?} (a ajouter a pc_rust_snapshot.json)"));
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
                ctx.avert("barre absente : pas de comparaison avec la liste embarquee des pouvoirs sur le PC");
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::barre::faux;
    use jarvis_registre::{Avant, HoteMuet, Pont};
    use std::sync::Arc;

    fn banc(port: u16) -> Registre {
        let tmp = std::env::temp_dir().join("jarvis-systeme-tests");
        let ctx = Ctx::nouveau(json!({"givre": {"url": format!("http://127.0.0.1:{port}")}}), tmp.clone(), tmp, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx);
        PcRust::liste_embarquee().installer(&mut reg);
        reg
    }

    #[test]
    fn la_liste_embarquee_s_installe() {
        let reg = banc(47829);
        let (outils, regles) = reg.taille();
        assert_eq!(outils, 40);
        assert_eq!(regles, 5 + 21);
        let s = reg.schemas();
        assert_eq!(s[0]["function"]["name"], "alarme_telephone");
        // les proprietes gardent l'ordre de la barre (alphabetique) et le schema donne par la barre
        assert_eq!(s[0], json!({"type": "function", "function": {"name": "alarme_telephone", "description": "Crée une alarme dans l'appli Horloge du TÉLÉPHONE (pas du PC).",
            "parameters": {"type": "object", "properties": {"heure": {"description": "heure, ex. 07:30", "type": "string"}, "nom": {"description": "nom de l'alarme", "type": "string"}}, "required": ["heure"]}}}));
        assert!(!reg.a_outil("lancer_programme") && !reg.a_outil("alimentation_pc"));
    }

    #[test]
    fn un_outil_appelle_la_barre_et_relaie_la_question() {
        let barre = faux::demarrer(47825, vec![("/outil", json!({"ok": true, "dire": "Je supprime ?", "confirmer": 4})), ("/outil/confirmer", json!({"ok": true, "dire": "Supprimé.", "pour_ia": "x"}))]);
        let reg = banc(47825);
        let r = reg.executer("supprimer", json!({"chemin_element": "a.txt", "inconnu": 1}));
        assert_eq!(r.dire, "Je supprime ?");
        assert_eq!(r.annuler, "D'accord, je ne touche à rien.");
        let oui = (r.confirmer.unwrap())();
        assert_eq!((oui.dire.as_str(), oui.ok, oui.pour_ia.as_str()), ("Supprimé.", true, "x"));
        let q = barre.requetes.lock().unwrap().clone();
        assert_eq!(q[0], ("/outil".to_string(), json!({"nom": "supprimer", "args": {"chemin_element": "a.txt"}})));
        assert_eq!(q[1], ("/outil/confirmer".to_string(), json!({"id": 4, "oui": true})));
    }

    #[test]
    fn barre_absente_et_phrases_par_defaut() {
        let reg = banc(47828);
        let r = reg.executer("lister_dossier", json!({}));
        assert!(!r.ok);
        assert_eq!(r.dire, "La barre de Jarvis ne répond pas : je ne peux pas toucher aux fichiers.");
        let _b = faux::demarrer(47824, vec![("/outil", json!({"ok": false}))]);
        let reg = banc(47824);
        assert_eq!(reg.executer("lister_dossier", json!({})).dire, "Ça n'a pas marché.");
    }

    #[test]
    fn raccourcis_de_la_barre_et_fixes() {
        let reg = banc(47829);
        let g = |p: &str| match reg.avant(p) {
            Avant::Appels { appels, .. } => format!("{} {}", appels[0].0, appels[0].1),
            _ => "rien".into(),
        };
        assert_eq!(g("éteins mon pc"), "action_pc {\"action\":\"eteindre\"}");
        assert_eq!(g("redémarre l'ordi"), "action_pc {\"action\":\"redemarrer\"}");
        assert_eq!(g("mets le pc en veille"), "action_pc {\"action\":\"veille\"}");
        assert_eq!(g("montre moi ce qu'il y a sur le bureau"), "lister_dossier {\"chemin_dossier\":\"bureau\"}");
        assert_eq!(g("tue chrome"), "fermer_processus {\"nom\":\"chrome\"}");
        assert_eq!(g("fais sonner mon téléphone"), "sonner_telephone {}");
        assert_eq!(g("mets Discord au premier plan"), "premier_plan {\"nom\":\"discord\"}");
        assert_eq!(g("mets mon téléphone en silencieux"), "mode_telephone {\"mode\":\"silencieux\"}");
        assert_eq!(g("règle une alarme à 7h30 sur mon téléphone"), "alarme_telephone {\"heure\":\"règle une alarme à 7h30 sur mon téléphone\"}");
    }

    #[test]
    fn tous_les_motifs_de_la_barre_compilent_avec_regex_lite() {
        for r in snapshot()["regles"].as_array().unwrap() {
            Regex::new(&format!("(?i){}", r["motif"].as_str().unwrap())).unwrap_or_else(|e| panic!("{r} : {e}"));
        }
    }
}
