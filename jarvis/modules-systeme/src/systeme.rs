//! Petites commandes du PC : heure, date, verrouiller, couper le micro, eteindre Jarvis, pause d'ecoute.
//! Port de `modules/systeme.py`. Verrouiller passe par la barre (`alimentation_pc`), avec la serrure de
//! Windows en secours si la barre ne repond pas.

use crate::barre;
use jarvis_registre::temps::{JOURS, MOIS, maintenant};
use jarvis_registre::{Module, Param, Registre, Resultat, appel};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

pub fn phrase_heure(heure: u16, minute: u16) -> String {
    let s = if heure > 1 { "s" } else { "" };
    let m = if minute > 0 { format!(" {minute:02}") } else { String::new() };
    format!("Il est {heure} heure{s}{m}.")
}

pub fn phrase_date(jour_semaine: u16, jour: u16, mois: u16, annee: u16) -> String {
    let j = if jour > 1 { jour.to_string() } else { "1er".to_string() };
    format!("Nous sommes le {} {j} {} {annee}.", JOURS[jour_semaine as usize], MOIS[mois as usize - 1])
}

/// Verrouille la session Windows (`LockWorkStation`), sans la barre.
pub fn verrouiller_local() {
    unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() };
}

pub struct Systeme {
    /// Duree d'une « minute » de pause d'ecoute (60 s ; plus courte dans les tests).
    minute: Duration,
    verrouiller: Arc<dyn Fn() + Send + Sync>,
}

impl Systeme {
    pub fn reel() -> Systeme {
        Systeme { minute: Duration::from_secs(60), verrouiller: Arc::new(verrouiller_local) }
    }
    pub fn pour_tests(minute: Duration, verrouiller: Arc<dyn Fn() + Send + Sync>) -> Systeme {
        Systeme { minute, verrouiller }
    }
}

