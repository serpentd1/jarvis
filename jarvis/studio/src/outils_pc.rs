//! Les outils de l'ordinateur : fichiers (limités au bac à sable), ouvrir, PowerShell, liste d'étapes.
//! Chaque outil porte son niveau (Lire / Modifier / Dangereux) ; l'accord est demandé par la boucle d'agent (`routeur`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::autorisations::Niveau;
use crate::outils::{ConfigOutils, Outil};
use crate::stockage::EtapePlan;

const MAX_LECTURE: usize = 20_000;
const MAX_SORTIE_PS: usize = 8_000;

pub fn tous(cfg: &ConfigOutils) -> Vec<Box<dyn Outil>> {
    let bac = Bac { dossiers: cfg.sandbox.iter().filter_map(|d| std::fs::canonicalize(d.trim()).ok()).collect(), libre: cfg.libre };
    vec![
        Box::new(Fichiers { bac: bac.clone(), op: Op::Lister }),
        Box::new(Fichiers { bac: bac.clone(), op: Op::Lire }),
        Box::new(Fichiers { bac: bac.clone(), op: Op::Ecrire }),
        Box::new(Fichiers { bac: bac.clone(), op: Op::Deplacer }),
        Box::new(Fichiers { bac, op: Op::Supprimer }),
        Box::new(Ouvrir),
        Box::new(PowerShell { cfg: cfg.clone() }),
        Box::new(PlanMaj { em: cfg.em.clone() }),
        Box::new(PlanCocher { em: cfg.em.clone() }),
    ]
}

// ---------------------------------------------------------------- bac à sable

#[derive(Clone)]
struct Bac {
    dossiers: Vec<PathBuf>,
    libre: bool,
}

impl Bac {
    /// Le chemin réel, vérifié : il doit être dans un dossier du bac à sable (sauf mode Tout autoriser).
    fn resoudre(&self, chemin: &str) -> Result<PathBuf, String> {
        let chemin = chemin.trim();
        if chemin.is_empty() {
            return Err("chemin manquant".into());
        }
        let mut p = PathBuf::from(chemin);
        if p.is_relative() {
            match self.dossiers.first() {
                Some(b) => p = b.join(p),
                None if !self.libre => return Err(self.refus()),
                None => {}
            }
        }
        let reel = match std::fs::canonicalize(&p) {
            Ok(r) => r,
            Err(_) => {
                // fichier à créer : on vérifie son dossier parent
                let nom = p.file_name().ok_or("chemin invalide")?.to_owned();
                let parent = p.parent().filter(|x| !x.as_os_str().is_empty()).ok_or("chemin invalide")?;
                std::fs::canonicalize(parent).map_err(|_| format!("le dossier « {} » n'existe pas", parent.display()))?.join(nom)
            }
        };
        if !self.libre && !self.dossiers.iter().any(|d| reel.starts_with(d)) {
            return Err(self.refus());
        }
        Ok(reel)
    }

