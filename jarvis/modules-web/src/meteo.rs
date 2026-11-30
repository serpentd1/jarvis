//! Météo de secours (Open-Meteo, gratuit) quand la barre n'est pas lancée. Il faut indiquer une ville dans
//! config.toml, section [meteo]. (modules/meteo.py)

use crate::partage::maintenant_s;
use crate::winhttp::{get, quote_plus};
use jarvis_registre::{Module, Registre};
use serde_json::Value;
use std::sync::Mutex;

pub struct Meteo;

fn ciel(code: i64) -> &'static str {
    match code {
        0 => "ciel dégagé",
        1 => "plutôt dégagé",
        2 => "partiellement nuageux",
        3 => "couvert",
        45 => "brouillard",
        48 => "brouillard givrant",
        51 => "bruine légère",
        53 => "bruine",
        55 => "bruine forte",
        61 => "pluie faible",
        63 => "pluie",
        65 => "forte pluie",
        71 => "neige faible",
        73 => "neige",
        75 => "forte neige",
        80 | 81 => "averses",
        82 => "fortes averses",
        95 => "orage",
        96 | 99 => "orage avec grêle",
        _ => "",
    }
}

/// `round()` de Python (arrondi au pair le plus proche).
fn arrondi(v: &Value) -> i64 {
    v.as_f64().unwrap_or(0.0).round_ties_even() as i64
}

/// Le texte de contexte à partir de la réponse d'Open-Meteo (`nom` = nom de la ville).
pub fn texte_meteo(nom: &str, m: &Value) -> Option<String> {
    let (c, d) = (m.get("current")?, m.get("daily")?);
    let jours: Vec<String> = (0..d["time"].as_array()?.len())
        .map(|i| {
            format!(
                "{} {}° à {}° {}",
                d["time"][i].as_str().unwrap_or(""),
                arrondi(&d["temperature_2m_min"][i]),
                arrondi(&d["temperature_2m_max"][i]),
                ciel(d["weather_code"][i].as_i64().unwrap_or(-1))
            )
        })
        .collect();
    Some(format!(
        "MÉTÉO ({nom}) : {}°C, {}, vent {} km/h. Prévisions : {}.",
        arrondi(&c["temperature_2m"]),
        ciel(c["weather_code"].as_i64().unwrap_or(-1)),
        arrondi(&c["wind_speed_10m"]),
        jours.join(" ; ")
    ))
}

struct Cache {
    t: f64,
    texte: String,
    lieu: Option<(f64, f64, String)>,
}

fn json_de(url: &str) -> Result<Value, String> {
    let (code, corps) = get(url, &[], 5000)?;
    if code >= 400 {
        return Err(format!("HTTP {code}"));
    }
    serde_json::from_str(&corps).map_err(|e| e.to_string())
}

/// Géocode la ville puis lit la météo ; met le résultat en cache 15 minutes.
fn rafraichir(ville: &str, cache: &mut Cache) -> Result<(), String> {
    if cache.lieu.is_none() {
        let g = json_de(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=fr", quote_plus(ville)))?;
        let r = g["results"].get(0).ok_or("ville inconnue")?;
        cache.lieu = Some((r["latitude"].as_f64().ok_or("latitude")?, r["longitude"].as_f64().ok_or("longitude")?, r["name"].as_str().unwrap_or("").to_string()));
    }
    let (lat, lon, nom) = cache.lieu.clone().unwrap();
    let m = json_de(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m%2Cweather_code%2Cwind_speed_10m&daily=temperature_2m_min%2Ctemperature_2m_max%2Cweather_code&forecast_days=3&timezone=auto"
    ))?;
    cache.texte = texte_meteo(&nom, &m).ok_or("réponse inattendue")?;
    cache.t = maintenant_s();
    Ok(())
}

impl Module for Meteo {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let ville = ctx.cfg_txt("meteo", "ville").trim().to_string();
        let cache = Mutex::new(Cache { t: 0.0, texte: String::new(), lieu: None });
        reg.contexte(move |_q| {
            if ville.is_empty() || ctx.barre().disponible() {
                return String::new();
            }
            let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
            if maintenant_s() - c.t < 900.0 {
                return c.texte.clone();
            }
            if let Err(e) = rafraichir(&ville, &mut c) {
                ctx.avert(&format!("météo de secours indisponible ({e})"));
            }
            c.texte.clone()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::{Ctx, HoteMuet, Pont};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn texte() {
        let m = json!({"current": {"temperature_2m": 12.5, "weather_code": 3, "wind_speed_10m": 20.4},
            "daily": {"time": ["2026-11-28", "2026-11-29"], "temperature_2m_min": [4.5, 3.2], "temperature_2m_max": [11.5, 9.9], "weather_code": [61, 999]}});
        // round() de Python : 12.5 -> 12 (pair), 4.5 -> 4, 11.5 -> 12
        assert_eq!(texte_meteo("Paris", &m).unwrap(), "MÉTÉO (Paris) : 12°C, couvert, vent 20 km/h. Prévisions : 2026-11-28 4° à 12° pluie faible ; 2026-11-29 3° à 10° .");
    }

    #[test]
    fn sans_ville_rien() {
        let d = std::env::temp_dir().join("jarvis-web-meteo");
        let ctx = Ctx::nouveau(json!({"meteo": {"ville": ""}, "givre": {"url": "http://127.0.0.1:47834"}}), d.clone(), d, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx);
        Meteo.installer(&mut reg);
        assert_eq!(reg.contexte_texte("meteo ?"), "");
    }

    /// Lecture seule sur l'API publique : `cargo test --release meteo_reelle -- --ignored`
    #[test]
    #[ignore]
    fn meteo_reelle() {
        let d = std::env::temp_dir().join("jarvis-web-meteo");
        let ctx = Ctx::nouveau(json!({"meteo": {"ville": "Paris"}, "givre": {"url": "http://127.0.0.1:47834"}}), d.clone(), d, Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx);
        Meteo.installer(&mut reg);
        let t = reg.contexte_texte("meteo ?");
        println!("{t}");
        assert!(t.starts_with("MÉTÉO (Paris) : "), "{t}");
    }
}
