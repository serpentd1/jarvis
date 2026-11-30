//! Petits utilitaires de texte partagés par les modules (équivalents de `modules/__init__.py`).

use regex_lite::Regex;
use std::sync::OnceLock;

/// Retire les accents (« é » -> « e »).
pub fn sans_accents(texte: &str) -> String {
    texte
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => "a".to_string(),
            'À' | 'Â' | 'Ä' | 'Á' | 'Ã' => "A".to_string(),
            'é' | 'è' | 'ê' | 'ë' => "e".to_string(),
            'É' | 'È' | 'Ê' | 'Ë' => "E".to_string(),
            'î' | 'ï' | 'í' => "i".to_string(),
            'Î' | 'Ï' | 'Í' => "I".to_string(),
            'ô' | 'ö' | 'ó' | 'õ' => "o".to_string(),
            'Ô' | 'Ö' | 'Ó' | 'Õ' => "O".to_string(),
            'ù' | 'û' | 'ü' | 'ú' => "u".to_string(),
            'Ù' | 'Û' | 'Ü' | 'Ú' => "U".to_string(),
            'ç' => "c".to_string(),
            'Ç' => "C".to_string(),
            'ÿ' => "y".to_string(),
            'ñ' => "n".to_string(),
            'œ' => "oe".to_string(),
            'æ' => "ae".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// « Lance-moi Discord ! » -> « lance moi discord » : minuscules, sans accents ni ponctuation. C'est le texte
/// auquel s'appliquent les règles ([`crate::Registre::regle`]).
pub fn normaliser(texte: &str) -> String {
    let t = sans_accents(&texte.to_lowercase()).replace('’', "'");
    let mut sortie = String::with_capacity(t.len());
    for c in t.chars() {
        sortie.push(if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '\'' { c } else { ' ' });
    }
    sortie.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn codes() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    // 4 à 8 chiffres d'affilée, ou « 123 456 » (Python : (?<!\d)…(?!\d), ici vérifié à la main)
    R.get_or_init(|| Regex::new(r"\d{4,8}|\d{3}[ -]\d{3}").unwrap())
}

/// Cache les codes reçus par SMS ou par mail (« 482913 », « 123 456 ») avant de les dire ou de les donner à l'IA.
pub fn masquer_codes(texte: &str, remplacement: &str) -> String {
    let octets = texte.as_bytes();
    let mut sortie = String::new();
    let mut fin_prec = 0;
    let mut i = 0;
    while i < texte.len() {
        let Some(m) = codes().find_at(texte, i) else { break };
        let (d, f) = (m.start(), m.end());
        let avant = d > 0 && octets[d - 1].is_ascii_digit();
        let apres = f < octets.len() && octets[f].is_ascii_digit();
        if avant || apres {
            i = d + 1;
            continue;
        }
        sortie.push_str(&texte[fin_prec..d]);
        sortie.push_str(remplacement);
        fin_prec = f;
        i = f;
    }
    sortie.push_str(&texte[fin_prec..]);
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalise() {
        assert_eq!(normaliser("Lance-moi Discord !"), "lance moi discord");
        assert_eq!(normaliser("Où est l’été ?"), "ou est l'ete");
    }

    #[test]
    fn codes_masques() {
        assert_eq!(masquer_codes("ton code 482913 merci", "(code masqué)"), "ton code (code masqué) merci");
        assert_eq!(masquer_codes("appelle le 0612345678", "X"), "appelle le 0612345678");
        assert_eq!(masquer_codes("code 123 456.", "X"), "code X.");
    }
}
