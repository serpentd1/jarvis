//! Petits utilitaires prives de ce crate (copies de `modules/__init__.py` et de la bibliotheque standard Python
//! qui ne sont pas (encore) dans le registre).

use jarvis_registre::sans_accents;
use serde_json::Value;

/// `round()` de Python : arrondi au plus proche, la moitie va au nombre pair.
pub fn arrondi(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    let r = if d > 0.5 {
        f + 1.0
    } else if d < 0.5 {
        f
    } else if (f as i64) % 2 == 0 {
        f
    } else {
        f + 1.0
    };
    r as i64
}

fn valeur_mot(m: &str) -> Option<i64> {
    Some(match m {
        "zero" => 0,
        "un" | "une" => 1,
        "deux" => 2,
        "trois" => 3,
        "quatre" => 4,
        "cinq" => 5,
        "six" => 6,
        "sept" => 7,
        "huit" => 8,
        "neuf" => 9,
        "dix" => 10,
        "onze" => 11,
        "douze" => 12,
        "treize" => 13,
        "quatorze" => 14,
        "quinze" => 15,
        "seize" => 16,
        "vingt" => 20,
        "trente" => 30,
        "quarante" => 40,
        "cinquante" => 50,
        "soixante" => 60,
        "cent" => 100,
        _ => return None,
    })
}

/// « 5 », « 2,5 », « cinq », « vingt et un », « quatre-vingt-dix » -> nombre (ou None). `nombre()` de Python.
pub fn nombre(mot: &str) -> Option<f64> {
    let brut = mot.trim().replace(',', ".");
    if let Ok(v) = brut.parse::<f64>() {
        // float() de Python refuse « inf »/« nan » mal formes ; ici on accepte les memes chiffres
        if !brut.is_empty() && !brut.eq_ignore_ascii_case("inf") && !brut.eq_ignore_ascii_case("nan") && !brut.eq_ignore_ascii_case("infinity") {
            return Some(v);
        }
    }
    let (mut courant, mut ok) = (0i64, false);
    let t = sans_accents(&mot.to_lowercase()).replace('-', " ");
    for m in t.split_whitespace() {
        if m == "et" {
            continue;
        }
        let m = match m {
            "vingts" => "vingt",
            "cents" => "cent",
            m => m,
        };
        let v = valeur_mot(m)?;
        ok = true;
        if v == 100 {
            courant = courant.max(1) * 100;
        } else if v == 20 && courant == 4 {
            courant = 80;
        } else {
            courant += v;
        }
    }
    if ok { Some(courant as f64) } else { None }
}

/// `str(float)` de Python pour les valeurs qui servent a parler : « 1.5 » -> "1.5", « 10.0 » -> "10.0".
pub fn texte_flottant(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 { format!("{v:.1}") } else { format!("{v}") }
}

// ── difflib ──────────────────────────────────────────────────────────────────────────────────────

fn plus_long_bloc(a: &[char], b: &[char], alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
    let (mut mi, mut mj, mut mk) = (alo, blo, 0usize);
    let mut j2len = vec![0usize; b.len() + 1];
    for i in alo..ahi {
        let mut nouveau = vec![0usize; b.len() + 1];
        for j in blo..bhi {
            if a[i] == b[j] {
                let k = j2len[j] + 1; // j2len[j] = longueur du bloc terminant en (i-1, j-1)
                nouveau[j + 1] = k;
                if k > mk {
                    mi = i + 1 - k;
                    mj = j + 1 - k;
                    mk = k;
                }
            }
        }
        j2len = nouveau;
    }
    (mi, mj, mk)
}

