//! `modules/capacites.py` : « Qu'est-ce que tu sais faire ? » : la liste de ce que Jarvis sait faire.
//!
//! Différence avec le Python : celui-ci regardait quels modules avaient des outils chargés (`reg.outils`). Un module
//! Rust ne voit pas le registre depuis une closure : la liste est donc celle de TOUS les modules de la table
//! (ils sont tous portés ou servis par le Python de secours).

use jarvis_registre::{Module, Registre, Resultat, appel};
use serde_json::json;

/// module -> ce qu'il permet, dit à l'oral (dans l'ordre où on le dit)
pub const PHRASES: [(&str, &str); 26] = [
    ("applis", "ouvrir et fermer tes applis"),
    ("web", "ouvrir des sites, mettre une vidéo YouTube et gérer tes onglets Chrome"),
    ("internet", "chercher sur Internet et lire une page"),
    ("givre_infos", "te dire tes devoirs, tes notes, tes cours, tes mails et la météo"),
    ("minuteurs", "lancer des minuteurs, l'alarme et le chrono"),
    ("medias", "contrôler la musique, les vidéos et le volume, même appli par appli"),
    ("deezer", "lancer de la musique sur Deezer"),
    ("discord", "lire et envoyer des messages Discord"),
    ("lecons", "te faire réviser tes leçons"),
    ("concentration", "lancer un mode concentration"),
    ("fichiers", "retrouver tes fichiers"),
    ("taches", "gérer ta liste de tâches"),
    ("rappels", "te faire des rappels"),
    ("habitudes", "suivre tes habitudes"),
    ("routines", "lancer tes routines"),
    ("memoire", "retenir des choses sur toi"),
    ("ecran", "regarder ton écran"),
    ("fenetres", "ranger tes fenêtres"),
    ("clavier", "taper du texte pour toi"),
    ("pc", "verrouiller, mettre en veille ou éteindre le PC"),
    ("telephone", "faire sonner ton téléphone"),
    ("mails", "résumer un mail"),
    ("personnalite", "changer ma façon de parler"),
    ("comptes", "t'aider à connecter Pronote, tes mails et Discord"),
    ("historique", "garder l'historique de nos conversations"),
    ("voix", "changer ma voix"),
];

/// `phrase_capacites` pour une liste de modules actifs.
pub fn phrase_capacites(actifs: &[&str]) -> String {
    let mut morceaux: Vec<String> = PHRASES.iter().filter(|(n, _)| actifs.contains(n)).map(|(_, p)| p.to_string()).collect();
    if morceaux.is_empty() {
        return "Pour l'instant, je sais surtout discuter avec toi.".into();
    }
    if morceaux.len() > 1 {
        let dernier = morceaux.pop().unwrap();
        morceaux.push(format!("et {dernier}"));
    }
    format!(
        "Je sais {}. Je peux aussi discuter, t'expliquer un cours et répondre à tes questions. Dis-moi ce que tu veux essayer !",
        morceaux.join(", ")
    )
}

pub struct Capacites;

impl Module for Capacites {
    fn installer(&self, reg: &mut Registre) {
        reg.outil(
            "ce_que_je_sais_faire",
            "Dit la liste réelle de ce que Jarvis sait faire (quand on lui demande ce qu'il sait faire, ses fonctions, ce qu'il peut faire).",
            vec![],
            &[],
            |_| {
                let tous: Vec<&str> = PHRASES.iter().map(|(n, _)| *n).collect();
                Resultat::dire(phrase_capacites(&tous))
            },
        );
        reg.regle(
            r"^(?:(?:et )?(?:qu'?\s?est ce que|qu est ce que) tu (?:sais|peux|peut|sait) faire|(?:que|qu') (?:sais|peux) tu faire|tu (?:sais|peux) faire quoi|tu sers a quoi|(?:c'est )?quoi tes (?:fonctions|capacites|pouvoirs)|(?:quelles sont )?tes (?:fonctions|capacites)|(?:dis|montre) moi (?:tout )?ce que tu (?:sais|peux) faire)(?: jarvis)?$",
            19,
            |_, _| Some(vec![appel("ce_que_je_sais_faire", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{Avant, Ctx};

    #[test]
    fn phrases() {
        assert_eq!(phrase_capacites(&[]), "Pour l'instant, je sais surtout discuter avec toi.");
        assert_eq!(
            phrase_capacites(&["voix", "applis", "pc"]),
            "Je sais ouvrir et fermer tes applis, verrouiller, mettre en veille ou éteindre le PC, et changer ma voix. Je peux aussi discuter, t'expliquer un cours et répondre à tes questions. Dis-moi ce que tu veux essayer !"
        );
        assert!(phrase_capacites(&["applis"]).starts_with("Je sais ouvrir et fermer tes applis. Je peux"));
    }

    #[test]
    fn outil_et_regle() {
        let mut reg = Registre::new(Ctx::pour_tests());
        Capacites.installer(&mut reg);
        let r = reg.executer("ce_que_je_sais_faire", json!({}));
        assert!(r.dire.starts_with("Je sais ouvrir et fermer tes applis, ouvrir des sites") && r.dire.contains(", et changer ma voix. Je peux aussi"));
        for p in ["Qu'est-ce que tu sais faire ?", "tu sais faire quoi", "C'est quoi tes fonctions"] {
            assert!(matches!(reg.avant(p), Avant::Appels { priorite: 19, .. }), "{p}");
        }
    }
}
