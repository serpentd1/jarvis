//! Nettoyage du texte (markdown, emojis, liens) et decoupage en phrases (portage de `nettoyer` et `decouper_phrases`).

/// Retire ce qui ne se prononce pas : liens -> « le lien », `*_#`>|~`, emojis, espaces multiples.
pub fn nettoyer(texte: &str) -> String {
    let mut sans_liens = String::with_capacity(texte.len());
    let mut reste = texte;
    loop {
        let pos = match (reste.find("http://"), reste.find("https://")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match pos {
            None => {
                sans_liens.push_str(reste);
                break;
            }
            Some(p) => {
                sans_liens.push_str(&reste[..p]);
                sans_liens.push_str("le lien");
                let apres = &reste[p..];
                let fin = apres.find(char::is_whitespace).unwrap_or(apres.len());
                reste = &apres[fin..];
            }
        }
    }
    let mut out = String::with_capacity(sans_liens.len());
    let mut espace = false;
    for c in sans_liens.chars() {
        if "*_#`>|~".contains(c) || est_emoji(c) {
            continue;
        }
        if c.is_whitespace() {
            espace = true;
            continue;
        }
        if espace && !out.is_empty() {
            out.push(' ');
        }
        espace = false;
        out.push(c);
    }
    out
}

fn est_emoji(c: char) -> bool {
    let n = c as u32;
    (0x1F000..=0x1FFFF).contains(&n) || (0x2600..=0x27BF).contains(&n) || n == 0xFE0F || n == 0x200D
}

/// Coupe sur « . ! ? … » suivis d'un espace ; les morceaux de moins de `min_car` caracteres sont regroupes
/// avec le suivant (comme `Jarvis.decouper_phrases`).
pub fn decouper_phrases(texte: &str, min_car: usize) -> Vec<String> {
    let texte = texte.trim();
    let mut phrases: Vec<&str> = Vec::new();
    let mut debut = 0;
    let mut precedent: Option<char> = None;
    let mut iter = texte.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if c.is_whitespace() {
            if matches!(precedent, Some('.' | '!' | '?' | '…')) {
                // fin de phrase : on avale tous les espaces
                let mut fin = i + c.len_utf8();
                while let Some(&(j, d)) = iter.peek() {
                    if d.is_whitespace() {
                        fin = j + d.len_utf8();
                        iter.next();
                    } else {
                        break;
                    }
                }
                phrases.push(&texte[debut..i]);
                debut = fin;
            }
        }
        precedent = Some(c);
    }
    if debut < texte.len() {
        phrases.push(&texte[debut..]);
    }
    let mut morceaux: Vec<String> = Vec::new();
    for p in phrases {
        match morceaux.last_mut() {
            Some(dernier) if dernier.chars().count() < min_car => {
                dernier.push(' ');
                dernier.push_str(p);
            }
            _ if !p.is_empty() => morceaux.push(p.to_string()),
            _ => {}
        }
    }
    morceaux
}

/// Vrai si le texte contient au moins un caractere de mot (sinon, rien a dire).
pub fn a_des_mots(t: &str) -> bool {
    t.chars().any(|c| c.is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettoie() {
        assert_eq!(nettoyer("**Salut**  voir https://x.fr/a?b=1 ok 😀 `code`"), "Salut voir le lien ok code");
        assert_eq!(nettoyer("  a\n\nb  "), "a b");
    }

    #[test]
    fn decoupe() {
        let v = decouper_phrases("Bonjour. Comment vas-tu aujourd'hui, mon ami ? Tres bien merci beaucoup ! Ok.", 40);
        assert_eq!(v.len(), 2);
        assert!(v[0].starts_with("Bonjour. Comment"));
        assert_eq!(decouper_phrases("Une seule", 40), vec!["Une seule"]);
        assert!(decouper_phrases("   ", 40).is_empty());
    }
}
