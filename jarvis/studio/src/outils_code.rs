//! Les outils pour travailler proprement sur du code : édition ciblée (`editer_fichier`), recherche (`chercher_texte`),
//! compilation et tests d'un crate de Jarvis (`compiler_jarvis`, `tester_jarvis`) et le guide du projet (`guide_jarvis`).
//! La lecture par plage et le refus d'écraser un fichier qui rétrécit sont dans `outils_pc` (`fichiers_lire`, `fichiers_ecrire`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::autorisations::Niveau;
use crate::outils::{ConfigOutils, Outil};
use crate::outils_pc::{Bac, propre};

const MAX_RESULTATS: usize = 100;
const MAX_FICHIERS: usize = 30_000;
const MAX_SORTIE: usize = 6_000;
const DOSSIERS_IGNORES: [&str; 8] = ["target", "target-test", "target-paquet", ".git", "node_modules", "__pycache__", ".venv", "graphify-out"];

pub fn tous(cfg: &ConfigOutils, bac: &Bac) -> Vec<Box<dyn Outil>> {
    vec![
        Box::new(Editer { bac: bac.clone() }),
        Box::new(Chercher { bac: bac.clone(), stop: cfg.stop.clone() }),
        Box::new(Cargo { bac: bac.clone(), stop: cfg.stop.clone(), test: false }),
        Box::new(Cargo { bac: bac.clone(), stop: cfg.stop.clone(), test: true }),
        Box::new(Guide),
    ]
}

fn texte<'a>(args: &'a Value, cles: &[&str]) -> &'a str {
    cles.iter().find_map(|k| args[*k].as_str()).unwrap_or("")
}

// ---------------------------------------------------------------- editer_fichier

struct Editer {
    bac: Bac,
}

/// Numéros de ligne (à partir de 1) des débuts de correspondance.
fn lignes_des_correspondances(contenu: &str, motif: &str) -> Vec<usize> {
    contenu.match_indices(motif).map(|(i, _)| contenu[..i].matches('\n').count() + 1).collect()
}

/// Le remplacement exact et unique. Renvoie le nouveau contenu et le numéro de la ligne modifiée.
pub fn remplacer_unique(contenu: &str, ancien: &str, nouveau: &str) -> Result<(String, usize), String> {
    if ancien.is_empty() {
        return Err("« ancien » est vide : donne le texte exact à remplacer (avec assez de contexte pour qu'il soit unique)".into());
    }
    // un fichier en CRLF : le modèle écrit souvent des \n seuls
    let (ancien, nouveau) = if !contenu.contains(ancien) && contenu.contains("\r\n") && !ancien.contains('\r') {
        (ancien.replace('\n', "\r\n"), nouveau.replace('\n', "\r\n"))
    } else {
        (ancien.to_string(), nouveau.to_string())
    };
    let lignes = lignes_des_correspondances(contenu, &ancien);
    match lignes.len() {
        0 => Err("aucune correspondance : le texte « ancien » n'existe pas tel quel dans le fichier (vérifie espaces, indentation et retours à la ligne ; relis la zone avec fichiers_lire par plage). Rien n'a été modifié.".into()),
        1 => {
            let i = contenu.find(&ancien).unwrap_or(0);
            let mut s = String::with_capacity(contenu.len() + nouveau.len());
            s.push_str(&contenu[..i]);
            s.push_str(&nouveau);
            s.push_str(&contenu[i + ancien.len()..]);
            Ok((s, lignes[0]))
        }
        n => {
            let l: Vec<String> = lignes.iter().take(8).map(|x| x.to_string()).collect();
            Err(format!("{n} correspondances (lignes {}) : le texte « ancien » doit être UNIQUE. Ajoute des lignes de contexte autour. Rien n'a été modifié.", l.join(", ")))
        }
    }
}

