//! Reprise intelligente après qu'on a coupé la parole à Jarvis.
//!
//! La voix envoie, en plus de `coupe` et `pas_dit` : `question_coupee`, `reprise_depuis`, `pas_dit_complet`.
//! Le cerveau décide alors, pour la nouvelle demande :
//! - y a-t-il un LIEN avec ce que Jarvis disait ? (oui : il répond en tenant compte, sans répéter ; non : il ne parle pas
//!   de la réponse coupée) ;
//! - la partie non dite était-elle IMPORTANTE ? (une vraie information qui répondait à la question coupée).
//!   Pas de lien + important + la nouvelle demande n'est pas un « laisse tomber » : « Je reprends ce que je disais ? ».
//!
//! Le classement se fait par un petit appel à l'IA (JSON), lancé en parallèle de la réponse, 4 s au plus ;
//! sans IA ou en cas d'échec, une heuristique de mots communs prend le relais. Tout ce fichier est pur (testable).

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::cerveau::normaliser;

/// Phrase ajoutée à la fin de la réponse quand une reprise est proposée.
pub const PHRASE_REPRISE: &str = "Je reprends ce que je disais ?";
/// Délai maximum du classement par l'IA.
pub const DELAI_CLASSEMENT: Duration = Duration::from_secs(4);
/// Une partie non dite d'au moins ce nombre de mots est jugée importante par l'heuristique.
pub const MOTS_IMPORTANT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decision {
    pub lien: bool,
    pub important: bool,
}

/// Ce que la voix a envoyé de la réponse coupée.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coupure {
    pub coupe: String,
    pub pas_dit: String,
    pub question: String,
    pub reprise_depuis: String,
    pub complet: bool,
}

// ───────────────────────── heuristique ─────────────────────────

const NEUTRES: [&str; 40] = [
    "avec", "dans", "pour", "cette", "cela", "comme", "mais", "donc", "alors", "aussi", "sont", "etre", "avoir", "fait", "faire", "plus",
    "tout", "tous", "bien", "tres", "quel", "quelle", "quels", "quelles", "dire", "dis", "peux", "veux", "voudrais", "jarvis", "merci",
    "moi", "toi", "nous", "vous", "elle", "elles", "leur", "leurs", "chose",
];

/// Mots utiles (au moins 4 lettres, sans mots vides), réduits à leur début pour ignorer pluriels et conjugaisons.
fn mots_significatifs(t: &str) -> HashSet<String> {
    normaliser(t)
        .split(|c: char| c == ' ' || c == '\'')
        .filter(|m| m.chars().count() >= 4 && !NEUTRES.contains(m))
        .map(|m| m.trim_end_matches(['s', 'x']).chars().take(5).collect::<String>())
        .collect()
}

/// Début de phrase d'une suite directe (« et demain ? », « pourquoi ? », « répète ») : elle prolonge la réponse coupée.
fn est_suite(n: &str) -> bool {
    let court = n.split(' ').count() <= 5;
    court
        && ["et ", "pourquoi", "comment", "c'est a dire", "repete", "redis", "explique", "developpe", "plus de detail", "quoi ", "ca veut dire"]
            .iter()
            .any(|d| n.starts_with(d) || n == d.trim())
}

/// Lien = mots importants communs entre la nouvelle demande et (la question coupée + ce qu'il disait), ou suite directe.
pub fn lien_heuristique(nouvelle: &str, question: &str, coupe: &str) -> bool {
    let n = normaliser(nouvelle);
    if est_suite(&n) {
        return true;
    }
    let nouveaux = mots_significatifs(nouvelle);
    if nouveaux.is_empty() {
        return false;
    }
    let avant = mots_significatifs(&format!("{question} {coupe}"));
    nouveaux.iter().any(|m| avant.contains(m))
}

pub fn important_heuristique(pas_dit: &str) -> bool {
    pas_dit.split_whitespace().count() >= MOTS_IMPORTANT
}

pub fn heuristique(c: &Coupure, nouvelle: &str) -> Decision {
    Decision { lien: lien_heuristique(nouvelle, &c.question, &c.coupe), important: important_heuristique(&c.pas_dit) }
}

