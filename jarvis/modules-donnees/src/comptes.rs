//! `modules/comptes.py` : assistant pour connecter ses comptes (Pronote, mails, Discord), pas à pas et à la voix.
//! « Suivant » passe à l'étape suivante, « répète » la redit, « stop » arrête.

use crate::util::{self, epoch, ou_vide};
use jarvis_registre::{Module, Param, Registre, Resultat, appel, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock};

const PRONOTE: [&str; 4] = [
    "Pour Pronote : ouvre Pronote dans ton navigateur, en passant par ton ENT si tu en as un, et connecte-toi comme d'habitude.",
    "En haut de Pronote, clique sur l'icône du QR code, celle de l'application mobile. Choisis un code à 4 chiffres de ton choix : le QR code s'affiche.",
    "Fais Windows plus Majuscule plus S, et sélectionne le QR code pour le copier.",
    "Dans la page Comptes de l'île, clique sur « Coller le QR code », tape ton code à 4 chiffres, puis « Se connecter ». Quand le point devient vert, c'est bon !",
];
const MAILS: [&str; 3] = [
    "Pour tes mails : dans la page Comptes de l'île, carte « Mails et agenda ».",
    "Si tu as Gmail, clique sur « Se connecter avec Google ». Pour Hotmail ou Outlook, clique sur « Ajouter Hotmail ». Une page de connexion s'ouvre dans ton navigateur.",
    "Connecte-toi et accepte. Si Google dit « Google n'a pas validé cette application », clique sur Paramètres avancés, puis Accéder à. Ensuite ton adresse apparaît dans la carte.",
];
const DISCORD: [&str; 3] = [
    "Pour Discord, il n'y a pas de mot de passe à donner : je lis les notifications Windows de Discord.",
    "Dans Discord, va dans Paramètres utilisateur, Notifications, et active les notifications sur le bureau.",
    "Dans les paramètres de Windows, Système, Notifications : vérifie que Discord est autorisé. Pour répondre à tes messages, il faut aussi l'extension Chrome de Jarvis : dis « installe l'extension ».",
];

fn etapes(service: &str) -> &'static [&'static str] {
    match service {
        "pronote" => &PRONOTE,
        "mails" => &MAILS,
        _ => &DISCORD,
    }
}

fn nom_service(s: &str) -> &'static str {
    match s {
        "pronote" => "Pronote",
        "mails" => "tes mails",
        _ => "Discord",
    }
}

fn re(cell: &'static OnceLock<Regex>, motif: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(motif).unwrap())
}

fn re_suivant() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^(?:(?:ok |d'accord |c'est bon |voila )?(?:suivant|suivante|etape suivante|apres|et apres|ensuite|c'est fait|j'ai fait|fait|je l'ai fait|c'est bon|ok|d'accord|voila|continue)(?: jarvis)?)$")
}
fn re_repete() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^(?:repete|tu peux repeter|redis|quoi|hein|j'ai pas compris)(?: jarvis| s'il te plait| stp)?$")
}
fn re_stop() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^(?:stop|arrete|c'est bon merci|laisse tomber|annule|fini|termine|j'ai fini)(?: jarvis)?$")
}
fn re_mails() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\b(?:mail|mails|gmail|hotmail|outlook|courriel|google)\b")
}
fn re_comptes() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\bcomptes?\b")
}

/// `service_de` : « pronote », « mails », « discord » ou « ».
pub fn service_de(texte: &str) -> &'static str {
    let t = normaliser(texte);
    if t.contains("pronote") {
        "pronote"
    } else if re_mails().is_match(&t) {
        "mails"
    } else if t.contains("discord") {
        "discord"
    } else {
        ""
    }
}

