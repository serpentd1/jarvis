//! `modules/telephone.py` : retrouver son téléphone. L'action elle-même est faite par la barre (outil
//! `sonner_telephone` de pouvoirs.rs : il fait sonner le téléphone relié, ou ouvre « Localiser mon appareil » de
//! Google s'il n'y en a aucun) ; ici, seuls le nom d'outil et la règle vocale restent ceux du Python.

use jarvis_registre::{Ctx, Module, Registre, Resultat, appel};
use serde_json::{Value, json};
use std::time::Duration;

/// `POST /outil` de la barre : `{ok, dire, pour_ia, confirmer?}` -> un [`Resultat`] (comme pc_rust.py). Barre absente : « La barre de Jarvis ne répond pas. »
pub fn appeler_barre(ctx: &Ctx, nom: &str, args: Value) -> Resultat {
    let Some(r) = ctx.barre().post_delai("/outil", &json!({"nom": nom, "args": args}), Duration::from_secs(330)) else {
        return Resultat::echec("La barre de Jarvis ne répond pas.");
    };
    resultat_de_barre(ctx, &r)
}

fn resultat_de_barre(ctx: &Ctx, r: &Value) -> Resultat {
    let ok = r["ok"].as_bool().unwrap_or(false);
    let dire = match r["dire"].as_str().filter(|d| !d.is_empty()) {
        Some(d) => d.to_string(),
        None => if ok { "C'est fait.".into() } else { "Ça n'a pas marché.".into() },
    };
    if let Some(id) = r["confirmer"].as_i64().filter(|i| *i != 0) {
        let ctx = ctx.clone();
        return Resultat::question(dire, "D'accord, je ne touche à rien.", move || {
            match ctx.barre().post_delai("/outil/confirmer", &json!({"id": id, "oui": true}), Duration::from_secs(330)) {
                Some(r) => resultat_de_barre(&ctx, &r),
                None => Resultat::echec("La barre de Jarvis ne répond pas."),
            }
        });
    }
    let r2 = if ok { Resultat::dire(dire) } else { Resultat::echec(dire) };
    r2.avec_pour_ia(r["pour_ia"].as_str().unwrap_or(""))
}

pub struct Telephone;

impl Module for Telephone {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        reg.outil(
            "faire_sonner_telephone",
            "Aide à retrouver le téléphone perdu : ouvre la page de Google qui le fait sonner.",
            vec![],
            &[],
            move |_| appeler_barre(&ctx, "sonner_telephone", json!({})),
        );
        reg.regle(
            r"^(?:fais|fait|faire) sonner (?:mon|le) (?:telephone|portable|tel|smartphone)$|^(?:ou est|j'ai perdu|je trouve plus|je ne trouve plus|aide moi a retrouver|retrouve) (?:mon|le) (?:telephone|portable|tel|smartphone)$",
            30,
            |_, _| Some(vec![appel("faire_sonner_telephone", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Une fausse barre : repond `reponse` a une seule requete et renvoie ce qu'elle a recu.
    fn fausse_barre(port: u16, reponses: Vec<&'static str>) -> std::thread::JoinHandle<Vec<String>> {
        let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut vus = Vec::new();
            for rep in reponses {
                let (mut s, _) = l.accept().unwrap();
                let mut tampon = [0u8; 4096];
                let n = s.read(&mut tampon).unwrap();
                vus.push(String::from_utf8_lossy(&tampon[..n]).to_string());
                let _ = write!(s, "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", rep.len(), rep);
            }
            vus
        })
    }

    #[test]
    fn passe_par_la_barre() {
        let (ctx, d, _) = ctx_tmp("telephone");
        let mut reg = Registre::new(ctx.clone());
        Telephone.installer(&mut reg);
        assert_eq!(reg.executer("faire_sonner_telephone", json!({})).dire, "La barre de Jarvis ne répond pas.");
        assert!(matches!(reg.avant("Où est mon téléphone ?"), Avant::Appels { priorite: 30, .. }));
        assert!(matches!(reg.avant("fais sonner mon portable"), Avant::Appels { .. }));

        // barre qui repond : 47849 (port de test de ce lot)
        let h = fausse_barre(47849, vec![r#"{"ok":true,"dire":"Je fais sonner ton téléphone."}"#]);
        let r = reg.executer("faire_sonner_telephone", json!({}));
        assert_eq!((r.ok, r.dire.as_str()), (true, "Je fais sonner ton téléphone."));
        let vus = h.join().unwrap();
        assert!(vus[0].starts_with("POST /outil HTTP/1.0") && vus[0].contains(r#"{"args":{},"nom":"sonner_telephone"}"#) || vus[0].contains("sonner_telephone"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn confirmation_de_la_barre() {
        let (ctx, d, _) = crate::essai::ctx_tmp_cfg("telephone2", json!({"givre": {"url": "http://127.0.0.1:47847"}}));
        let h = fausse_barre(47847, vec![r#"{"ok":true,"dire":"Je le fais ?","confirmer":7}"#, r#"{"ok":true,"dire":"Fait."}"#]);
        let r = appeler_barre(&ctx, "x", json!({}));
        assert!(r.confirmer.is_some());
        assert_eq!(r.annuler, "D'accord, je ne touche à rien.");
        assert_eq!((r.confirmer.unwrap())().dire, "Fait.");
        let vus = h.join().unwrap();
        assert!(vus[1].contains("/outil/confirmer") && vus[1].contains(r#""id":7"#));
        let _ = std::fs::remove_dir_all(d);
    }
}
