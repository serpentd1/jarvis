//! Petits utilitaires prives du crate (copies de ceux de `modules/__init__.py` et de Python).

use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// `time.time()`
pub fn maintenant_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `round(x)` de Python (arrondi au pair le plus proche).
pub fn arrondi(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// `s[:n]` en caracteres.
pub fn debut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `str(valeur)` de Python pour les valeurs JSON usuelles.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        autre => autre.to_string(),
    }
}

/// `str(p.get(cle, ""))`
pub fn param(p: &Value, cle: &str) -> String {
    p.get(cle).map(py_str).unwrap_or_default()
}

/// Le texte d'une cle (vide si absente).
pub fn s<'a>(v: &'a Value, cle: &str) -> &'a str {
    v.get(cle).and_then(Value::as_str).unwrap_or("")
}

/// Un nombre JSON en f64 (0 si absent).
pub fn f(v: &Value, cle: &str) -> f64 {
    v.get(cle).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Date et heure locales d'un instant Unix, au format `%d/%m %H:%M`.
pub fn jour_heure_local(epoch: f64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let intervalles = ((epoch + 11_644_473_600.0) * 10_000_000.0) as u64;
    let ft = FILETIME { dwLowDateTime: intervalles as u32, dwHighDateTime: (intervalles >> 32) as u32 };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local);
    }
    format!("{:02}/{:02} {:02}:{:02}", local.wDay, local.wMonth, local.wHour, local.wMinute)
}

/// Heure locale `HH:MM` (`time.strftime("%H:%M")`).
pub fn heure_hhmm() -> String {
    let t = jarvis_registre::temps::maintenant();
    format!("{:02}:{:02}", t.heure, t.minute)
}

/// Contexte de test : la « barre » est sur le port 47859 (inutilise) pour ne JAMAIS parler a la vraie barre.
#[cfg(test)]
pub fn ctx_test() -> jarvis_registre::Ctx {
    use jarvis_registre::{Ctx, HoteMuet, Pont};
    use std::sync::Arc;
    let tmp = std::env::temp_dir().join(format!("jarvis-modules-ia-tests-{}", std::process::id()));
    Ctx::nouveau(serde_json::json!({"givre": {"url": "http://127.0.0.1:47859"}}), tmp.clone(), tmp, Arc::new(HoteMuet::default()), Arc::new(Pont::new()))
}
