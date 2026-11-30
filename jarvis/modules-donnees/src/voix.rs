//! `modules/voix.py` : « change de voix », « prends une voix d'homme », « voix Pierre ». La voix en cours et le
//! changement passent par l'API locale de l'hote (JarvisVoix : GET/POST /voix), comme `main.py` en mode « sans voix ».

use crate::catalogue::{self, CATALOGUE};
use crate::{config, util};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel, normaliser};
use serde_json::{Value, json};
use std::time::Duration;

const HOMMES: [&str; 3] = ["tom", "pierre", "jarvis"];
const FEMMES: [&str; 3] = ["siwis_hd", "jessica", "siwis"];

/// `choisir` : « homme » -> la voix d'homme suivante, « anglais » -> jarvis, « » -> la voix suivante…
pub fn choisir(demande: &str, actuelle: Option<&str>) -> Option<String> {
    let d = normaliser(demande).replace('_', " ");
    let ordre = catalogue::noms();
    let suivante = |liste: &[&str]| -> String {
        match actuelle.and_then(|a| liste.iter().position(|x| *x == a)) {
            Some(i) => liste[(i + 1) % liste.len()].to_string(),
            None => liste[0].to_string(),
        }
    };
    if d.is_empty() || ["suivante", "autre", "une autre", "nouvelle"].contains(&d.as_str()) {
        return Some(suivante(&ordre));
    }
    if d.contains("anglais") || d.contains("british") || d.contains("iron man") {
        return Some("jarvis".into());
    }
    if d.contains("hd") || d.contains("naturel") || d.contains("meilleure") {
        return Some("siwis_hd".into());
    }
    if d.contains("homme") || d.contains("masculin") || d.contains("garcon") {
        return Some(suivante(&HOMMES));
    }
    if d.contains("femme") || d.contains("feminin") || d.contains("fille") {
        return Some(suivante(&FEMMES));
    }
    ordre.iter().find(|nom| {
        let n = nom.replace('_', " ");
        d.contains(&n) || n.contains(&d)
    }).map(|n| n.to_string())
}

/// `ctx.voix_actuelle()` : GET /voix de l'hote, sinon la voix de config.toml.
pub fn voix_actuelle(ctx: &Ctx) -> Option<String> {
    match util::hote(ctx, "GET", "/voix", None, Duration::from_secs(3)) {
        Some((200, v)) => v.get("actuelle").and_then(Value::as_str).map(String::from),
        _ => Some(ctx.cfg_txt("voix", "voix")),
    }
}

/// `ctx.changer_voix(nom)` : change la voix de l'hote (sans l'annoncer) et la garde dans config.toml.
pub fn changer_voix(ctx: &Ctx, nom: &str) -> Result<(), String> {
    match util::hote(ctx, "POST", "/voix", Some(&json!({"nom": nom, "annoncer": false})), Duration::from_secs(30)) {
        Some((200, v)) if v["ok"].as_bool().unwrap_or(false) => {}
        _ => return Err(format!("JarvisVoix n'a pas pu passer sur la voix {nom}")),
    }
    if let Err(e) = config::ecrire_valeur(ctx, "voix", "voix", &json!(nom)) {
        ctx.erreur(&format!("config.toml non modifié : {e}"));
    }
    Ok(())
}

pub struct Voix;