fn correspondances(a: &[char], b: &[char]) -> usize {
    let mut pile = vec![(0usize, a.len(), 0usize, b.len())];
    let mut total = 0;
    while let Some((alo, ahi, blo, bhi)) = pile.pop() {
        let (i, j, k) = plus_long_bloc(a, b, alo, ahi, blo, bhi);
        if k > 0 {
            total += k;
            if alo < i && blo < j {
                pile.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                pile.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    total
}

/// `SequenceMatcher(None, a, b).ratio()`
pub fn ratio(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longueur = a.len() + b.len();
    if longueur == 0 {
        return 1.0;
    }
    2.0 * correspondances(&a, &b) as f64 / longueur as f64
}

/// `difflib.get_close_matches(mot, possibilites, n=1, cutoff)[0]` (le meilleur score, a egalite le plus grand texte).
pub fn plus_proche<'a>(mot: &str, possibilites: &[&'a str], seuil: f64) -> Option<&'a str> {
    let mut meilleur: Option<(f64, &'a str)> = None;
    for &x in possibilites {
        let s = ratio(x, mot);
        if s >= seuil && meilleur.is_none_or(|(ms, mx)| (s, x) > (ms, mx)) {
            meilleur = Some((s, x));
        }
    }
    meilleur.map(|(_, x)| x)
}

/// `json.dumps(valeur, ensure_ascii=False)` de Python : separateurs « , » et « : ».
pub fn json_python(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(json_python).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", Value::String(k.clone()), json_python(v))).collect::<Vec<_>>().join(", ")),
        v => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrondi_comme_python() {
        assert_eq!(arrondi(0.5), 0);
        assert_eq!(arrondi(1.5), 2);
        assert_eq!(arrondi(2.5), 2);
        assert_eq!(arrondi(28.4), 28);
        assert_eq!(arrondi(28.6), 29);
    }

    #[test]
    fn nombres_en_lettres() {
        assert_eq!(nombre("5"), Some(5.0));
        assert_eq!(nombre("2,5"), Some(2.5));
        assert_eq!(nombre("cinq"), Some(5.0));
        assert_eq!(nombre("vingt et un"), Some(21.0));
        assert_eq!(nombre("quatre-vingt-dix"), Some(90.0));
        assert_eq!(nombre("deux cents"), Some(200.0));
        assert_eq!(nombre("n'importe quoi"), None);
        assert_eq!(nombre(""), None);
    }

    #[test]
    fn difflib() {
        // valeurs relevees avec Python : SequenceMatcher(None, "discord", "discorde").ratio() = 0.9333...
        assert!((ratio("discord", "discorde") - 14.0 / 15.0).abs() < 1e-12);
        assert_eq!(plus_proche("discorde", &["spotify", "discord", "steam"], 0.75), Some("discord"));
        assert_eq!(plus_proche("zzz", &["spotify"], 0.75), None);
        assert_eq!(texte_flottant(1.5), "1.5");
        assert_eq!(texte_flottant(10.0), "10.0");
    }

    #[test]
    fn json_comme_python() {
        let v = serde_json::json!([{"nom": "Bloc-notes", "id": "x"}]);
        assert_eq!(json_python(&v), r#"[{"nom": "Bloc-notes", "id": "x"}]"#);
    }
}

/// Comme `nombre()` de Python pour le JSON : « 5 » et « 2,5 » donnent un flottant, « cinq » un entier.
pub fn nombre_json(mot: &str) -> Option<Value> {
    let v = nombre(mot)?;
    if mot.trim().replace(',', ".").parse::<f64>().is_ok() { Some(serde_json::json!(v)) } else { Some(serde_json::json!(v as i64)) }
}

/// Vrai comme en Python (`if valeur:`) : ni null, ni faux, ni 0, ni texte ou liste vide.
pub fn vrai(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str.capitalize()` : premiere lettre en majuscule, le reste en minuscules.
pub fn capitaliser(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(p) => p.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// Base64 classique (alphabet A-Z a-z 0-9 + /, avec « = »).
pub fn base64(octets: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(octets.len().div_ceil(3) * 4);
    for bloc in octets.chunks(3) {
        let n = (u32::from(bloc[0]) << 16) | (u32::from(*bloc.get(1).unwrap_or(&0)) << 8) | u32::from(*bloc.get(2).unwrap_or(&0));
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if bloc.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if bloc.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

/// Un identifiant hexadecimal court au hasard (`uuid4().hex[:8]`).
pub fn id_court() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    format!("{:08x}", h.finish() as u32)
}

#[cfg(test)]
mod tests_divers {
    use super::*;

    #[test]
    fn divers() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(capitaliser("dISCORD"), "Discord");
        assert_eq!(nombre_json("5"), Some(serde_json::json!(5.0)));
        assert_eq!(nombre_json("cinq"), Some(serde_json::json!(5)));
        assert!(vrai(&serde_json::json!(1)) && !vrai(&serde_json::json!(0)) && !vrai(&Value::Null));
        assert_eq!(id_court().len(), 8);
    }
}