/// `deja_connectes` : (connectés, à faire) d'après l'état de la barre.
pub fn deja_connectes(etat: &Value) -> (Vec<&'static str>, Vec<&'static str>) {
    let (mut ok, mut a_faire) = (Vec::new(), Vec::new());
    let p = ou_vide(etat, "pronote");
    if !p.get("desactive").is_some_and(util::vrai) {
        if p.get("connecte").is_some_and(util::vrai) && !p.get("erreur").is_some_and(util::vrai) {
            ok.push("pronote");
        } else {
            a_faire.push("pronote");
        }
    }
    let m = etat.get("mails").filter(|m| m.is_object());
    if !m.is_some_and(|m| m.get("desactive").is_some_and(util::vrai)) {
        if m.is_some_and(|m| !m.get("connecte").map_or(true, util::vrai)) {
            a_faire.push("mails");
        } else {
            ok.push("mails");
        }
    }
    a_faire.push("discord");
    (ok, a_faire)
}

struct Guide {
    services: Vec<&'static str>,
    i: usize,
    etape: usize,
    derniere: f64,
}

impl Guide {
    fn dire_etape(&self) -> String {
        let liste = etapes(self.services[self.i]);
        let fin = if self.etape < liste.len() - 1 || self.i < self.services.len() - 1 {
            " Dis « suivant » quand c'est fait."
        } else {
            " Et voilà, c'était la dernière étape !"
        };
        format!("Étape {} sur {}. {}{}", self.etape + 1, liste.len(), liste[self.etape], fin)
    }
}

pub struct Comptes;

impl Module for Comptes {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let guide: Arc<Mutex<Option<Guide>>> = Arc::new(Mutex::new(None));

        let g = guide.clone();
        reg.intercepteur(move |_texte, n| {
            let mut verrou = g.lock().unwrap();
            let guide = verrou.as_mut()?;
            if epoch() - guide.derniere > 600.0 {
                *verrou = None; // abandonné depuis 10 min
                return None;
            }
            if re_stop().is_match(n) {
                *verrou = None;
                return Some("D'accord, on arrête. Redis-moi « aide-moi à connecter mes comptes » quand tu veux.".into());
            }
            if re_repete().is_match(n) {
                guide.derniere = epoch();
                return Some(guide.dire_etape());
            }
            if !re_suivant().is_match(n) {
                return None; // autre chose : Jarvis répond normalement
            }
            guide.derniere = epoch();
            guide.etape += 1;
            if guide.etape >= etapes(guide.services[guide.i]).len() {
                guide.i += 1;
                guide.etape = 0;
                if guide.i >= guide.services.len() {
                    *verrou = None;
                    return Some("C'est tout ! Regarde la page Comptes : un point vert veut dire que c'est connecté.".into());
                }
            }
            Some(guide.dire_etape())
        });