impl Module for Voix {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let noms = catalogue::noms();
        reg.outil(
            "changer_voix",
            "Change la voix de Jarvis.",
            vec![("nom", Param::schema(json!({"type": "string", "description":
                format!("voix voulue : {}, ou « homme », « femme », « anglais » ; vide = la voix suivante", noms.join(", "))})))],
            &[],
            move |a| {
                let nom = a.texte("nom").unwrap_or_default();
                let actuelle = voix_actuelle(&ctx);
                let Some(cible) = choisir(&nom, actuelle.as_deref()) else {
                    let titres: Vec<&str> = CATALOGUE.iter().map(|v| v.titre.split(" (").next().unwrap_or("")).collect();
                    return Resultat::echec(format!("Je ne connais pas cette voix. J'ai : {}.", titres.join(", ")));
                };
                if Some(cible.as_str()) == actuelle.as_deref() {
                    return Resultat::dire("C'est déjà ma voix.");
                }
                if !catalogue::est_telechargee(ctx.dossier_jarvis(), &cible) {
                    let ctx2 = ctx.clone();
                    std::thread::spawn(move || {
                        match changer_voix(&ctx2, &cible) {
                            Ok(()) => ctx2.dire("Voici ma nouvelle voix. Elle te plaît ?"),
                            Err(_) => ctx2.dire("Je n'ai pas réussi à télécharger cette voix."),
                        }
                    });
                    return Resultat::dire("Je télécharge cette voix, une petite minute.");
                }
                if changer_voix(&ctx, &cible).is_err() {
                    return Resultat::echec("Désolé, ça n'a pas marché.");
                }
                let titre = catalogue::trouver(&cible).map_or("", |v| v.titre.split(" (").next().unwrap_or(""));
                Resultat::dire(format!("Voici ma nouvelle voix : {titre}. Elle te plaît ?"))
            },
        );
        reg.regle(r"^(?:change|changer|change moi|prends?|mets?)(?: de| une| ta| la)? voix(?P<suite>.*)$", 15, |m, _| {
            Some(vec![appel("changer_voix", json!({"nom": m["suite"].trim()}))])
        });
        let alternatives: Vec<String> = noms.iter().map(|n| n.replace('_', " ")).collect();
        reg.regle(
            &format!(r"^(?:une |la )?voix (?:d |de )?(?P<nom>homme|femme|anglais|anglaise|{})$", alternatives.join("|")),
            15,
            |m, _| Some(vec![appel("changer_voix", json!({"nom": &m["nom"]}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn choix_de_voix() {
        assert_eq!(choisir("", Some("denise")).unwrap(), "henri");
        assert_eq!(choisir("", Some("siwis")).unwrap(), "denise");
        assert_eq!(choisir("homme", Some("tom")).unwrap(), "pierre");
        assert_eq!(choisir("un homme", None).unwrap(), "tom");
        assert_eq!(choisir("femme", Some("siwis_hd")).unwrap(), "jessica");
        assert_eq!(choisir("anglais", None).unwrap(), "jarvis");
        assert_eq!(choisir("naturelle", None).unwrap(), "siwis_hd");
        assert_eq!(choisir("pierre", None).unwrap(), "pierre");
        assert_eq!(choisir("siwis hd", None).unwrap(), "siwis_hd");
        assert_eq!(choisir("zorglub", None), None);
    }

    #[test]
    fn schema_et_regles() {
        let (ctx, d, _) = ctx_tmp("voix");
        let mut reg = Registre::new(ctx);
        Voix.installer(&mut reg);
        let s = &reg.schemas()[0];
        assert_eq!(s["function"]["parameters"]["properties"]["nom"]["description"],
            "voix voulue : denise, henri, vivienne, remy, siwis_hd, jarvis, tom, pierre, jessica, siwis, ou « homme », « femme », « anglais » ; vide = la voix suivante");
        let Avant::Appels { appels, priorite } = reg.avant("Change de voix") else { panic!() };
        assert_eq!((appels[0].0.as_str(), priorite, appels[0].1.clone()), ("changer_voix", 15, json!({"nom": ""})));
        let Avant::Appels { appels, .. } = reg.avant("prends une voix d'homme") else { panic!() };
        assert_eq!(appels[0].1, json!({"nom": "d'homme"}));
        let Avant::Appels { appels, .. } = reg.avant("voix siwis hd") else { panic!() };
        assert_eq!(appels[0].1, json!({"nom": "siwis hd"}));
        // l'hote ne repond pas : « ça n'a pas marché » (denise -> henri sont des voix en ligne, deja « telechargees »)
        assert_eq!(reg.executer("changer_voix", json!({"nom": "inconnue"})).dire, "Je ne connais pas cette voix. J'ai : Denise, Henri, Vivienne, Rémy, Siwis HD, Jarvis, Tom, Pierre, Jessica, Siwis.");
        let _ = std::fs::remove_dir_all(d);
    }
}