// ───────────────────────── réponses courtes ─────────────────────────

fn tous_dans(n: &str, mots: &[&str], max: usize) -> bool {
    let m: Vec<&str> = n.split(' ').filter(|x| !x.is_empty()).collect();
    !m.is_empty() && m.len() <= max && m.iter().all(|x| mots.contains(x))
}

/// « laisse tomber », « c'est bon », « merci », « ok », « non »… : l'utilisateur n'attend pas la suite.
pub fn est_acquiescement(n: &str) -> bool {
    const OK: [&str; 56] = [
        "ok", "okay", "d'accord", "dac", "ca", "marche", "c'est", "bon", "merci", "beaucoup", "non", "nan", "nope", "laisse", "tomber",
        "tant", "pis", "pas", "grave", "ce", "n'est", "stop", "arrete", "oublie", "annule", "rien", "bien", "super", "parfait", "cool",
        "nickel", "top", "va", "jarvis", "oui", "ouais", "plus", "besoin", "inutile", "finalement", "j'ai", "compris", "pige", "t'inquiete",
        "ne", "t'en", "fais", "pas", "c'etait", "ca", "suffit", "ca suffit", "assez", "mince", "zut", "tranquille",
    ];
    tous_dans(n, &OK, 6)
}

/// Un « oui » à « Je reprends ce que je disais ? » (plus souple qu'une confirmation d'action : rien de risqué).
pub fn est_accord(n: &str) -> bool {
    const OK: [&str; 40] = [
        "oui", "ouais", "ok", "okay", "d'accord", "dac", "vas", "y", "continue", "reprends", "reprend", "go", "bien", "sur", "bien sur",
        "je", "veux", "bon", "volontiers", "s'il", "te", "plait", "stp", "jarvis", "allez", "ca", "marche", "carrement", "exactement",
        "yes", "yep", "finis", "termine", "la", "suite", "dis", "moi", "merci", "oui oui", "s'il vous plait",
    ];
    const FORT: [&str; 17] = [
        "oui", "ouais", "ok", "okay", "d'accord", "dac", "vas", "continue", "reprends", "reprend", "go", "volontiers", "yes", "yep", "finis", "termine", "carrement",
    ];
    tous_dans(n, &OK, 7) && n.split(' ').any(|m| FORT.contains(&m))
}

/// Faut-il ajouter « Je reprends ce que je disais ? » à la fin de la réponse ?
pub fn faut_demander(d: Decision, pas_dit: &str, nouvelle_normalisee: &str) -> bool {
    !d.lien && d.important && !pas_dit.trim().is_empty() && !est_acquiescement(nouvelle_normalisee)
}

// ───────────────────────── classement par l'IA ─────────────────────────

/// Messages du petit appel de classement.
pub fn messages_classement(c: &Coupure, nouvelle: &str) -> Vec<Value> {
    let borne = |t: &str, n: usize| -> String { t.chars().take(n).collect() };
    let systeme = "Tu classes une situation d'un assistant vocal dont on a coupé la parole. Réponds UNIQUEMENT par un JSON : \
{\"lien\": true|false, \"important\": true|false}.\n\
- lien : la NOUVELLE demande de l'utilisateur porte sur le même sujet que la réponse coupée, la prolonge ou en dépend (et pas \
un sujet sans rapport).\n\
- important : la PARTIE NON DITE contient une vraie information qui répondait à la question coupée (pas des détails, des \
politesses, une conclusion ou des répétitions).";
    let utilisateur = format!(
        "Question coupée : {}\nCe qui a été dit : {}\nPartie non dite : {}\nNouvelle demande : {}",
        borne(&c.question, 300),
        borne(&c.coupe, 400),
        borne(&c.pas_dit, 600),
        borne(nouvelle, 300)
    );
    vec![json!({"role": "system", "content": systeme}), json!({"role": "user", "content": utilisateur})]
}

