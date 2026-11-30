//! Corrections apres transcription (portees de core/stt.py) et filtre d'hallucinations.

const HALLUCINATIONS: [&str; 6] = [
    "sous-titres réalisés par",
    "sous-titrage",
    "amara.org",
    "merci d'avoir regardé",
    "abonnez-vous",
    "sous-titres fait par",
];

fn est_lettre(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Variantes de « Jarvis » : (d)jarvis/jarvys, jarvise, charvis, jervis... (sans casse).
fn est_jarvis(m: &str) -> bool {
    let m = m.to_lowercase();
    if m == "charvis" || m == "jervis" {
        return true;
    }
    let sans_d = m.strip_prefix('d').unwrap_or(&m);
    if sans_d == "jarvi" || sans_d == "jarvy" {
        return true;
    }
    if let Some(r) = m.strip_prefix("jarv") {
        let r = r.strip_prefix('y').unwrap_or(r);
        let r = r.strip_suffix('e').unwrap_or(r);
        return !r.is_empty() && r.chars().all(|c| c == 's');
    }
    false
}

fn est_pronote(m: &str) -> bool {
    let m = m.to_lowercase();
    let m = m.strip_prefix("pro").map(|r| r.trim_start()).unwrap_or("");
    if m.is_empty() {
        return false;
    }
    let mut it = m.chars();
    if it.next() != Some('n') {
        return false;
    }
    let reste: String = it.collect();
    for debut in ["ote", "ota", "ot"] {
        if let Some(fin) = reste.strip_prefix(debut) {
            return matches!(fin, "" | "s" | "es");
        }
    }
    false
}

pub fn corriger(texte: &str) -> String {
    // decoupe en mots (lettres) et separateurs, en gardant tout
    let car: Vec<char> = texte.chars().collect();
    let mut mots: Vec<(bool, String)> = Vec::new();
    for &c in &car {
        let l = est_lettre(c);
        match mots.last_mut() {
            Some((ml, s)) if *ml == l => s.push(c),
            _ => mots.push((l, c.to_string())),
        }
    }
    // « pro note » : deux mots separes par une espace
    let mut res: Vec<(bool, String)> = Vec::new();
    let mut i = 0;
    while i < mots.len() {
        if mots[i].0 && mots[i].1.eq_ignore_ascii_case("pro") && i + 2 < mots.len() && !mots[i + 1].0 && mots[i + 1].1.chars().all(char::is_whitespace) && mots[i + 1].1.len() == 1 {
            let fusion = format!("pro {}", mots[i + 2].1);
            if est_pronote(&fusion) {
                res.push((true, "Pronote".into()));
                i += 3;
                continue;
            }
        }
        res.push(mots[i].clone());
        i += 1;
    }
    let mut sortie = String::new();
    for (idx, (mot, s)) in res.iter().enumerate() {
        if *mot {
            if s.to_lowercase() == "jarvis" || est_jarvis(s) {
                sortie.push_str("Jarvis");
            } else if est_pronote(s) {
                sortie.push_str("Pronote");
            } else if idx == 0 && s.eq_ignore_ascii_case("launch") {
                sortie.push_str("Lance");
            } else {
                sortie.push_str(s);
            }
        } else {
            sortie.push_str(s);
        }
    }
    // « eh / et / hé / é Jarvis » au debut -> « Hey Jarvis »
    let bas = sortie.to_lowercase();
    for pre in ["eh ", "et ", "hé ", "é "] {
        if bas.starts_with(pre) && sortie[pre.len()..].starts_with("Jarvis") {
            sortie = format!("Hey {}", &sortie[pre.len()..]);
            break;
        }
    }
    sortie.trim().to_string()
}

pub fn hallucination(texte: &str) -> bool {
    let bas = texte.to_lowercase();
    HALLUCINATIONS.iter().any(|h| bas.contains(h))
}

/// Texte final : corrige, ou vide si le texte est une hallucination.
pub fn finaliser(brut: &str) -> String {
    let t = corriger(brut.trim());
    if hallucination(&t) {
        String::new()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrige_jarvis_et_pronote() {
        assert_eq!(corriger("Ouvre pronota, Djarvi"), "Ouvre Pronote, Jarvis");
        assert_eq!(corriger("eh jarvis lance Chrome"), "Hey Jarvis lance Chrome");
        assert_eq!(corriger("launch Chrome"), "Lance Chrome");
        assert_eq!(corriger("Bonjour"), "Bonjour");
    }

    #[test]
    fn filtre_les_hallucinations() {
        assert_eq!(finaliser("Sous-titrage ST' 501"), "");
        assert_eq!(finaliser(" Salut "), "Salut");
    }
}
