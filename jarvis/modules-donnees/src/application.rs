//! `modules/application.py` : « Ouvre l'application Jarvis » : l'île se déplie en grand. L'API `tableau` résume
//! l'accueil (météo, cours, devoirs, mails, téléphone) à partir de l'état de la barre.

use crate::mise_a_jour::version_locale;
use crate::util::{self, ou_vide};
use jarvis_registre::{Module, Param, Registre, Resultat, appel, masquer_codes};
use serde_json::{Value, json};

pub const SECTIONS: [&str; 18] = [
    "accueil", "taches", "rappels", "habitudes", "copies", "routines", "memoire", "musique", "appareils", "pc", "telephone",
    "pronote", "mails", "discord", "minuteurs", "parametres", "comptes", "historique",
];

fn mot_vers_section(mot: &str) -> &'static str {
    match mot {
        "taches" => "taches",
        "rappels" => "rappels",
        "habitudes" => "habitudes",
        "copies" | "presse papiers" => "copies",
        "routines" => "routines",
        "memoire" | "souvenirs" | "carte mentale" => "memoire",
        "batteries" => "appareils",
        _ => "",
    }
}

fn nom_section(section: &str) -> &'static str {
    match section {
        "taches" => "tes tâches",
        "rappels" => "tes rappels",
        "habitudes" => "tes habitudes",
        "copies" => "tes copiés",
        "routines" => "tes routines",
        "memoire" => "ma mémoire",
        "appareils" => "tes batteries",
        "comptes" => "tes comptes",
        "historique" => "l'historique de nos conversations",
        _ => "l’île en grand",
    }
}

/// `telephone_affiche` : derniers SMS et appels pour l'accueil, codes de vérification cachés.
pub fn telephone_affiche(tel: &Value) -> Value {
    let Some(liste) = tel.as_array() else { return Value::Null };
    Value::Array(
        liste
            .iter()
            .take(5)
            .map(|t| {
                let mut t = t.clone();
                let texte = t.get("texte").map(util::py_str).unwrap_or_default();
                let de = t.get("de").map(util::py_str).unwrap_or_default();
                let de = if t.get("type").and_then(Value::as_str) == Some("appli") { masquer_codes(&de, "••••") } else { de };
                if let Some(o) = t.as_object_mut() {
                    o.insert("texte".into(), json!(util::tronquer(&masquer_codes(&texte, "••••"), 90)));
                    o.insert("de".into(), json!(de));
                }
                t
            })
            .collect(),
    )
}

pub struct Application;

impl Module for Application {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let ctx_api = ctx.clone();
        reg.api("tableau", move |_methode, _p| {
            let g = ctx_api.barre().get("/etat").unwrap_or_else(|| json!({}));
            let pronote = ou_vide(&g, "pronote");
            let meteo = ou_vide(&g, "meteo");
            let mails = g.get("mails").filter(|m| m.is_array()).cloned().unwrap_or_else(|| json!([]));
            let devoirs: Vec<Value> = pronote.get("devoirs").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|d| !d.get("fait").is_some_and(util::vrai)).take(5).collect();
            let mails: Vec<Value> = mails.as_array().cloned().unwrap_or_default().into_iter().take(5).collect();
            let (etat, _) = ctx_api.hote().etat();
            Ok(json!({
                "ok": true, "version": version_locale(&ctx_api), "givre": g.get("ok").is_some_and(util::vrai),
                "meteo": meteo.get("actuelle").cloned().unwrap_or(Value::Null), "ville": meteo.get("ville").cloned().unwrap_or(Value::Null),
                "phrase_meteo": meteo.get("phrase").cloned().unwrap_or(Value::Null),
                "prochain_cours": pronote.get("prochain_cours").cloned().unwrap_or(Value::Null),
                "devoirs": devoirs, "mails": mails,
                "telephone": telephone_affiche(g.get("telephone").unwrap_or(&Value::Null)),
                "jarvis": {"etat": etat, "micro": ctx_api.hote().micro()}
            }))
        });
        reg.outil(
            "ouvrir_application_jarvis",
            "Ouvre l'île de Jarvis en grand, en haut de l'écran (tâches, rappels, habitudes, mémoire, musique, batteries, Mon PC, paramètres), éventuellement sur une section.",
            vec![("section", Param::schema(json!({"type": "string", "enum": SECTIONS})))],
            &[],
            move |a| {
                let section = a.texte("section").unwrap_or_default();
                let section = if SECTIONS.contains(&section.as_str()) { section } else { String::new() };
                if util::reponse_ok(&util::ouvrir_ile(&ctx, &section)) {
                    Resultat::dire(format!("J'ouvre {}.", nom_section(&section)))
                } else {
                    Resultat::echec("Il faut que la barre Givre soit lancée pour ça.")
                }
            },
        );
        reg.regle(
            r"^(?:ouvre|affiche|montre)(?: moi)? (?:l'application|l'appli|l application|l appli|la fenetre|ta fenetre|le tableau de bord|ton tableau de bord|l'ile en grand|la grande ile)(?: de)?(?: jarvis)?$",
            12,
            |_, _| Some(vec![appel("ouvrir_application_jarvis", json!({}))]),
        );
        reg.regle(
            r"^(?:ouvre|affiche|montre)(?: moi)? (?:mes |ma |mon |les |la |le |l'|ta |tes )?(?P<s>taches|rappels|habitudes|copies|presse papiers|routines|memoire|souvenirs|carte mentale|batteries)$",
            25,
            |m, _| Some(vec![appel("ouvrir_application_jarvis", json!({"section": mot_vers_section(&m["s"])}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn telephone_codes_caches() {
        let tel = json!([{"type": "sms", "de": "Maman", "texte": "ton code est 482913 ok"}, {"type": "appli", "de": "Bank 123456", "texte": "x"}]);
        let r = telephone_affiche(&tel);
        assert_eq!(r[0], json!({"type": "sms", "de": "Maman", "texte": "ton code est •••• ok"}));
        assert_eq!(r[1]["de"], "Bank ••••");
        assert_eq!(telephone_affiche(&json!("rien")), Value::Null);
    }

    #[test]
    fn api_sans_barre_et_outil() {
        let (ctx, d, _) = ctx_tmp("application");
        std::fs::write(d.join("VERSION"), "1.2.3\n").unwrap();
        let mut reg = Registre::new(ctx);
        Application.installer(&mut reg);
        let t = reg.appeler_api("tableau", "GET", json!({})).unwrap().unwrap();
        assert_eq!(t["version"], "1.2.3");
        assert_eq!(t["givre"], false);
        assert_eq!(t["jarvis"], json!({"etat": "repos", "micro": false}));
        assert_eq!(t["telephone"], Value::Null);
        assert_eq!(reg.executer("ouvrir_application_jarvis", json!({"section": "taches"})).dire, "Il faut que la barre Givre soit lancée pour ça.");
        let Avant::Appels { appels, .. } = reg.avant("montre moi mes taches") else { panic!() };
        assert_eq!(appels[0].1, json!({"section": "taches"}));
        let Avant::Appels { appels, priorite } = reg.avant("Ouvre l'application Jarvis") else { panic!() };
        assert_eq!((appels[0].1.clone(), priorite), (json!({}), 12));
        let _ = std::fs::remove_dir_all(d);
    }
}