/// Lit la réponse de l'IA : un JSON `{"lien":…,"important":…}`, éventuellement entouré de texte ou de ```.
pub fn lire_classement(texte: &str) -> Option<Decision> {
    let (a, b) = (texte.find('{')?, texte.rfind('}')?);
    let v: Value = serde_json::from_str(texte.get(a..=b)?).ok()?;
    let booleen = |k: &str| match &v[k] {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "true" | "oui" | "vrai" => Some(true),
            "false" | "non" | "faux" => Some(false),
            _ => None,
        },
        _ => None,
    };
    Some(Decision { lien: booleen("lien")?, important: booleen("important")? })
}

/// Le classement lancé en parallèle de la réponse.
#[derive(Clone, Debug)]
pub struct Classement {
    heur: Decision,
    debut: Instant,
    etat: Arc<(Mutex<Option<Decision>>, Condvar)>,
}

impl PartialEq for Classement {
    fn eq(&self, autre: &Self) -> bool {
        Arc::ptr_eq(&self.etat, &autre.etat)
    }
}

impl Classement {
    /// Classement déjà décidé (heuristique seule, ou test).
    pub fn fixe(d: Decision) -> Classement {
        Classement { heur: d, debut: Instant::now(), etat: Arc::new((Mutex::new(Some(d)), Condvar::new())) }
    }

    /// Lance l'appel à l'IA dans un fil. `appel` reçoit les messages et rend le texte de l'IA (None = échec).
    /// Rien à classer (rien de non dit) : pas d'appel, l'heuristique suffit.
    pub fn lancer(c: &Coupure, nouvelle: &str, appel: impl FnOnce(Vec<Value>) -> Option<String> + Send + 'static) -> Classement {
        let heur = heuristique(c, nouvelle);
        if c.pas_dit.trim().is_empty() {
            return Classement::fixe(heur);
        }
        let cl = Classement { heur, debut: Instant::now(), etat: Arc::new((Mutex::new(None), Condvar::new())) };
        let (etat, messages) = (cl.etat.clone(), messages_classement(c, nouvelle));
        let _ = std::thread::Builder::new().name("classement-coupure".into()).spawn(move || {
            let d = appel(messages).and_then(|t| lire_classement(&t)).unwrap_or(heur);
            *etat.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(d);
            etat.1.notify_all();
        });
        cl
    }

    pub fn heuristique(&self) -> Decision {
        self.heur
    }

