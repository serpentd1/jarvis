//! Clavier et defilement : « ecris bonjour », « appuie sur entree », « fais controle C », « descends ».
//! Port de `modules/clavier.py`.

use crate::controle::{Bureau, Controle};
use crate::util::nombre;
use jarvis_registre::{Module, Param, Registre, Resultat, appel, normaliser};
use regex_lite::Regex;
use serde_json::json;
use std::sync::Arc;

pub struct Clavier {
    controle: Arc<dyn Controle>,
}

impl Clavier {
    pub fn reel() -> Clavier {
        Clavier { controle: Arc::new(Bureau) }
    }
    pub fn avec(controle: Arc<dyn Controle>) -> Clavier {
        Clavier { controle }
    }
}

impl Module for Clavier {
    fn installer(&self, reg: &mut Registre) {
        let c = self.controle.clone();
        reg.outil("taper_texte", "Tape du texte au clavier dans la fenêtre ouverte (là où est le curseur).", vec![("texte", Param::texte("le texte exact à taper"))], &["texte"], move |a| {
            let texte = a.texte("texte").unwrap_or_default();
            let dangereux = jarvis_registre::pilotage::texte_dangereux(&texte);
            let c2 = c.clone();
            let faire = move || {
                c2.debut();
                c2.taper(&texte);
                Resultat::dire("C'est écrit.")
            };
            // un retour à la ligne envoie « Entrée » : confirmation
            if dangereux {
                return Resultat::question("Ce texte contient un retour à la ligne, qui appuie sur Entrée. Je le tape ?", "D'accord, je ne tape rien.", faire);
            }
            faire()
        });

        let c = self.controle.clone();
        let separateur = Regex::new(r"\s*\+\s*|\s+plus\s+|\s+et\s+|\s+").unwrap();
        reg.outil("appuyer_touches", "Appuie sur une touche ou un raccourci clavier (entrée, échap, ctrl+c, alt+tab…).", vec![("touches", Param::texte("touches séparées par +, ex : ctrl+c"))], &["touches"], move |a| {
            let touches = a.texte("touches").unwrap_or_default();
            let noms: Vec<String> = separateur
                .split(touches.trim())
                .filter(|t| !t.trim().is_empty())
                .map(normaliser)
                .map(|n| match n.as_str() {
                    "controle" | "control" => "ctrl".to_string(),
                    "majuscule" => "maj".to_string(),
                    _ => n,
                })
                .collect();
            let c2 = c.clone();
            let noms2 = noms.clone();
            let t3 = touches.clone();
            let faire = move || {
                c2.debut();
                if !c2.raccourci(&noms2) {
                    return Resultat::echec(format!("Je ne connais pas la touche « {t3} »."));
                }
                Resultat::dire("C'est fait.")
            };
            // Entrée, Alt+F4 ou Suppr envoyées par Jarvis : confirmation (les touches inconnues sont refusées d'abord)
            if jarvis_registre::pilotage::touches_dangereuses(&noms) && noms.iter().all(|n| crate::controle::code_touche(n).is_some()) {
                return Resultat::question(format!("J'appuie sur {touches}. Tu confirmes ?"), "D'accord, je n'appuie pas.", faire);
            }
            faire()
        });

        let c = self.controle.clone();
        reg.outil(
            "defiler",
            "Fait défiler la page ou la fenêtre (molette de la souris).",
            vec![
                ("direction", Param::schema(json!({"type": "string", "enum": ["haut", "bas"]}))),
                ("quantite", Param::schema(json!({"type": "integer", "description": "nombre de crans (5 par défaut)"}))),
            ],
            &[],
            move |a| {
                let q = a.entier("quantite").filter(|q| *q != 0).unwrap_or(5);
                let crans = q.clamp(1, 30) as i32;
                let direction = normaliser(&a.texte("direction").unwrap_or_else(|| "bas".into()));
                c.debut();
                c.molette(if direction.starts_with("haut") || direction.starts_with("monte") { crans } else { -crans });
                Resultat::dire("Voilà.")
            },
        );

        // « ecris bonjour » (mais pas « ecris a Tom que… », qui est pour Discord).
        // Python : (?! a )(?! lui)(?! leur) juste apres le verbe -> verifie a la main (regex-lite n'a pas de lookahead).
        let re_texte = Regex::new(r"(?i)^\W*(?:[éÉe]cris|tape|saisis)(?:[- ]moi)?\s+(?P<t>.+)$").unwrap();
        reg.regle(r"^(?P<v>ecris|tape|saisis)(?P<apres>(?: moi)? \S.*)$", 20, move |m, texte| {
            let apres = m.name("apres").map(|g| g.as_str()).unwrap_or("");
            if apres.starts_with(" a ") || apres.starts_with(" lui") || apres.starts_with(" leur") {
                return None;
            }
            let t = re_texte.captures(texte)?;
            Some(vec![appel("taper_texte", json!({"texte": t["t"].trim()}))])
        });
        reg.regle(
            r"^(?:appuie|appuyer|presse|tape) (?:sur )?(?:la touche )?(?P<k>(?:ctrl|control|controle|alt|maj|shift|win|entree|entrer|echap|tab|tabulation|espace|retour|effacer|suppr|supprimer|haut|bas|gauche|droite|f\d{1,2}|[a-z0-9])(?: (?:plus |\+ ?)?\S+)*)$",
            18,
            |m, _| Some(vec![appel("appuyer_touches", json!({"touches": &m["k"]}))]),
        );
        reg.regle(r"^(?:fais|faire) (?P<k>(?:ctrl|control|controle|alt|maj|shift|win)(?: (?:plus |\+ ?)?\S+)+)$", 18, |m, _| Some(vec![appel("appuyer_touches", json!({"touches": &m["k"]}))]));

        let re_haut = Regex::new(r"^(?:remonte|monte|va en haut|scroll(?:e)? (?:vers le )?haut)").unwrap();
        reg.regle(
            r"^(?:descends|descend|va en bas|remonte|va en haut|monte la page|fais defiler|defile|scrolle?)(?: (?:la page|un peu|vers le (?:bas|haut)|en (?:bas|haut)))?(?: de (?P<n>\S+)(?: crans?)?)?$",
            18,
            move |m, _| {
                let haut = re_haut.is_match(&m[0]);
                let n = m.name("n").and_then(|g| nombre(g.as_str())).map(|v| v as i64).filter(|v| *v != 0);
                Some(vec![appel("defiler", json!({"direction": if haut { "haut" } else { "bas" }, "quantite": n.unwrap_or(5)}))])
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controle::ControleMuet;
    use jarvis_registre::{Avant, Ctx};

    fn banc() -> (Registre, Arc<ControleMuet>) {
        let muet = Arc::new(ControleMuet::default());
        let mut reg = Registre::new(Ctx::pour_tests());
        Clavier::avec(muet.clone()).installer(&mut reg);
        (reg, muet)
    }

    fn appels(reg: &Registre, phrase: &str) -> Vec<(String, serde_json::Value)> {
        match reg.avant(phrase) {
            Avant::Appels { appels, .. } => appels,
            _ => vec![],
        }
    }

    #[test]
    fn taper_et_touches() {
        let (reg, c) = banc();
        assert_eq!(reg.executer("taper_texte", json!({"texte": "bonjour"})).dire, "C'est écrit.");
        assert_eq!(c.tapes.lock().unwrap()[0], "bonjour");
        assert_eq!(reg.executer("appuyer_touches", json!({"touches": "Contrôle + C"})).dire, "C'est fait.");
        assert_eq!(c.raccourcis.lock().unwrap()[0], vec!["ctrl", "c"]);
        // Entrée, Alt+F4, Suppr et le texte avec retour à la ligne : rien n'est envoyé avant le « oui »
        for t in ["entree", "alt + f4", "suppr"] {
            let r = reg.executer("appuyer_touches", json!({"touches": t}));
            assert!(r.confirmer.is_some() && r.dire.contains("confirmes"), "{t}");
        }
        let avant = c.raccourcis.lock().unwrap().len();
        let r = reg.executer("appuyer_touches", json!({"touches": "entree"}));
        assert_eq!(c.raccourcis.lock().unwrap().len(), avant);
        assert_eq!((r.confirmer.unwrap())().dire, "C'est fait.");
        assert_eq!(c.raccourcis.lock().unwrap().len(), avant + 1);
        let r = reg.executer("taper_texte", json!({"texte": "a
b"}));
        assert!(r.confirmer.is_some() && c.tapes.lock().unwrap().len() == 1);
        assert_eq!((r.confirmer.unwrap())().dire, "C'est écrit.");
        assert_eq!(c.tapes.lock().unwrap()[1], "a
b");
        let r = reg.executer("appuyer_touches", json!({"touches": "zzz"}));
        assert!(!r.ok);
        assert_eq!(r.dire, "Je ne connais pas la touche « zzz ».");
        assert_eq!(reg.executer("appuyer_touches", json!({"touches": "alt plus tab"})).dire, "C'est fait.");
        assert_eq!(*c.raccourcis.lock().unwrap().last().unwrap(), vec!["alt", "tab"]);
    }

    #[test]
    fn defiler_borne_les_crans() {
        let (reg, c) = banc();
        reg.executer("defiler", json!({"direction": "haut", "quantite": 100}));
        reg.executer("defiler", json!({}));
        reg.executer("defiler", json!({"direction": "bas", "quantite": 3}));
        reg.executer("defiler", json!({"direction": "Monte", "quantite": 0}));
        assert_eq!(*c.crans.lock().unwrap(), vec![30, -5, -3, 5]);
    }

    #[test]
    fn regles_ecrire() {
        let (reg, _) = banc();
        assert_eq!(appels(&reg, "Écris Bonjour tout le monde !")[0], ("taper_texte".to_string(), json!({"texte": "Bonjour tout le monde !"})));
        assert_eq!(appels(&reg, "tape-moi salut")[0].1, json!({"texte": "salut"}));
        assert!(appels(&reg, "écris à Tom que je suis en retard").is_empty());
        assert!(appels(&reg, "écris lui que ça va").is_empty());
        assert!(appels(&reg, "écris leur bonjour").is_empty());
        assert_eq!(appels(&reg, "écris moi à toi")[0].0, "taper_texte"); // comme le Python : « moi » vient avant « a »
    }

    #[test]
    fn regles_touches_et_defilement() {
        let (reg, _) = banc();
        assert_eq!(appels(&reg, "Appuie sur entrée")[0], ("appuyer_touches".to_string(), json!({"touches": "entree"})));
        assert_eq!(appels(&reg, "appuie sur ctrl c")[0].1, json!({"touches": "ctrl c"}));
        assert_eq!(appels(&reg, "fais contrôle plus c")[0].1, json!({"touches": "controle plus c"}));
        assert_eq!(appels(&reg, "descends")[0], ("defiler".to_string(), json!({"direction": "bas", "quantite": 5})));
        assert_eq!(appels(&reg, "remonte de dix crans")[0].1, json!({"direction": "haut", "quantite": 10}));
        assert_eq!(appels(&reg, "scrolle vers le haut")[0].1, json!({"direction": "haut", "quantite": 5}));
    }
}