        let g = guide.clone();
        reg.outil(
            "aide_comptes",
            "Guide pas à pas l'utilisateur pour connecter ses comptes à Jarvis (Pronote, mails Gmail ou Hotmail, Discord) : ouvre la page Comptes de l'île et donne une étape à la fois.",
            vec![("service", Param::schema(json!({"type": "string", "enum": ["", "pronote", "mails", "discord"], "description": "vide = tous ceux qui ne sont pas encore connectés"})))],
            &[],
            move |a| {
                let service = service_de(&a.texte("service").unwrap_or_default());
                let etat = ctx.barre().get("/etat").unwrap_or_else(|| json!({}));
                util::ouvrir_ile(&ctx, "comptes");
                let mut intro = String::new();
                let services: Vec<&'static str> = if !service.is_empty() {
                    vec![service]
                } else {
                    let (ok, a_faire) = if etat.get("ok").is_some_and(util::vrai) { deja_connectes(&etat) } else { (vec![], vec!["pronote", "mails", "discord"]) };
                    if !ok.is_empty() {
                        intro = format!("Déjà connectés : {}. ", ok.iter().map(|s| nom_service(s)).collect::<Vec<_>>().join(" et "));
                    }
                    a_faire
                };
                let nouveau = Guide { services, i: 0, etape: 0, derniere: epoch() };
                let liste = nouveau.services.iter().map(|s| nom_service(s)).collect::<Vec<_>>().join(" puis ");
                let etape = nouveau.dire_etape();
                *g.lock().unwrap() = Some(nouveau);
                Resultat::dire(format!("{intro}J'ouvre la page Comptes de l'île et je te guide pour {liste}. {etape}"))
            },
        );
        reg.regle(
            r"^(?:aide moi a |comment (?:je |on )?(?:fais |fait )?(?:pour )?|je veux |j'aimerais |ou (?:est ce que )?(?:je |on )?(?:dois |peux )?(?:me )?)(?:connecter|connecte|relier|lier|ajouter)(?: moi)?(?: (?:mon |ma |mes |le |la |les |a |au |sur ))?(?P<s>.*?)(?: a jarvis| sur jarvis| dans jarvis)?$",
            22,
            |m, _| {
                let s = m.name("s").map_or("", |g| g.as_str());
                (s.is_empty() || !service_de(s).is_empty() || re_comptes().is_match(s)).then(|| vec![appel("aide_comptes", json!({"service": s}))])
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn services() {
        assert_eq!(service_de("Mes mails Gmail"), "mails");
        assert_eq!(service_de("PRONOTE"), "pronote");
        assert_eq!(service_de("discord"), "discord");
        assert_eq!(service_de("le frigo"), "");
        let (ok, a_faire) = deja_connectes(&json!({"ok": true, "pronote": {"connecte": true}, "mails": {"connecte": false}}));
        assert_eq!((ok, a_faire), (vec!["pronote"], vec!["mails", "discord"]));
        let (ok, a_faire) = deja_connectes(&json!({"pronote": {"desactive": true}, "mails": {"desactive": true}}));
        assert_eq!((ok.len(), a_faire), (0, vec!["discord"]));
    }

    #[test]
    fn guide_pas_a_pas() {
        let (ctx, d, _) = ctx_tmp("comptes");
        let mut reg = Registre::new(ctx);
        Comptes.installer(&mut reg);
        assert_eq!(reg.avant("suivant"), Avant::Rien, "pas de guide en cours");
        let r = reg.executer("aide_comptes", json!({"service": "discord"}));
        assert_eq!(
            r.dire,
            "J'ouvre la page Comptes de l'île et je te guide pour Discord. Étape 1 sur 3. Pour Discord, il n'y a pas de mot de passe à donner : je lis les notifications Windows de Discord. Dis « suivant » quand c'est fait."
        );
        assert_eq!(reg.avant("Répète !"), Avant::Dire("Étape 1 sur 3. Pour Discord, il n'y a pas de mot de passe à donner : je lis les notifications Windows de Discord. Dis « suivant » quand c'est fait.".into()));
        assert_eq!(reg.avant("autre chose de normal"), Avant::Rien);
        let Avant::Dire(d2) = reg.avant("c'est fait") else { panic!() };
        assert!(d2.starts_with("Étape 2 sur 3."));
        let Avant::Dire(d3) = reg.avant("suivant") else { panic!() };
        assert!(d3.starts_with("Étape 3 sur 3.") && d3.ends_with("Et voilà, c'était la dernière étape !"));
        assert_eq!(reg.avant("suivant"), Avant::Dire("C'est tout ! Regarde la page Comptes : un point vert veut dire que c'est connecté.".into()));
        assert_eq!(reg.avant("suivant"), Avant::Rien);
        // sans service et barre absente : les trois, dans l'ordre
        let r = reg.executer("aide_comptes", json!({}));
        assert!(r.dire.starts_with("J'ouvre la page Comptes de l'île et je te guide pour Pronote puis tes mails puis Discord. Étape 1 sur 4."));
        assert_eq!(reg.avant("stop"), Avant::Dire("D'accord, on arrête. Redis-moi « aide-moi à connecter mes comptes » quand tu veux.".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn regle() {
        let (ctx, d, _) = ctx_tmp("comptes2");
        let mut reg = Registre::new(ctx);
        Comptes.installer(&mut reg);
        let Avant::Appels { appels, priorite } = reg.avant("Comment je connecte Pronote ?") else { panic!() };
        assert_eq!((appels[0].0.as_str(), priorite), ("aide_comptes", 22));
        assert_eq!(appels[0].1["service"], "pronote");
        assert!(matches!(reg.avant("aide-moi à connecter mes comptes"), Avant::Appels { .. }));
        assert_eq!(reg.avant("aide-moi à connecter la télé"), Avant::Rien);
        let _ = std::fs::remove_dir_all(d);
    }
}