impl Outil for Editer {
    fn nom(&self) -> &str {
        "editer_fichier"
    }
    fn description(&self) -> &str {
        "modifie un fichier texte en remplaçant un passage EXACT et UNIQUE (ancien → nouveau). Refuse s'il y a 0 ou plusieurs correspondances. À préférer à fichiers_ecrire pour tout changement dans un fichier existant."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "chemin": {"type": "string"},
            "ancien": {"type": "string", "description": "le texte exact à remplacer (unique dans le fichier)"},
            "nouveau": {"type": "string", "description": "le texte qui le remplace (peut être vide pour supprimer)"}}, "required": ["chemin", "ancien", "nouveau"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Modifier
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let p = self.bac.resoudre(texte(args, &["chemin"]))?;
        let ancien = texte(args, &["ancien", "ancien_texte"]);
        let nouveau = texte(args, &["nouveau", "nouveau_texte"]);
        let contenu = std::fs::read_to_string(&p).map_err(|e| format!("lecture impossible (fichier texte UTF-8 attendu) : {e}"))?;
        let (s, ligne) = remplacer_unique(&contenu, ancien, nouveau)?;
        crate::stockage::ecrire_atomique(&p, s).map_err(|e| format!("écriture impossible : {e}"))?;
        Ok(format!("1 remplacement dans {} (ligne {ligne}) : {} → {} lignes.", propre(&p), ancien.lines().count(), nouveau.lines().count()))
    }
}

// ---------------------------------------------------------------- chercher_texte

struct Chercher {
    bac: Bac,
    stop: Arc<AtomicBool>,
}

/// Le filtre « *.rs », « .rs », « rs » ou un morceau de nom de fichier.
fn nom_accepte(nom: &str, filtre: &str) -> bool {
    let f = filtre.trim().to_lowercase();
    if f.is_empty() {
        return true;
    }
    let n = nom.to_lowercase();
    match f.strip_prefix("*.").or_else(|| f.strip_prefix('.')) {
        Some(ext) => n.ends_with(&format!(".{ext}")),
        None if !f.contains('.') && !f.contains('*') && !f.contains('_') => n.ends_with(&format!(".{f}")) || n.contains(&f),
        None => n.contains(f.trim_matches('*')),
    }
}

struct Recherche {
    motif: String,
    sensible: bool,
    filtre: String,
    resultats: Vec<String>,
    fichiers: usize,
    total: usize,
    complet: bool,
}

fn parcourir(dir: &Path, r: &mut Recherche, stop: &AtomicBool) {
    let Ok(entrees) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<_> = entrees.flatten().collect();
    v.sort_by_key(|e| e.file_name());
    for e in v {
        if stop.load(Ordering::Relaxed) || r.fichiers >= MAX_FICHIERS {
            r.complet = false;
            return;
        }
        let Ok(t) = e.file_type() else { continue };
        let nom = e.file_name().to_string_lossy().to_string();
        if t.is_dir() {
            if !DOSSIERS_IGNORES.contains(&nom.as_str()) {
                parcourir(&e.path(), r, stop);
            }
        } else if t.is_file() && nom_accepte(&nom, &r.filtre) {
            if e.metadata().map(|m| m.len() > 2_000_000).unwrap_or(true) {
                continue;
            }
            let Ok(b) = std::fs::read(e.path()) else { continue };
            if b.contains(&0) {
                continue;
            }
            let t = String::from_utf8_lossy(&b);
            r.fichiers += 1;
            for (i, l) in t.lines().enumerate() {
                let trouve = if r.sensible { l.contains(&r.motif) } else { l.to_lowercase().contains(&r.motif) };
                if trouve {
                    r.total += 1;
                    if r.resultats.len() < MAX_RESULTATS {
                        r.resultats.push(format!("{}:{}: {}", propre(&e.path()), i + 1, l.trim().chars().take(200).collect::<String>()));
                    }
                }
            }
        }
    }
}

