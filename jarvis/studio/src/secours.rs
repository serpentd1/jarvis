//! Le répondeur de secours : répond SANS IA quand aucun fournisseur ne répond.
//! Il sait répondre aux questions sur Jarvis (via le pont), à quelques commandes simples (heure, date, aide…),
//! et sinon dit clairement quoi faire. Jamais de page vide, jamais d'erreur brute.

use serde_json::Value;

use crate::fournisseurs::Fournisseur;
use crate::pont_jarvis::{Pont, sans_accents};
use crate::stockage;

pub fn repondre(
    question: &str,
    pont: &Pont,
    fournisseurs: &[Box<dyn Fournisseur>],
    essayes: &[String],
    deja_lu: &[(String, String)],
) -> String {
    let q = sans_accents(&question.to_lowercase());
    let a = |mots: &[&str]| mots.iter().any(|m| q.contains(m));
    let mut r = String::from("*Répondeur de secours (sans IA).*\n\n");

    // 1. des questions sur Jarvis : réponses par le pont
    let sur_jarvis = a(&["jarvis", "bot", "memoire", "tache", "rappel", "habitude", "routine", "musique", "batterie", "appareil", "mon pc", "ordinateur", "tourne", "historique", "module", "etat", "statut"]);
    if sur_jarvis {
        let etat = pont.etat();
        if !etat.connecte {
            r.push_str(&format!(
                "Je ne peux pas interroger Jarvis : il n'est pas connecté ({}).\n\n**Que faire :** lance Jarvis (Lancer-Jarvis.bat), puis repose ta question. Le voyant en haut passera au vert tout seul.\n",
                etat.raison
            ));
        } else {
            let mut lectures: Vec<(String, String)> = deja_lu.to_vec();
            if lectures.is_empty() {
                for (nom, args) in Pont::detecter(question) {
                    if let Ok(t) = pont.executer(nom, &args) {
                        lectures.push((titre(nom, &args), t));
                    }
                }
            }
            if lectures.is_empty() {
                r.push_str(&format!("Jarvis est connecté (état : {}), mais je n'ai pas compris quelle information tu veux. Essaie : « état de Jarvis », « mes tâches », « ma mémoire sur … », « mon PC ».\n", etat.etat));
            } else {
                r.push_str("Voici ce que Jarvis me répond :\n\n");
                for (n, t) in lectures {
                    r.push_str(&format!("**{}**\n{}\n\n", n.split('{').next().unwrap_or(&n).trim(), t));
                }
            }
        }
        r.push_str(&conseil_ia(fournisseurs, essayes));
        return r;
    }

    // 2. commandes simples
    if a(&["quelle heure", "l'heure", "heure est"]) {
        r.push_str(&format!("Il est **{}**.\n", &stockage::heure()[..5]));
    } else if a(&["bonjour", "salut", "coucou", "hello", "bonsoir"]) {
        r.push_str("Bonjour ! Je suis Jarvis Studio. Pour l'instant aucune IA ne répond, mais je peux encore te renseigner sur Jarvis (état, mémoire, tâches, PC…).\n");
    } else if a(&["aide", "que sais-tu", "que peux-tu", "help", "comment ca marche"]) {
        r.push_str("Sans IA je sais : te donner l'heure, l'état de Jarvis, ses tâches, rappels, routines, mémoire, PC et appareils. Pour de vraies conversations, il faut une IA (voir ci-dessous).\n");
    } else if a(&["fournisseur", "cle", "api", "modele"]) {
        r.push_str("Voici l'état des fournisseurs :\n\n");
        for f in fournisseurs {
            let etat = if f.configure() { "prêt" } else { "pas de clé" };
            r.push_str(&format!("- {} : {}\n", f.nom(), etat));
        }
        r.push('\n');
    } else {
        r.push_str("Je ne peux pas répondre à cette question sans IA.\n\n");
    }
    r.push_str(&conseil_ia(fournisseurs, essayes));
    r
}

fn titre(nom: &str, args: &Value) -> String {
    match (nom, args["section"].as_str()) {
        ("jarvis_etat", _) => "État de Jarvis".into(),
        ("jarvis_outils", _) => "Outils et modules de Jarvis".into(),
        (_, Some(s)) => format!("Jarvis : {s}"),
        _ => nom.to_string(),
    }
}

/// Le message « quoi faire » pour retrouver une vraie IA.
fn conseil_ia(fournisseurs: &[Box<dyn Fournisseur>], essayes: &[String]) -> String {
    let mut s = String::from("\n---\n**Pour avoir une vraie IA :**\n");
    if !essayes.is_empty() {
        s.push_str(&format!("- Ces services n'ont pas répondu : {}. Le détail est dans le *Journal des décisions* (panneau de droite).\n", essayes.join(", ")));
    }
    let a_une_cle = fournisseurs.iter().any(|f| !f.local() && f.a_une_cle());
    if !a_une_cle {
        s.push_str("- Ouvre **Réglages** et colle une clé d'API (NVIDIA est gratuite : build.nvidia.com), puis clique sur *Tester*.\n");
    } else {
        s.push_str("- Vérifie ta connexion Internet et ta clé dans **Réglages** (bouton *Tester*).\n");
    }
    s.push_str("- Ou lance **Ollama** ou **LM Studio** (modèle local, sans clé) : Studio le détecte tout seul.\n");
    s
}