    fn refus(&self) -> String {
        if self.dossiers.is_empty() {
            "accès refusé : aucun dossier n'est autorisé dans Réglages > Bac à sable".into()
        } else {
            format!("accès refusé : ce chemin est hors du bac à sable (dossiers autorisés : {})", self.dossiers.iter().map(|d| d.display().to_string().trim_start_matches(r"\\?\").to_string()).collect::<Vec<_>>().join(" ; "))
        }
    }

    fn est_racine(&self, p: &Path) -> bool {
        self.dossiers.iter().any(|d| d == p)
    }
}

#[derive(Clone, Copy)]
enum Op {
    Lister,
    Lire,
    Ecrire,
    Deplacer,
    Supprimer,
}

struct Fichiers {
    bac: Bac,
    op: Op,
}

fn propre(p: &Path) -> String {
    p.display().to_string().trim_start_matches(r"\\?\").to_string()
}

impl Outil for Fichiers {
    fn nom(&self) -> &str {
        match self.op {
            Op::Lister => "fichiers_lister",
            Op::Lire => "fichiers_lire",
            Op::Ecrire => "fichiers_ecrire",
            Op::Deplacer => "fichiers_deplacer",
            Op::Supprimer => "fichiers_supprimer",
        }
    }
    fn description(&self) -> &str {
        match self.op {
            Op::Lister => "liste le contenu d'un dossier du bac à sable",
            Op::Lire => "lit un fichier texte du bac à sable (20 000 caractères au plus)",
            Op::Ecrire => "écrit (ou ajoute à) un fichier texte du bac à sable",
            Op::Deplacer => "déplace ou renomme un fichier ou dossier du bac à sable",
            Op::Supprimer => "envoie un fichier ou dossier du bac à sable à la corbeille Windows",
        }
    }
    fn schema(&self) -> Value {
        let chemin = json!({"type": "string", "description": "chemin complet (ou relatif au premier dossier du bac à sable)"});
        match self.op {
            Op::Lister | Op::Lire | Op::Supprimer => json!({"type": "object", "properties": {"chemin": chemin}, "required": ["chemin"]}),
            Op::Ecrire => json!({"type": "object", "properties": {"chemin": chemin, "contenu": {"type": "string"}, "ajouter": {"type": "boolean", "description": "true pour ajouter à la fin au lieu d'écraser"}}, "required": ["chemin", "contenu"]}),
            Op::Deplacer => json!({"type": "object", "properties": {"source": {"type": "string"}, "destination": {"type": "string"}}, "required": ["source", "destination"]}),
        }
    }
    fn niveau(&self) -> Niveau {
        match self.op {
            Op::Lister | Op::Lire => Niveau::Lire,
            Op::Ecrire | Op::Deplacer => Niveau::Modifier,
            Op::Supprimer => Niveau::Dangereux,
        }
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let texte = |k: &str| args[k].as_str().unwrap_or("").to_string();
        match self.op {
            Op::Lister => {
                let p = self.bac.resoudre(&texte("chemin"))?;
                let mut lignes: Vec<String> = std::fs::read_dir(&p)
                    .map_err(|e| format!("lecture du dossier impossible : {e}"))?
                    .flatten()
                    .map(|e| {
                        let m = e.metadata().ok();
                        let nom = e.file_name().to_string_lossy().to_string();
                        match m {
                            Some(m) if m.is_dir() => format!("[dossier] {nom}"),
                            Some(m) => format!("{nom} ({} octets)", m.len()),
                            None => nom,
                        }
                    })
                    .collect();
                lignes.sort();
                let n = lignes.len();
                lignes.truncate(200);
                Ok(format!("{} : {n} élément(s)\n{}", propre(&p), lignes.join("\n")))
            }
            Op::Lire => {
                let p = self.bac.resoudre(&texte("chemin"))?;
                let mut b = Vec::new();
                std::fs::File::open(&p).map_err(|e| format!("ouverture impossible : {e}"))?.take(2_000_000).read_to_end(&mut b).map_err(|e| e.to_string())?;
                let t = String::from_utf8_lossy(&b).into_owned();
                let trop = t.chars().count() > MAX_LECTURE;
                Ok(format!("{}{}", t.chars().take(MAX_LECTURE).collect::<String>(), if trop { "\n(… tronqué)" } else { "" }))
            }
            Op::Ecrire => {
                let p = self.bac.resoudre(&texte("chemin"))?;
                let c = texte("contenu");
                if args["ajouter"].as_bool().unwrap_or(false) {
                    use std::io::Write;
                    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| e.to_string())?;
                    f.write_all(c.as_bytes()).map_err(|e| e.to_string())?;
                } else {
                    std::fs::write(&p, &c).map_err(|e| format!("écriture impossible : {e}"))?;
                }
                Ok(format!("{} octets écrits dans {}", c.len(), propre(&p)))
            }
            Op::Deplacer => {
                let s = self.bac.resoudre(&texte("source"))?;
                let d = self.bac.resoudre(&texte("destination"))?;
                if self.bac.est_racine(&s) {
                    return Err("on ne déplace pas un dossier racine du bac à sable".into());
                }
                std::fs::rename(&s, &d).map_err(|e| format!("déplacement impossible : {e}"))?;
                Ok(format!("{} déplacé vers {}", propre(&s), propre(&d)))
            }
            Op::Supprimer => {
                let p = self.bac.resoudre(&texte("chemin"))?;
                if self.bac.est_racine(&p) {
                    return Err("on ne supprime pas un dossier racine du bac à sable".into());
                }
                corbeille(&p)?;
                Ok(format!("{} envoyé à la corbeille", propre(&p)))
            }
        }
    }
}

/// Envoie vers la corbeille Windows (SHFileOperationW avec FOF_ALLOWUNDO).
fn corbeille(p: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    let mut chemin: Vec<u16> = propre(p).encode_utf16().collect();
    chemin.extend([0, 0]);
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = chemin.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as _;
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted != 0 {
        return Err(format!("la corbeille a refusé l'opération (code {r:#x}) : rien n'a été supprimé"));
    }
    Ok(())
}

// ---------------------------------------------------------------- ouvrir

/// Ouvre une adresse web, un fichier ou une application avec Windows (ShellExecute). Sert aussi aux liens cliquables.
pub fn ouvrir_cible(cible: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let (op, fichier) = (w("open"), w(cible));
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), fichier.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    if (r as usize) > 32 { Ok(()) } else { Err(format!("Windows n'a pas pu ouvrir « {cible} » (code {})", r as usize)) }
}

pub fn ouvrir_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = ouvrir_cible(url);
    }
}