impl Outil for Chercher {
    fn nom(&self) -> &str {
        "chercher_texte"
    }
    fn description(&self) -> &str {
        "cherche un texte (sans tenir compte des majuscules) dans les fichiers d'un dossier, récursivement ; renvoie chemin:ligne: texte (100 résultats au plus). Ignore target, .git, etc."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {
            "motif": {"type": "string", "description": "le texte cherché (littéral, pas une expression régulière)"},
            "dossier": {"type": "string", "description": "dossier où chercher (par défaut : premier dossier du bac à sable)"},
            "filtre": {"type": "string", "description": "fichiers concernés : « *.rs », « .toml », « py »… (facultatif)"},
            "sensible_casse": {"type": "boolean"}}, "required": ["motif"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Lire
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let motif = texte(args, &["motif", "q"]).to_string();
        if motif.is_empty() {
            return Err("paramètre « motif » manquant".into());
        }
        let d = texte(args, &["dossier", "chemin"]);
        let racine = if d.trim().is_empty() { self.bac.premier().ok_or("aucun dossier dans le bac à sable : précise « dossier »")? } else { self.bac.resoudre(d)? };
        if !racine.is_dir() {
            return Err(format!("« {} » n'est pas un dossier", propre(&racine)));
        }
        let sensible = args["sensible_casse"].as_bool().unwrap_or(false);
        let mut r = Recherche { motif: if sensible { motif.clone() } else { motif.to_lowercase() }, sensible, filtre: texte(args, &["filtre"]).to_string(), resultats: vec![], fichiers: 0, total: 0, complet: true };
        parcourir(&racine, &mut r, &self.stop);
        let mut s = format!("{} correspondance(s) pour « {motif} » dans {} fichier(s) de {}", r.total, r.fichiers, propre(&racine));
        if r.total > r.resultats.len() {
            s.push_str(&format!(" ; les {} premières sont affichées (affine avec dossier ou filtre)", r.resultats.len()));
        }
        if !r.complet {
            s.push_str(" ; recherche interrompue ou limitée");
        }
        for l in &r.resultats {
            s.push('\n');
            s.push_str(l);
        }
        Ok(s)
    }
}

// ---------------------------------------------------------------- compiler_jarvis / tester_jarvis

struct Cargo {
    bac: Bac,
    stop: Arc<AtomicBool>,
    test: bool,
}

fn nom_simple(s: &str) -> bool {
    !s.is_empty() && s.len() <= 60 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Le dossier du crate : `<racine>\jarvis\<crate>` ou `<racine>\<crate>`, pour chaque dossier du bac à sable et ses parents.
pub fn trouver_crate(racines: &[PathBuf], nom: &str) -> Option<PathBuf> {
    for r in racines {
        for base in r.ancestors().take(6) {
            for c in [base.join("jarvis").join(nom), base.join(nom)] {
                if c.join("Cargo.toml").is_file() {
                    return Some(c);
                }
            }
        }
    }
    None
}

struct Sortie {
    code: Option<i32>,
    texte: String,
    delai: bool,
    stop: bool,
    duree: Duration,
}

/// Lance `cargo` dans `dir` : sans fenêtre, avec un délai, le bouton Stop, et sortie fusionnée (stdout puis stderr).
fn lancer_cargo(dir: &Path, args: &[String], delai: Duration, stop: &AtomicBool) -> Result<Sortie, String> {
    use std::os::windows::process::CommandExt;
    let mut enfant = Command::new("cargo")
        .args(args)
        .current_dir(dir)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| format!("cargo n'a pas démarré : {e}"))?;
    let lire = |mut flux: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = (&mut flux).take(8_000_000).read_to_end(&mut b);
            let _ = std::io::copy(&mut flux, &mut std::io::sink());
            b
        })
    };
    let (so, se) = (lire(Box::new(enfant.stdout.take().unwrap())), lire(Box::new(enfant.stderr.take().unwrap())));
    let debut = Instant::now();
    let (mut en_delai, mut arrete) = (false, false);
    let code = loop {
        if let Ok(Some(s)) = enfant.try_wait() {
            break s.code();
        }
        if stop.load(Ordering::Relaxed) {
            arrete = true;
        } else if debut.elapsed() > delai {
            en_delai = true;
        }
        if arrete || en_delai {
            // tue cargo ET ses enfants (rustc, l'éditeur de liens)
            let _ = Command::new("taskkill").args(["/PID", &enfant.id().to_string(), "/T", "/F"]).creation_flags(0x0800_0000).stdout(Stdio::null()).stderr(Stdio::null()).status();
            let _ = enfant.kill();
            let _ = enfant.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut texte = String::from_utf8_lossy(&so.join().unwrap_or_default()).into_owned();
    texte.push('\n');
    texte.push_str(&String::from_utf8_lossy(&se.join().unwrap_or_default()));
    Ok(Sortie { code, texte, delai: en_delai, stop: arrete, duree: debut.elapsed() })
}

fn est_ligne_erreur(l: &str) -> bool {
    let t = l.trim_start();
    t.starts_with("error") || t.contains(": error") || t.contains(": error[") || t.contains("error:") || t.starts_with("thread '") || t.contains("panicked at")
}

/// Ne garde que les erreurs et le résumé : jamais les lignes « Compiling ».
pub fn filtrer(sortie: &str, test: bool, reussi: bool) -> String {
    let lignes: Vec<&str> = sortie.lines().collect();
    let mut gardees: Vec<String> = Vec::new();
    let mut vus = std::collections::HashSet::new();
    let mut ajouter = |l: &str, g: &mut Vec<String>| {
        let l = l.trim_end();
        if !l.is_empty() && vus.insert(l.to_string()) {
            g.push(l.chars().take(400).collect());
        }
    };
    if !reussi {
        for l in lignes.iter().filter(|l| est_ligne_erreur(l)) {
            ajouter(l, &mut gardees);
        }
    }
    let avertissements: Vec<&&str> = lignes.iter().filter(|l| l.contains("generated") && l.contains("warning")).collect();
    if test {
        if let Some(i) = lignes.iter().position(|l| l.starts_with("failures:")) {
            for l in &lignes[i..] {
                ajouter(l, &mut gardees);
            }
        }
        for l in lignes.iter().filter(|l| l.starts_with("test result:") || (l.starts_with("test ") && l.ends_with("FAILED"))) {
            ajouter(l, &mut gardees);
        }
    }
    for l in avertissements {
        ajouter(l, &mut gardees);
    }
    let mut s = gardees.join("\n");
    if s.chars().count() > MAX_SORTIE {
        s = s.chars().take(MAX_SORTIE).collect::<String>() + "\n(… tronqué)";
    }
    s
}

impl Outil for Cargo {
    fn nom(&self) -> &str {
        if self.test { "tester_jarvis" } else { "compiler_jarvis" }
    }
    fn description(&self) -> &str {
        if self.test {
            "lance cargo test --release dans un crate de Jarvis (studio, barre, voix, lanceur, fond…) ; ne renvoie que les échecs et le résumé. Délai 15 min par défaut."
        } else {
            "lance cargo build --release dans un crate de Jarvis (studio, barre, voix, lanceur, fond…) ; ne renvoie que les erreurs et le résumé. Délai 15 min par défaut."
        }
    }
    fn schema(&self) -> Value {
        let mut p = json!({
            "crate": {"type": "string", "description": "nom du dossier du crate : studio, barre, voix, lanceur, fond, registre…"},
            "features": {"type": "string", "description": "fonctionnalités cargo, ex. « reels » pour voix (facultatif)"},
            "target_dir": {"type": "string", "description": "autre dossier de sortie, ex. « target-test » quand l'exe de la barre est verrouillé (facultatif)"},
            "delai_s": {"type": "integer", "description": "délai en secondes (1800 au plus)"}});
        if self.test {
            p["filtre"] = json!({"type": "string", "description": "ne lance que les tests dont le nom contient ce texte (facultatif)"});
        }
        json!({"type": "object", "properties": p, "required": ["crate"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Modifier
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let nom = texte(args, &["crate", "nom"]).trim().to_string();
        if !nom_simple(&nom) {
            return Err("paramètre « crate » invalide : un nom de dossier simple (studio, barre, voix…)".into());
        }
        let dir = trouver_crate(&self.bac.racines(), &nom).ok_or_else(|| format!("crate « {nom} » introuvable : le dossier du dépôt Jarvis doit être dans Réglages > Bac à sable (cherché : <dépôt>\\jarvis\\{nom}\\Cargo.toml)"))?;
        let delai = Duration::from_secs(args["delai_s"].as_u64().unwrap_or(900).clamp(1, 1800));
        compiler_dans(&dir, self.test, args["features"].as_str(), args["target_dir"].as_str(), args["filtre"].as_str(), delai, &self.stop)
    }
}

/// Compile ou teste le crate de `dir`. `Ok` = succès (résumé), `Err` = échec (erreurs filtrées).
pub fn compiler_dans(dir: &Path, test: bool, features: Option<&str>, target_dir: Option<&str>, filtre: Option<&str>, delai: Duration, stop: &AtomicBool) -> Result<String, String> {
    let mut a: Vec<String> = vec![if test { "test" } else { "build" }.into(), "--release".into(), "--message-format".into(), "short".into()];
    if let Some(f) = features.map(str::trim).filter(|f| !f.is_empty()) {
        if !f.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ',' | ' ')) {
            return Err("paramètre « features » invalide".into());
        }
        a.extend(["--features".into(), f.to_string()]);
    }
    if let Some(t) = target_dir.map(str::trim).filter(|t| !t.is_empty()) {
        if !nom_simple(t) {
            return Err("paramètre « target_dir » invalide : un nom de dossier simple (target-test)".into());
        }
        a.extend(["--target-dir".into(), t.to_string()]);
    }
    if test {
        if let Some(f) = filtre.map(str::trim).filter(|f| !f.is_empty()) {
            a.extend(["--".into(), f.to_string()]);
        }
    }
    let nom = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let s = lancer_cargo(dir, &a, delai, stop)?;
    let secondes = s.duree.as_secs();
    if s.stop {
        return Err("interrompu par le bouton Stop".into());
    }
    if s.delai {
        return Err(format!("arrêté : délai de {} s dépassé ({nom})", delai.as_secs()));
    }
    let reussi = s.code == Some(0);
    let corps = filtrer(&s.texte, test, reussi);
    let action = if test { "cargo test" } else { "cargo build" };
    if reussi {
        Ok(format!("{action} --release OK pour {nom} ({secondes} s).{}", if corps.is_empty() { String::new() } else { format!("\n{corps}") }))
    } else {
        let corps = if corps.is_empty() { s.texte.lines().rev().filter(|l| !l.trim().is_empty()).take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n") } else { corps };
        Err(format!("{action} --release ÉCHEC pour {nom} (code {}, {secondes} s) :\n{corps}", s.code.map(|c| c.to_string()).unwrap_or_else(|| "aucun".into())))
    }
}

// ---------------------------------------------------------------- guide_jarvis

struct Guide;

impl Outil for Guide {
    fn nom(&self) -> &str {
        "guide_jarvis"
    }
    fn description(&self) -> &str {
        "renvoie le guide du projet Jarvis (AGENTS.md) : « B » = travailler sur le code (carte, commandes, règles, méthode ; par défaut), « A » = Jarvis en bref, « C » = règles des sous-agents."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"partie": {"type": "string", "description": "A, B ou C (B par défaut)"}}})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Lire
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        match texte(args, &["partie"]).trim().to_uppercase().as_str() {
            "A" => Ok(crate::contexte::partie_a()),
            "C" => Ok(crate::contexte::partie_c()),
            "B" | "" => Ok(crate::contexte::partie_b()),
            autre => Err(format!("partie « {autre} » inconnue : A, B ou C")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jarvis_outils_code_{nom}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn edition_unique_zero_et_plusieurs_correspondances() {
        let c = "fn a() {}\nfn b() {}\nfn a2() {}\n";
        let (n, l) = remplacer_unique(c, "fn b() {}", "fn b() { 1 }").unwrap();
        assert_eq!(n, "fn a() {}\nfn b() { 1 }\nfn a2() {}\n");
        assert_eq!(l, 2);
        let e0 = remplacer_unique(c, "fn z()", "x").unwrap_err();
        assert!(e0.contains("aucune correspondance") && e0.contains("Rien n'a été modifié"), "{e0}");
        let e2 = remplacer_unique(c, "fn a", "x").unwrap_err();
        assert!(e2.contains("2 correspondances") && e2.contains("lignes 1, 3"), "{e2}");
        assert!(remplacer_unique(c, "", "x").is_err());
        // fichier en CRLF, ancien texte écrit avec des \n
        let (n, _) = remplacer_unique("a\r\nb\r\nc\r\n", "a\nb", "x\ny").unwrap();
        assert_eq!(n, "x\r\ny\r\nc\r\n");
        // accents
        assert_eq!(remplacer_unique("é à ü", "à", "a").unwrap().0, "é a ü");
    }

    #[test]
    fn editer_fichier_sur_disque_ne_touche_pas_au_fichier_en_cas_de_refus() {
        let d = temp("editer");
        let f = d.join("x.rs");
        std::fs::write(&f, "un\ndeux\nun\n").unwrap();
        let bac = Bac::pour_test(vec![std::fs::canonicalize(&d).unwrap()]);
        let o = Editer { bac };
        let a = |anc: &str, nou: &str| json!({"chemin": f.display().to_string(), "ancien": anc, "nouveau": nou});
        assert!(o.executer(&a("un", "1")).unwrap_err().contains("2 correspondances"));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "un\ndeux\nun\n");
        assert!(o.executer(&a("trois", "3")).unwrap_err().contains("aucune correspondance"));
        o.executer(&a("deux", "2")).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "un\n2\nun\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn chercher_texte_avec_lignes_et_filtre() {
        let d = temp("chercher");
        std::fs::create_dir_all(d.join("target")).unwrap();
        std::fs::write(d.join("a.rs"), "fn main() {}\n// Accolade ici\n").unwrap();
        std::fs::write(d.join("b.txt"), "accolade aussi\n").unwrap();
        std::fs::write(d.join("target").join("c.rs"), "accolade ignorée\n").unwrap();
        let bac = Bac::pour_test(vec![std::fs::canonicalize(&d).unwrap()]);
        let o = Chercher { bac, stop: Arc::new(AtomicBool::new(false)) };
        let r = o.executer(&json!({"motif": "accolade"})).unwrap();
        assert!(r.contains("2 correspondance") && r.contains("a.rs:2:") && r.contains("b.txt:1:") && !r.contains("ignorée"), "{r}");
        let r = o.executer(&json!({"motif": "accolade", "filtre": "*.rs"})).unwrap();
        assert!(r.contains("1 correspondance") && !r.contains("b.txt"), "{r}");
        let r = o.executer(&json!({"motif": "accolade", "sensible_casse": true})).unwrap();
        assert!(r.contains("1 correspondance") && r.contains("b.txt"), "{r}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn compiler_renvoie_les_erreurs_filtrees_sur_une_petite_crate() {
        let d = temp("cargo");
        let c = d.join("petite");
        std::fs::create_dir_all(c.join("src")).unwrap();
        std::fs::write(c.join("Cargo.toml"), "[package]\nname = \"petite\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n").unwrap();
        let stop = AtomicBool::new(false);
        let go = |test: bool| compiler_dans(&c, test, None, Some("cible-test"), None, Duration::from_secs(300), &stop);
        // erreur de compilation
        std::fs::write(c.join("src/main.rs"), "fn main() {\n    let x: i32 = \"a\";\n}\n").unwrap();
        let e = go(false).unwrap_err();
        assert!(e.contains("ÉCHEC") && e.contains("mismatched types") && e.contains("main.rs:2"), "{e}");
        assert!(!e.contains("Compiling") && e.lines().count() < 15, "{e}");
        // succès
        std::fs::write(c.join("src/main.rs"), "fn main() {}\n#[cfg(test)]\nmod t {\n    #[test]\n    fn ok() {}\n    #[test]\n    fn rate() {\n        assert_eq!(1, 2);\n    }\n}\n").unwrap();
        let ok = go(false).unwrap();
        assert!(ok.contains("OK pour petite"), "{ok}");
        // un test qui échoue : seulement l'échec et le résumé
        let t = go(true).unwrap_err();
        assert!(t.contains("rate") && t.contains("test result: FAILED") && !t.contains("running 2 tests"), "{t}");
        // crate inconnu et nom dangereux
        assert!(trouver_crate(&[d.clone()], "nexistepas").is_none());
        assert_eq!(trouver_crate(&[d.clone()], "petite"), Some(c.clone()));
        assert!(!nom_simple("..\\x") && !nom_simple("a b") && nom_simple("voix-ecoute"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