impl Module for Systeme {
    fn installer(&self, reg: &mut Registre) {
        reg.outil("dire_heure", "Donne l'heure qu'il est.", vec![], &[], |_| {
            let m = maintenant();
            Resultat::dire(phrase_heure(m.heure, m.minute))
        });
        reg.outil("dire_date", "Donne la date du jour.", vec![], &[], |_| {
            let m = maintenant();
            Resultat::dire(phrase_date(m.jour_semaine, m.jour, m.mois, m.annee))
        });

        let (ctx, v) = (reg.ctx(), self.verrouiller.clone());
        reg.outil("verrouiller_pc", "Verrouille l'ordinateur (écran de connexion).", vec![], &[], move |_| {
            // la barre verrouille ; si elle ne repond pas, on le fait nous-memes
            match barre::appeler_brut(&ctx, "alimentation_pc", &json!({"action": "verrouiller"})) {
                Some(_) => {}
                None => v(),
            }
            Resultat::dire("Je verrouille l'ordinateur.")
        });

        let ctx = reg.ctx();
        reg.outil("couper_micro", "Coupe le micro de Jarvis (il n'écoute plus « Hey Jarvis »).", vec![], &[], move |_| {
            ctx.hote().definir_micro(false);
            Resultat::dire("Je coupe mon micro. Rallume-le depuis l'île ou l'icône près de l'horloge.")
        });

        let ctx = reg.ctx();
        reg.outil("eteindre_jarvis", "Éteint complètement Jarvis.", vec![], &[], move |_| {
            let ctx = ctx.clone();
            Resultat::question("Tu veux vraiment que je m'éteigne ?", "D'accord, je reste là.", move || {
                ctx.hote().quitter();
                Resultat::dire("À plus tard !")
            })
        });

        reg.regle(r"^(?:quelle heure (?:est il|il est)|il est quelle heure|l'heure|donne moi l'heure|t'as l'heure)$", 5, |_, _| Some(vec![appel("dire_heure", json!({}))]));
        reg.regle(
            r"^(?:on est (?:le )?quel jour|quel jour (?:on est|sommes nous|est on)|c'est quoi la date|quelle est la date|la date)$",
            5,
            |_, _| Some(vec![appel("dire_date", json!({}))]),
        );
        reg.regle(r"^(?:verrouille|bloque)(?: l'ordinateur| le pc| l'ordi| mon pc| la session)$", 5, |_, _| Some(vec![appel("verrouiller_pc", json!({}))]));
        reg.regle(r"^(?:coupe|desactive|eteins) (?:ton|le) micro$", 5, |_, _| Some(vec![appel("couper_micro", json!({}))]));
        reg.regle(
            r"^(?:(?:non|bon|ok|alors|allez) )?(?:eteins toi|desactive toi|arrete toi|quitte|va te coucher|au revoir jarvis)(?: jarvis)?$",
            5,
            |_, _| Some(vec![appel("eteindre_jarvis", json!({}))]),
        );

        // « Mets-toi en pause » : il n'ecoute plus « Hey Jarvis » pendant quelques minutes, puis revient tout seul.
        let (ctx, minute) = (reg.ctx(), self.minute);
        reg.outil(
            "pause_ecoute",
            "Met Jarvis en pause : il n'écoute plus « Hey Jarvis » pendant N minutes (10 par défaut).",
            vec![("minutes", Param::schema(json!({"type": "integer", "description": "durée de la pause en minutes"})))],
            &[],
            move |a| {
                let n = a.entier("minutes").map(|n| n.clamp(1, 240)).unwrap_or(10);
                ctx.hote().definir_micro(false);
                let c = ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(minute * n as u32);
                    c.hote().definir_micro(true);
                });
                let s = if n > 1 { "s" } else { "" };
                Resultat::dire(format!("Je me mets en pause {n} minute{s}. Je réécoute ensuite tout seul."))
            },
        );
        reg.regle(
            r"^(?:(?:non|bon|ok|alors) )?(?:mets toi en pause|fais une pause|arrete d'ecouter|arrete d ecouter|n'ecoute plus|n ecoute plus|ecoute plus)(?: jarvis)?(?: (?:pendant|pour) (?P<n>\d+) minutes?)?$",
            5,
            |m, _| {
                let n = m.name("n").and_then(|g| g.as_str().parse::<i64>().ok()).unwrap_or(10);
                Some(vec![appel("pause_ecoute", json!({"minutes": n}))])
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::barre::faux;
    use jarvis_registre::{Avant, Ctx, Hote, HoteMuet, Pont};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn ctx_avec(hote: Arc<HoteMuet>, port_barre: u16) -> Ctx {
        let tmp = std::env::temp_dir().join("jarvis-systeme-tests");
        Ctx::nouveau(json!({"givre": {"url": format!("http://127.0.0.1:{port_barre}")}}), tmp.clone(), tmp, hote, Arc::new(Pont::new()))
    }

    #[test]
    fn phrases() {
        assert_eq!(phrase_heure(1, 0), "Il est 1 heure.");
        assert_eq!(phrase_heure(14, 5), "Il est 14 heures 05.");
        assert_eq!(phrase_date(5, 1, 11, 2026), "Nous sommes le samedi 1er novembre 2026.");
        assert_eq!(phrase_date(4, 27, 11, 2026), "Nous sommes le vendredi 27 novembre 2026.");
    }

    #[test]
    fn micro_et_pause_ecoute() {
        let hote = Arc::new(HoteMuet::default());
        hote.definir_micro(true);
        let mut reg = Registre::new(ctx_avec(hote.clone(), 47829));
        Systeme::pour_tests(Duration::from_millis(20), Arc::new(|| {})).installer(&mut reg);
        assert!(reg.executer("couper_micro", json!({})).dire.starts_with("Je coupe mon micro."));
        assert!(!hote.micro());
        hote.definir_micro(true);
        let r = reg.executer("pause_ecoute", json!({"minutes": 1}));
        assert_eq!(r.dire, "Je me mets en pause 1 minute. Je réécoute ensuite tout seul.");
        assert!(!hote.micro());
        std::thread::sleep(Duration::from_millis(400));
        assert!(hote.micro(), "le micro revient tout seul");
        assert!(reg.executer("pause_ecoute", json!({"minutes": 999})).dire.contains("240 minutes"));
        assert!(reg.executer("pause_ecoute", json!({})).dire.contains("10 minutes"));
    }

    #[test]
    fn eteindre_jarvis_demande_confirmation() {
        let hote = Arc::new(HoteMuet::default());
        let mut reg = Registre::new(ctx_avec(hote, 47829));
        Systeme::pour_tests(Duration::from_millis(20), Arc::new(|| {})).installer(&mut reg);
        let r = reg.executer("eteindre_jarvis", json!({}));
        assert_eq!(r.dire, "Tu veux vraiment que je m'éteigne ?");
        assert_eq!(r.annuler, "D'accord, je reste là.");
        let oui = r.confirmer.expect("une question");
        assert_eq!(oui().dire, "À plus tard !");
    }

    #[test]
    fn verrouiller_passe_par_la_barre_sinon_secours() {
        let n = Arc::new(AtomicU32::new(0));
        let n2 = n.clone();
        let faux_verrou: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        });
        // barre presente : elle recoit alimentation_pc/verrouiller, pas de secours
        let barre = faux::demarrer(47821, vec![("/outil", json!({"ok": true, "dire": "Je verrouille le PC."}))]);
        let mut reg = Registre::new(ctx_avec(Arc::new(HoteMuet::default()), 47821));
        Systeme::pour_tests(Duration::from_millis(20), faux_verrou.clone()).installer(&mut reg);
        assert_eq!(reg.executer("verrouiller_pc", json!({})).dire, "Je verrouille l'ordinateur.");
        assert_eq!(barre.requetes.lock().unwrap()[0], ("/outil".to_string(), json!({"nom": "alimentation_pc", "args": {"action": "verrouiller"}})));
        assert_eq!(n.load(Ordering::SeqCst), 0);
        // barre absente (port sans ecoute) : secours
        let mut reg2 = Registre::new(ctx_avec(Arc::new(HoteMuet::default()), 47828));
        Systeme::pour_tests(Duration::from_millis(20), faux_verrou).installer(&mut reg2);
        assert_eq!(reg2.executer("verrouiller_pc", json!({})).dire, "Je verrouille l'ordinateur.");
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn regles() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Systeme::pour_tests(Duration::from_millis(20), Arc::new(|| {})).installer(&mut reg);
        let nom = |p: &str| match reg.avant(p) {
            Avant::Appels { appels, .. } => format!("{} {}", appels[0].0, appels[0].1),
            _ => "rien".into(),
        };
        assert_eq!(nom("Quelle heure est-il ?"), "dire_heure {}");
        assert_eq!(nom("c'est quoi la date"), "dire_date {}");
        assert_eq!(nom("Verrouille mon PC"), "verrouiller_pc {}");
        assert_eq!(nom("coupe le micro"), "couper_micro {}");
        assert_eq!(nom("ok éteins-toi Jarvis"), "eteindre_jarvis {}");
        assert_eq!(nom("mets-toi en pause"), "pause_ecoute {\"minutes\":10}");
        assert_eq!(nom("arrête d'écouter pendant 20 minutes"), "pause_ecoute {\"minutes\":20}");
        assert_eq!(nom("raconte une blague"), "rien");
    }
}
