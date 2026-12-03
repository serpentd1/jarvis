//! Petits outils partages par les modules du lot (equivalents des helpers Python : uuid, str(), strip, startfile…).

use jarvis_registre::Ctx;
use jarvis_registre::http::requete;
use jarvis_registre::temps::maintenant;
use serde_json::{Value, json};
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `uuid.uuid4().hex[:8]`
pub fn uuid8() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.write_u64(N.fetch_add(1, Ordering::SeqCst));
    format!("{:016x}", h.finish())[..8].to_string()
}

/// `time.time()`
pub fn epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `str.capitalize()` : premiere lettre en majuscule, le reste en minuscules.
pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(p) => p.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// `s[:n]` (en caracteres).
pub fn tronquer(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `str(v)` d'une valeur JSON (texte tel quel, sinon sa representation).
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        v => v.to_string(),
    }
}

/// Valeur « vraie » au sens de Python (`if v:`).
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

/// `p.get(cle)` vrai ? et son texte.
pub fn texte_vrai(p: &Value, cle: &str) -> Option<String> {
    p.get(cle).filter(|v| vrai(v)).map(py_str)
}

/// `d.get(cle) or {}` : un objet vide si la valeur est absente ou « fausse ».
pub fn ou_vide(v: &Value, cle: &str) -> Value {
    match v.get(cle) {
        Some(x) if vrai(x) => x.clone(),
        _ => json!({}),
    }
}

/// `Path.read_text(encoding="utf-8")` : les fins de ligne `\r\n` deviennent `\n`.
pub fn lire_texte(chemin: &Path) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(chemin)?.replace("\r\n", "\n"))
}

/// `Path.write_text(texte, encoding="utf-8")` sous Windows : chaque `\n` devient `\r\n`. Écriture atomique
/// (fichier temporaire + rename) et verrou du fichier : voir `jarvis_registre::fichier_sur`.
pub fn ecrire_texte(chemin: &Path, texte: &str) -> std::io::Result<()> {
    jarvis_registre::fichier_sur::ecrire_atomique(chemin, texte.replace('\n', "\r\n").as_bytes(), true)
}

/// Comme `ecrire_texte`, pour un appelant qui tient déjà `fichier_sur::avec_verrou(chemin, ..)`.
pub fn ecrire_texte_verrouille(chemin: &Path, texte: &str) -> std::io::Result<()> {
    jarvis_registre::fichier_sur::ecrire_atomique(chemin, texte.replace('\n', "\r\n").as_bytes(), false)
}

/// `str.splitlines()` (suffisant pour nos fichiers : `\n`, `\r\n`, `\r`).
pub fn lignes(texte: &str) -> Vec<String> {
    texte.replace("\r\n", "\n").replace('\r', "\n").lines().map(String::from).collect()
}

// ── ouvrir un fichier ou une page (os.startfile) ──────────
#[cfg(test)]
pub static OUVERTURES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// `os.startfile(chemin)` : ouvre un fichier ou une adresse avec le programme par defaut. En test, ne fait
/// qu'enregistrer la demande.
pub fn ouvrir(chemin: &str) -> bool {
    #[cfg(test)]
    {
        OUVERTURES.lock().unwrap().push(chemin.to_string());
        true
    }
    #[cfg(not(test))]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let large = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (op, f) = (large("open"), large(chemin));
        let r = unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
        (r as isize) > 32
    }
}

// ── dates (sans dependance) ───────────────────────────────
/// Jours depuis 1970-01-01 pour une date du calendrier gregorien (algorithme de H. Hinnant).
pub fn jours_civils(a: i64, m: i64, j: i64) -> i64 {
    let a = if m <= 2 { a - 1 } else { a };
    let ere = a.div_euclid(400);
    let aa = a.rem_euclid(400);
    let mp = (m + 9) % 12;
    let jda = (153 * mp + 2) / 5 + j - 1;
    let jde = aa * 365 + aa / 4 - aa / 100 + jda;
    ere * 146097 + jde - 719468
}

/// Inverse de [`jours_civils`] : « 2026-11-28 ».
pub fn iso_depuis_jours(z: i64) -> String {
    let z = z + 719468;
    let ere = z.div_euclid(146097);
    let jde = z.rem_euclid(146097);
    let aa = (jde - jde / 1460 + jde / 36524 - jde / 146096) / 365;
    let a = aa + ere * 400;
    let jda = jde - (365 * aa + aa / 4 - aa / 100);
    let mp = (5 * jda + 2) / 153;
    let j = jda - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { a + 1 } else { a }, m, j)
}

/// « 2026-11-28 » -> jours depuis 1970 (None si le texte n'est pas une date).
pub fn jours_depuis_iso(iso: &str) -> Option<i64> {
    let mut p = iso.split('-');
    let (a, m, j) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    p.next().is_none().then(|| jours_civils(a, m, j))
}

/// Aujourd'hui, en jours depuis 1970 (heure locale).
pub fn aujourdhui() -> i64 {
    let m = maintenant();
    jours_civils(m.annee as i64, m.mois as i64, m.jour as i64)
}

/// `datetime.now().strftime("%Y-%m-%d %H:%M")`
pub fn date_heure() -> String {
    let m = maintenant();
    format!("{:04}-{:02}-{:02} {:02}:{:02}", m.annee, m.mois, m.jour, m.heure, m.minute)
}

// ── l'hote (JarvisVoix, port [serveur] port) ──────────────
/// Le port de l'API locale de Jarvis ([serveur] port, 47801).
pub fn port_hote(ctx: &Ctx) -> u16 {
    let p = ctx.cfg_num("serveur", "port");
    if p >= 1.0 { p as u16 } else { 47801 }
}

/// Un appel a l'API locale de l'hote : (code HTTP, JSON) ou None s'il ne repond pas.
pub fn hote(ctx: &Ctx, methode: &str, chemin: &str, corps: Option<&Value>, delai: Duration) -> Option<(u16, Value)> {
    requete(methode, port_hote(ctx), chemin, corps, &[], delai).ok()
}

/// `ctx.givre.ouvrir("grande", 0, section)` : deplie l'ile en grand (POST /ouvrir de la barre).
pub fn ouvrir_ile(ctx: &Ctx, section: &str) -> Option<Value> {
    let mut corps = json!({"quoi": "grande", "n": 0});
    if !section.is_empty() {
        corps["section"] = json!(section);
    }
    ctx.barre().post("/ouvrir", &corps)
}

/// `r and r.get("ok")`
pub fn reponse_ok(r: &Option<Value>) -> bool {
    r.as_ref().is_some_and(|v| v.get("ok").is_some_and(vrai))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso_depuis_jours(jours_civils(2026, 11, 28)), "2026-11-28");
        assert_eq!(jours_civils(1970, 1, 1), 0);
        assert_eq!(iso_depuis_jours(jours_depuis_iso("2024-02-29").unwrap() + 1), "2024-03-01");
        assert_eq!(jours_depuis_iso("n'importe quoi"), None);
    }

    #[test]
    fn python_pareil() {
        assert_eq!(capitalize("PAYER les factures"), "Payer les factures");
        assert_eq!(uuid8().len(), 8);
        assert_ne!(uuid8(), uuid8());
        assert_eq!(lignes("a\r\nb\n\nc\n"), vec!["a", "b", "", "c"]);
        assert_eq!(tronquer("éàü", 2), "éà");
        assert!(!vrai(&json!([])) && vrai(&json!("x")));
    }
}