struct Ouvrir;

impl Outil for Ouvrir {
    fn nom(&self) -> &str {
        "ouvrir"
    }
    fn description(&self) -> &str {
        "ouvre une adresse web dans le navigateur, ou une application / un fichier / un dossier sur le PC"
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"cible": {"type": "string", "description": "URL, nom d'application (notepad, calc…) ou chemin"}}, "required": ["cible"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Modifier
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let c = args["cible"].as_str().or_else(|| args["url"].as_str()).unwrap_or("").trim().to_string();
        if c.is_empty() {
            return Err("paramètre « cible » manquant".into());
        }
        ouvrir_cible(&c)?;
        Ok(format!("« {c} » ouvert"))
    }
}

// ---------------------------------------------------------------- PowerShell

struct PowerShell {
    cfg: ConfigOutils,
}

impl Outil for PowerShell {
    fn nom(&self) -> &str {
        "powershell"
    }
    fn description(&self) -> &str {
        "exécute une commande PowerShell (sortie limitée à 8 000 caractères, délai maximum 60 s)"
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"commande": {"type": "string"}, "delai_s": {"type": "integer", "description": "délai en secondes, 60 au plus"}}, "required": ["commande"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Dangereux
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        use std::os::windows::process::CommandExt;
        let cmd = args["commande"].as_str().unwrap_or("").trim().to_string();
        if cmd.is_empty() {
            return Err("paramètre « commande » manquant".into());
        }
        let delai = Duration::from_secs(args["delai_s"].as_u64().unwrap_or(60).clamp(1, 60));
        let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {cmd}");
        let mut enfant = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .map_err(|e| format!("PowerShell n'a pas démarré : {e}"))?;
        let lire = |mut flux: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut b = Vec::new();
                let _ = (&mut flux).take(200_000).read_to_end(&mut b);
                let _ = std::io::copy(&mut flux, &mut std::io::sink());
                b
            })
        };
        let (so, se) = (lire(Box::new(enfant.stdout.take().unwrap())), lire(Box::new(enfant.stderr.take().unwrap())));
        let debut = Instant::now();
        let mut fin_message = String::new();
        let code = loop {
            if let Ok(Some(s)) = enfant.try_wait() {
                break s.code();
            }
            if self.cfg.stop.load(Ordering::Relaxed) {
                let _ = enfant.kill();
                fin_message = "\n(commande interrompue par le bouton Stop)".into();
                break None;
            }
            if debut.elapsed() > delai {
                let _ = enfant.kill();
                fin_message = format!("\n(commande arrêtée : délai de {} s dépassé)", delai.as_secs());
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let sortie = String::from_utf8_lossy(&so.join().unwrap_or_default()).into_owned();
        let erreur = String::from_utf8_lossy(&se.join().unwrap_or_default()).into_owned();
        let mut t = sortie;
        if !erreur.trim().is_empty() {
            t.push_str(&format!("\n[erreurs]\n{erreur}"));
        }
        if t.chars().count() > MAX_SORTIE_PS {
            t = t.chars().take(MAX_SORTIE_PS).collect::<String>() + "\n(… sortie tronquée)";
        }
        t.push_str(&fin_message);
        t.push_str(&format!("\n(code de sortie : {})", code.map(|c| c.to_string()).unwrap_or_else(|| "aucun".into())));
        Ok(t.trim().to_string())
    }
}

// ---------------------------------------------------------------- liste d'étapes

pub(crate) struct PlanMaj {
    pub(crate) em: crate::activite::Emetteur,
}

pub(crate) struct PlanCocher {
    pub(crate) em: crate::activite::Emetteur,
}

impl Outil for PlanMaj {
    fn nom(&self) -> &str {
        "plan_maj"
    }
    fn description(&self) -> &str {
        "affiche ou met à jour ta liste d'étapes (cases à cocher) pour que l'utilisateur suive ton avancement. Renvoie toujours la liste complète."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"etapes": {"type": "array", "description": "la liste complète des étapes", "items": {"type": "object", "properties": {"texte": {"type": "string"}, "fait": {"type": "boolean"}}, "required": ["texte"]}}}, "required": ["etapes"]})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Lire
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let liste = args["etapes"].as_array().ok_or("paramètre « etapes » manquant (liste d'objets {texte, fait})")?;
        let etapes: Vec<EtapePlan> = liste
            .iter()
            .filter_map(|e| match e {
                Value::String(s) => Some(EtapePlan { texte: s.clone(), fait: false }),
                _ => Some(EtapePlan { texte: e["texte"].as_str()?.to_string(), fait: e["fait"].as_bool().unwrap_or(false) }),
            })
            .collect();
        let n = etapes.len();
        let faites = etapes.iter().filter(|e| e.fait).count();
        self.em.plan(etapes);
        Ok(format!("Liste mise à jour : {faites}/{n} étapes faites."))
    }
}

