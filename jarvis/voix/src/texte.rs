//! Les petits traitements de texte de la conversation (portés de modules/__init__.py et core/cerveau.py) :
//! normalisation, mots d'arret, mot d'activation, decoupage en phrases.

use regex_lite::Regex;
use std::sync::OnceLock;

fn sans_accent(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' => "a",
        'é' | 'è' | 'ê' | 'ë' => "e",
        'î' | 'ï' | 'í' => "i",
        'ô' | 'ö' | 'ó' | 'õ' => "o",
        'ù' | 'û' | 'ü' | 'ú' => "u",
        'ç' => "c",
        'ÿ' => "y",
        'ñ' => "n",
        'œ' => "oe",
        'æ' => "ae",
        _ => return None,
    })
}

/// « Lance-moi Discord ! » -> « lance moi discord »
pub fn normaliser(texte: &str) -> String {
    let mut sortie = String::with_capacity(texte.len());
    for c in texte.to_lowercase().chars() {
        let c = if c == '’' { '\'' } else { c };
        if let Some(s) = sans_accent(c) {
            sortie.push_str(s);
        } else if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '\'' {
            sortie.push(c);
        } else {
            sortie.push(' ');
        }
    }
    sortie.split_whitespace().collect::<Vec<_>>().join(" ")
}

const ARRET: &str = "(?:stop(?:pe|pez|per)?|arrete[sz]?(?: (?:toi|vous|ca|tout|de parler))?|tais toi|taisez vous|tait toi|\
ch+u+t+|ca suffit|c'est bon|c'est tout|c'est fini|ca ira|silence|ferme la|laisse tomber|\
on arrete(?: la)?|au revoir|bonne nuit|a plus(?: tard)?|fin de la conversation)";
const AUTOUR: &str = "(?:hey|he|eh|oh|ah|ok|okay|bon|ben|bah|allez|non|jarvis|merci|beaucoup|maintenant|s'il te plait|\
s'il vous plait|stp|svp|tout de suite)";

fn re_arret() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(&format!("^(?:{AUTOUR} )*{ARRET}(?: (?:{ARRET}|{AUTOUR}))*$")).unwrap())
}

/// « Stop », « tais-toi », « merci c'est tout »… : un mot d'arret tout seul. « Arrete la musique » n'en est pas un.
pub fn est_stop(texte: &str) -> bool {
    static C: OnceLock<Regex> = OnceLock::new();
    let c = C.get_or_init(|| Regex::new(r"\bc est\b").unwrap());
    let n = normaliser(texte);
    let n = c.replace_all(&n, "c'est");
    !n.is_empty() && re_arret().is_match(&n)
}

fn re_activation() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:(?:hey|hé|he|eh|et|ok|okay|dis|bonjour|salut|yo)[\s,]*)?(?:jarvis|jarvi|jarvy|djarvis|charvis|jervis|jarvisse)\b[\s,.!?:;-]*",
        )
        .unwrap()
    })
}

/// Enleve « Hey Jarvis » au debut de la phrase.
pub fn enlever_mot_activation(texte: &str) -> String {
    re_activation().replace(texte, "").trim().to_string()
}

/// Garde la commande prononcee autour du mot d'activation.
pub fn commande_autour_du_mot(texte: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"(?i)\b(?:h[eé]+y?|ok|eh)?[\s,]*d?j?arv[iy]s+\b[\s,.!?]*").unwrap());
    let signes: &[char] = &[' ', '\t', '\r', '\n', ',', '.', ';', '!', '?'];
    let Some(derniere) = r.find_iter(texte).last() else { return texte.to_string() };
    let apres = texte[derniere.end()..].trim_matches(signes);
    if !apres.is_empty() {
        return apres.to_string();
    }
    let avant = texte[..derniere.start()].trim_matches(signes);
    if avant.is_empty() { texte.to_string() } else { avant.to_string() }
}

/// Coupe la reponse en phrases (les tres courtes sont regroupees) pour commencer a parler plus tot.
pub fn decouper_phrases(texte: &str, min_car: usize) -> Vec<String> {
    // coupe apres . ! ? … quand une espace suit (equivalent de (?<=[.!?…])\s+)
    let texte = texte.trim();
    let mut brutes: Vec<String> = Vec::new();
    let mut courant = String::new();
    let mut chars = texte.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() && courant.ends_with(['.', '!', '?', '…']) {
            while chars.peek().is_some_and(|x| x.is_whitespace()) {
                chars.next();
            }
            brutes.push(std::mem::take(&mut courant));
        } else {
            courant.push(c);
        }
    }
    if !courant.is_empty() || brutes.is_empty() {
        brutes.push(courant);
    }
    let mut morceaux: Vec<String> = Vec::new();
    for phrase in brutes {
        match morceaux.last_mut() {
            Some(dernier) if dernier.chars().count() < min_car => {
                dernier.push(' ');
                dernier.push_str(&phrase);
            }
            _ if !phrase.is_empty() => morceaux.push(phrase),
            _ => {}
        }
    }
    morceaux
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise() {
        assert_eq!(normaliser("Lance-moi Discord !"), "lance moi discord");
        assert_eq!(normaliser("Arrête-toi, ça suffit"), "arrete toi ca suffit");
        assert_eq!(normaliser("C’est bon"), "c'est bon");
    }

    #[test]
    fn mots_d_arret() {
        for t in ["stop", "Stop !", "arrête", "arrête-toi", "tais-toi", "c'est bon", "ok stop", "merci c'est tout", "Jarvis, tais-toi", "c est bon"] {
            assert!(est_stop(t), "{t}");
        }
        for t in ["arrête la musique", "stop la vidéo", "c'est bon pour demain ?", "mets un minuteur", ""] {
            assert!(!est_stop(t), "{t}");
        }
    }

    #[test]
    fn mot_d_activation() {
        assert_eq!(enlever_mot_activation("Hey Jarvis, quelle heure est-il ?"), "quelle heure est-il ?");
        assert_eq!(enlever_mot_activation("quelle heure"), "quelle heure");
        assert_eq!(commande_autour_du_mot("Hey Jarvis, lance Discord"), "lance Discord");
        assert_eq!(commande_autour_du_mot("lance Discord, Jarvis"), "lance Discord");
        assert_eq!(commande_autour_du_mot("lance Discord"), "lance Discord");
    }

    #[test]
    fn phrases() {
        assert_eq!(
            decouper_phrases("Salut. Je suis là pour t'aider aujourd'hui avec tout ce que tu veux ! Et voilà ?", 40),
            vec!["Salut. Je suis là pour t'aider aujourd'hui avec tout ce que tu veux !", "Et voilà ?"]
        );
        assert_eq!(decouper_phrases("Une seule", 40), vec!["Une seule"]);
        assert!(decouper_phrases("   ", 40).is_empty() || decouper_phrases("   ", 40) == vec![""]);
    }
}
