//! Nombres et durées en français, portés de `modules/__init__.py` (`nombre`, `duree_en_secondes`).

use crate::texte::sans_accents;
use regex_lite::Regex;
use std::sync::OnceLock;

fn valeur_mot(m: &str) -> Option<f64> {
    Some(match m {
        "zero" => 0.0, "un" | "une" => 1.0, "deux" => 2.0, "trois" => 3.0, "quatre" => 4.0, "cinq" => 5.0,
        "six" => 6.0, "sept" => 7.0, "huit" => 8.0, "neuf" => 9.0, "dix" => 10.0, "onze" => 11.0,
        "douze" => 12.0, "treize" => 13.0, "quatorze" => 14.0, "quinze" => 15.0, "seize" => 16.0,
        "vingt" => 20.0, "trente" => 30.0, "quarante" => 40.0, "cinquante" => 50.0, "soixante" => 60.0,
        "cent" => 100.0,
        _ => return None,
    })
}

/// « 5 », « 2,5 », « cinq », « vingt et un », « quatre-vingt-dix » -> nombre (ou None).
pub fn nombre(mot: &str) -> Option<f64> {
    let brut = mot.trim().replace(',', ".");
    if let Ok(v) = brut.parse::<f64>() {
        return Some(v);
    }
    let (mut courant, mut ok) = (0.0_f64, false);
    let minuscule = sans_accents(&mot.to_lowercase()).replace('-', " ");
    for m in minuscule.split_whitespace() {
        if m == "et" {
            continue;
        }
        let m = match m {
            "vingts" => "vingt",
            "cents" => "cent",
            autre => autre,
        };
        let v = valeur_mot(m)?;
        ok = true;
        if v == 100.0 {
            courant = courant.max(1.0) * 100.0;
        } else if v == 20.0 && courant == 4.0 {
            courant = 80.0; // quatre-vingt
        } else {
            courant += v;
        }
    }
    if ok { Some(courant) } else { None }
}

fn unite(jeton: &str) -> Option<f64> {
    Some(match jeton {
        "heure" | "heures" | "h" => 3600.0,
        "minute" | "minutes" | "min" | "mn" => 60.0,
        "seconde" | "secondes" | "sec" => 1.0,
        _ => return None,
    })
}

fn re(cache: &'static OnceLock<Regex>, motif: &str) -> &'static Regex {
    cache.get_or_init(|| Regex::new(motif).unwrap())
}

/// « 5 minutes », « une heure et demie », « 1h30 », « un quart d'heure » -> secondes (ou None).
pub fn duree_en_secondes(texte: &str) -> Option<i64> {
    static HM: OnceLock<Regex> = OnceLock::new();
    static QUART: OnceLock<Regex> = OnceLock::new();
    static TROIS_QUARTS: OnceLock<Regex> = OnceLock::new();
    static DEMI: OnceLock<Regex> = OnceLock::new();
    static JETONS: OnceLock<Regex> = OnceLock::new();
    let t = sans_accents(&texte.to_lowercase()).replace('-', " ").replace('’', "'");
    let t = re(&HM, r"(\d+)\s*h\s*(\d+)").replace_all(&t, "${1} heures ${2} minutes").into_owned();
    let mut total = 0.0_f64;
    if re(&QUART, r"\bquarts? d'?\s?heure\b").is_match(&t) {
        total += 900.0 * if re(&TROIS_QUARTS, r"trois quarts? d'?\s?heure").is_match(&t) { 3.0 } else { 1.0 };
    }
    if re(&DEMI, r"\bdemi(e)?\s?heure\b").is_match(&t) {
        total += 1800.0;
    }
    let t2 = t.replace(',', ".");
    let jetons: Vec<&str> = re(&JETONS, r"\d+(?:\.\d+)?|[a-z]+").find_iter(&t2).map(|m| m.as_str()).collect();
    for (i, jeton) in jetons.iter().enumerate() {
        let Some(u) = unite(jeton) else { continue };
        if i > 0 && matches!(jetons[i - 1], "demi" | "demie" | "quart" | "d") {
            continue;
        }
        for debut in i.saturating_sub(4)..i {
            if let Some(n) = nombre(&jetons[debut..i].join(" ")) {
                total += n * u;
                let suite = jetons[(i + 1).min(jetons.len())..(i + 3).min(jetons.len())].join(" ");
                if suite == "et demi" || suite == "et demie" {
                    total += u / 2.0;
                } else if suite == "et quart" && u == 3600.0 {
                    total += 900.0;
                }
                break;
            }
        }
    }
    if total > 0.0 { Some(total as i64) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres() {
        assert_eq!(nombre("5"), Some(5.0));
        assert_eq!(nombre("2,5"), Some(2.5));
        assert_eq!(nombre("cinq"), Some(5.0));
        assert_eq!(nombre("vingt et un"), Some(21.0));
        assert_eq!(nombre("quatre-vingt-dix"), Some(90.0));
        assert_eq!(nombre("quatre vingts"), Some(80.0));
        assert_eq!(nombre("deux cents"), Some(200.0));
        assert_eq!(nombre("cent"), Some(100.0));
        assert_eq!(nombre("soixante-quinze"), Some(75.0));
        assert_eq!(nombre("banane"), None);
        assert_eq!(nombre(""), None);
        assert_eq!(nombre("et"), None);
    }

    #[test]
    fn durees() {
        assert_eq!(duree_en_secondes("5 minutes"), Some(300));
        assert_eq!(duree_en_secondes("une heure et demie"), Some(5400));
        assert_eq!(duree_en_secondes("1h30"), Some(5400));
        assert_eq!(duree_en_secondes("un quart d'heure"), Some(900));
        assert_eq!(duree_en_secondes("trois quarts d'heure"), Some(2700));
        assert_eq!(duree_en_secondes("une demi-heure"), Some(1800));
        assert_eq!(duree_en_secondes("deux heures et quart"), Some(8100));
        assert_eq!(duree_en_secondes("dix secondes"), Some(10));
        assert_eq!(duree_en_secondes("2,5 minutes"), Some(150));
        assert_eq!(duree_en_secondes("vingt minutes"), Some(1200));
        assert_eq!(duree_en_secondes("une minute et demie"), Some(90));
        assert_eq!(duree_en_secondes("bonjour"), None);
        assert_eq!(duree_en_secondes("pates"), None);
    }
}