impl Outil for PlanCocher {
    fn nom(&self) -> &str {
        "plan_cocher"
    }
    fn description(&self) -> &str {
        "coche des étapes de ta liste (plan_maj) quand elles sont terminées. « etapes » : numéros des étapes faites (à partir de 1) ; sans paramètre, coche la première étape non faite."
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {"etapes": {"type": "array", "description": "numéros (à partir de 1) des étapes terminées", "items": {"type": "integer"}}}})
    }
    fn niveau(&self) -> Niveau {
        Niveau::Lire
    }
    fn executer(&self, args: &Value) -> Result<String, String> {
        let mut etapes = self.em.plan_actuel();
        if etapes.is_empty() {
            return Err("aucune liste d'étapes : crée-la d'abord avec plan_maj".into());
        }
        let nums: Vec<usize> = args["etapes"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|n| n as usize).collect()).unwrap_or_default();
        if nums.is_empty() {
            if let Some(e) = etapes.iter_mut().find(|e| !e.fait) {
                e.fait = true;
            }
        } else {
            for n in nums {
                if let Some(e) = n.checked_sub(1).and_then(|i| etapes.get_mut(i)) {
                    e.fait = true;
                }
            }
        }
        let (faites, n) = (etapes.iter().filter(|e| e.fait).count(), etapes.len());
        self.em.plan(etapes);
        Ok(format!("Étapes cochées : {faites}/{n} faites."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn cfg(sandbox: &Path, libre: bool) -> ConfigOutils {
        let (tx, _rx) = std::sync::mpsc::channel();
        let em = crate::activite::Emetteur::new(tx, eframe::egui::Context::default(), 1, 2);
        ConfigOutils { sandbox: vec![sandbox.display().to_string()], libre, brave: None, tavily: None, em, stop: Arc::new(AtomicBool::new(false)) }
    }

    fn outil<'a>(v: &'a [Box<dyn Outil>], nom: &str) -> &'a dyn Outil {
        v.iter().find(|o| o.nom() == nom).map(|o| o.as_ref()).unwrap()
    }

    #[test]
    fn bac_a_sable_et_corbeille() {
        let base = std::env::temp_dir().join(format!("jarvis_studio_test_{}", std::process::id()));
        let bac = base.join("bac");
        std::fs::create_dir_all(&bac).unwrap();
        let o = tous(&cfg(&bac, false));
        let f = bac.join("a.txt");
        // écrire et lire dans le bac
        outil(&o, "fichiers_ecrire").executer(&json!({"chemin": f.display().to_string(), "contenu": "bonjour"})).unwrap();
        assert_eq!(outil(&o, "fichiers_lire").executer(&json!({"chemin": f.display().to_string()})).unwrap(), "bonjour");
        assert!(outil(&o, "fichiers_lister").executer(&json!({"chemin": bac.display().to_string()})).unwrap().contains("a.txt"));
        // hors du bac : refusé, y compris par « .. »
        let dehors = base.join("dehors.txt");
        assert!(outil(&o, "fichiers_ecrire").executer(&json!({"chemin": dehors.display().to_string(), "contenu": "x"})).unwrap_err().contains("hors du bac"));
        let astuce = format!("{}\\..\\dehors.txt", bac.display());
        assert!(outil(&o, "fichiers_ecrire").executer(&json!({"chemin": astuce, "contenu": "x"})).is_err());
        assert!(!dehors.exists());
        // mode Tout autoriser : plus de limite
        let o2 = tous(&cfg(&bac, true));
        outil(&o2, "fichiers_ecrire").executer(&json!({"chemin": dehors.display().to_string(), "contenu": "x"})).unwrap();
        assert!(dehors.exists());
        // suppression : vers la corbeille
        outil(&o, "fichiers_supprimer").executer(&json!({"chemin": f.display().to_string()})).unwrap();
        assert!(!f.exists());
        assert!(outil(&o, "fichiers_supprimer").executer(&json!({"chemin": bac.display().to_string()})).is_err(), "la racine du bac ne se supprime pas");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn powershell_sortie_et_delai() {
        let o = tous(&cfg(&std::env::temp_dir(), false));
        let r = outil(&o, "powershell").executer(&json!({"commande": "Write-Output 'salut é'"})).unwrap();
        assert!(r.contains("salut é"), "{r}");
        let r = outil(&o, "powershell").executer(&json!({"commande": "Start-Sleep -Seconds 20", "delai_s": 1})).unwrap();
        assert!(r.contains("délai"), "{r}");
    }
}