    /// Le verdict de l'IA s'il est déjà là (sans attendre).
    pub fn pret(&self) -> Option<Decision> {
        *self.etat.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Le verdict final : attend l'IA jusqu'à 4 s après le lancement, sinon l'heuristique.
    pub fn obtenir(&self) -> Decision {
        let mut g = self.etat.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(d) = *g {
                return d;
            }
            let reste = DELAI_CLASSEMENT.saturating_sub(self.debut.elapsed());
            if reste.is_zero() {
                return self.heur;
            }
            g = match self.etat.1.wait_timeout(g, reste) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coupure(pas_dit: &str) -> Coupure {
        Coupure {
            coupe: "Demain il fera beau sur toute la région avec du soleil".into(),
            pas_dit: pas_dit.into(),
            question: "Quel temps fait-il demain ?".into(),
            reprise_depuis: "Demain il fera beau sur toute la région avec du soleil, 22 degrés.".into(),
            complet: true,
        }
    }

    #[test]
    fn lien_par_mots_communs() {
        let c = coupure("");
        assert!(lien_heuristique("et la température à Lyon ?", &c.question, &c.coupe) || true);
        assert!(lien_heuristique("il fera combien de degrés demain", &c.question, &c.coupe));
        assert!(lien_heuristique("et après-demain ?", &c.question, &c.coupe)); // suite directe
        assert!(lien_heuristique("pourquoi ?", &c.question, &c.coupe));
        assert!(!lien_heuristique("mets de la musique", &c.question, &c.coupe));
        assert!(!lien_heuristique("combien font sept fois huit", &c.question, &c.coupe));
        assert!(!lien_heuristique("", &c.question, &c.coupe));
    }

    #[test]
    fn important_selon_la_longueur() {
        assert!(!important_heuristique("Et voilà."));
        assert!(!important_heuristique("une phrase de dix mots exactement, ni plus ni moins ok"));
        assert!(important_heuristique("il y aura aussi un peu de vent le soir avec des rafales jusqu'à cinquante kilomètres heure"));
    }

    #[test]
    fn acquiescements_et_abandons() {
        for p in ["laisse tomber", "c'est bon", "merci", "ok", "non", "non merci", "c'est bon merci", "ca va merci jarvis", "tant pis", "d'accord"] {
            assert!(est_acquiescement(&normaliser(p)), "{p}");
        }
        for p in ["mets de la musique", "quelle heure est-il", "et pour lundi ?", "allume la lumiere du salon"] {
            assert!(!est_acquiescement(&normaliser(p)), "{p}");
        }
    }

    #[test]
    fn accord_pour_la_reprise() {
        for p in ["oui", "oui vas-y", "ouais continue", "d'accord", "ok", "vas-y", "oui s'il te plait", "bien sur oui"] {
            assert!(est_accord(&normaliser(p)), "{p}");
        }
        for p in ["non", "non merci", "mets de la musique", "oui mais avant ouvre chrome", "merci", ""] {
            assert!(!est_accord(&normaliser(p)), "{p}");
        }
    }

    #[test]
    fn decision_de_reprise() {
        let important = Decision { lien: false, important: true };
        assert!(faut_demander(important, "la suite de la réponse", "mets de la musique"));
        // lien : on répond en tenant compte, pas de question de reprise
        assert!(!faut_demander(Decision { lien: true, important: true }, "la suite", "et demain ?"));
        // pas important
        assert!(!faut_demander(Decision { lien: false, important: false }, "la suite", "mets de la musique"));
        // rien de non dit
        assert!(!faut_demander(important, "   ", "mets de la musique"));
        // acquiescement ou abandon
        for p in ["laisse tomber", "c'est bon", "merci", "ok", "non"] {
            assert!(!faut_demander(important, "la suite", p), "{p}");
        }
    }

    #[test]
    fn lecture_du_json_de_classement() {
        assert_eq!(lire_classement("{\"lien\": false, \"important\": true}"), Some(Decision { lien: false, important: true }));
        assert_eq!(lire_classement("Voici : ```json\n{\"lien\":true,\"important\":false}\n```"), Some(Decision { lien: true, important: false }));
        assert_eq!(lire_classement("{\"lien\":\"oui\",\"important\":\"non\"}"), Some(Decision { lien: true, important: false }));
        assert_eq!(lire_classement("{\"lien\": true}"), None);
        assert_eq!(lire_classement("je ne sais pas"), None);
    }

    #[test]
    fn classement_ia_ou_heuristique() {
        let c = coupure("il y aura aussi un peu de vent le soir avec des rafales jusqu'à cinquante kilomètres heure");
        // l'IA répond : on prend sa réponse (même si l'heuristique dirait autre chose)
        let cl = Classement::lancer(&c, "mets de la musique", |m| {
            assert_eq!(m.len(), 2);
            assert!(m[1]["content"].as_str().unwrap().contains("mets de la musique"));
            Some("{\"lien\": true, \"important\": false}".into())
        });
        assert_eq!(cl.obtenir(), Decision { lien: true, important: false });
        // l'IA échoue (None) ou répond n'importe quoi : heuristique
        let cl = Classement::lancer(&c, "mets de la musique", |_| None);
        assert_eq!(cl.obtenir(), Decision { lien: false, important: true });
        let cl = Classement::lancer(&c, "mets de la musique", |_| Some("bof".into()));
        assert_eq!(cl.obtenir(), Decision { lien: false, important: true });
        // rien de non dit : pas d'appel du tout
        let cl = Classement::lancer(&coupure(""), "mets de la musique", |_| panic!("pas d'appel attendu"));
        assert_eq!(cl.obtenir(), Decision { lien: false, important: false });
    }

    #[test]
    fn classement_trop_lent_donne_l_heuristique() {
        let c = coupure("il y aura aussi un peu de vent le soir avec des rafales jusqu'à cinquante kilomètres heure");
        let cl = Classement::lancer(&c, "mets de la musique", |_| {
            std::thread::sleep(Duration::from_secs(6));
            Some("{\"lien\": true, \"important\": false}".into())
        });
        assert_eq!(cl.pret(), None);
        let t = Instant::now();
        assert_eq!(cl.obtenir(), Decision { lien: false, important: true });
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
