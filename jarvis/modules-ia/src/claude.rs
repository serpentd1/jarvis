//! « Hey Jarvis, qu'est-ce que Claude fait ? » (port de modules/claude.py) : resume ce que Claude Code fait sur ce
//! PC d'apres sa conversation enregistree en local (`~\.claude\projects\*\*.jsonl`) et, si le relais de barre
//! d'etat est branche, les limites d'utilisation (`donnees\claude_barre.json`).

use crate::commun::{debut, maintenant_s, py_str};
use crate::ia;
use jarvis_registre::{Ctx, Module, Registre, Resultat, appel, normaliser};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct Claude;

fn projets() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "~".into())).join(".claude").join("projects")
}

fn mtime(p: &Path) -> f64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn derniere_conversation(dossier: &Path) -> Option<PathBuf> {
    let mut meilleur: Option<(f64, PathBuf)> = None;
    for sous in std::fs::read_dir(dossier).ok()?.flatten() {
        if !sous.path().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(sous.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "jsonl") && p.is_file() {
                let t = mtime(&p);
                if meilleur.as_ref().is_none_or(|(m, _)| t > *m) {
                    meilleur = Some((t, p));
                }
            }
        }
    }
    meilleur.map(|(_, p)| p)
}

/// Les derniers messages et actions de la conversation (seulement la fin du fichier).
fn evenements(fichier: &Path, octets: u64) -> Vec<String> {
    let Ok(mut f) = std::fs::File::open(fichier) else { return vec![] };
    let taille = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(taille.saturating_sub(octets)));
    let mut brut = Vec::new();
    let _ = f.read_to_end(&mut brut);
    let texte = String::from_utf8_lossy(&brut).to_string();
    let mut sortie = Vec::new();
    for ligne in texte.lines().skip(1) {
        let Ok(e) = serde_json::from_str::<Value>(ligne) else { continue };
        let contenu = e.get("message").and_then(|m| m.get("content"));
        let type_ = e.get("type").and_then(Value::as_str);
        match (type_, contenu) {
            (Some("user"), Some(Value::String(c))) if !c.starts_with('<') => sortie.push(format!("L'UTILISATEUR DEMANDE : {}", debut(c, 300))),
            (Some("assistant"), Some(Value::Array(items))) => {
                for c in items {
                    match c.get("type").and_then(Value::as_str) {
                        Some("text") if !c.get("text").and_then(Value::as_str).unwrap_or("").trim().is_empty() => {
                            sortie.push(format!("CLAUDE DIT : {}", debut(c["text"].as_str().unwrap().trim(), 300)));
                        }
                        Some("tool_use") => {
                            let entree = c.get("input").cloned().unwrap_or(Value::Null);
                            let quoi = ["description", "file_path", "summary"].iter().filter_map(|k| entree.get(k)).find(|v| !matches!(v, Value::Null | Value::Bool(false)) && v.as_str() != Some("")).map(py_str).unwrap_or_default();
                            sortie.push(format!("CLAUDE UTILISE {} : {}", c.get("name").map(py_str).unwrap_or_else(|| "None".into()), debut(&quoi, 160)));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let n = sortie.len();
    sortie.split_off(n.saturating_sub(25))
}

/// Les limites 5 h / semaine, d'apres la derniere copie de la barre d'etat (si le relais est branche).
fn limites(fichier: &Path) -> String {
    if maintenant_s() - mtime(fichier) > 3.0 * 3600.0 {
        return String::new();
    }
    let Some(d) = std::fs::read_to_string(fichier).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return String::new() };
    fn chercher(x: &Value, chemin: &str, trouves: &mut Vec<String>) {
        match x {
            Value::Object(o) => {
                for (k, v) in o {
                    let c = if chemin.is_empty() { k.clone() } else { format!("{chemin}.{k}") };
                    chercher(v, &c, trouves);
                }
            }
            Value::Number(_) | Value::String(_) | Value::Bool(_) => {
                let c = chemin.to_lowercase();
                if ["rate", "limit", "five", "seven", "week", "hour"].iter().any(|m| c.contains(m)) {
                    trouves.push(format!("{chemin} = {}", py_str(x)));
                }
            }
            _ => {}
        }
    }
    let mut trouves = Vec::new();
    chercher(&d, "", &mut trouves);
    trouves.truncate(12);
    trouves.join("; ")
}

fn activite(ctx: &Ctx, dossier: &Path) -> Resultat {
    let Some(fichier) = derniere_conversation(dossier) else { return Resultat::echec("Je ne trouve aucune conversation de Claude Code sur ce PC.") };
    let age = maintenant_s() - mtime(&fichier);
    let etat = if age < 90.0 { "Il travaille en ce moment.".to_string() } else { format!("Il ne fait plus rien depuis {} minutes.", (age / 60.0).floor() as i64) };
    let infos = limites(&ctx.dossier_donnees().join("claude_barre.json"));
    let user = format!(
        "Maintenant : {}. {etat}\n\n{}{}",
        crate::commun::heure_hhmm(),
        evenements(&fichier, 400_000).join("\n"),
        if infos.is_empty() { String::new() } else { format!("\n\nLIMITES D'UTILISATION (barre d'état de Claude Code) : {infos}") }
    );
    let resume = ia::discuter(
        ctx,
        &[
            json!({"role": "system", "content": "Tu es Jarvis. On te donne la fin du journal de Claude, l'assistant de programmation de l'utilisateur. Dis en 2 à 3 phrases courtes, en français, en tutoyant l'utilisateur, ce que Claude est en train de faire et ce qu'il vient de faire (lu à voix haute : pas de liste, pas de noms de fichiers compliqués). Si on te donne des limites d'utilisation, termine par une phrase claire sur ce qui est utilisé en pourcentage et quand ça se remet à zéro."}),
            json!({"role": "user", "content": user}),
        ],
        0.3,
        220,
        false,
    );
    let Some(mut resume) = resume else { return Resultat::dire(etat) };
    if infos.is_empty() {
        resume.push_str(" Pour tes limites, il faut d'abord brancher mon relais sur la barre d'état de Claude Code.");
    }
    Resultat::dire(resume)
}

impl Module for Claude {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        reg.outil(
            "activite_claude",
            "Dit ce que Claude (l'assistant de programmation, Claude Code) est en train de faire sur le PC, et les limites d'utilisation (5 heures, semaine).",
            vec![],
            &[],
            move |_| activite(&ctx, &projets()),
        );
        // le lookahead negatif de debut de motif du Python est verifie a la main
        reg.regle(
            r"^(?:.*\bclaude\b.*\b(fait|fais|travaille|en train|occupe|limite|limites|quota|avance|ou en est)\b|.*\b(fait|fais|travaille|limite|limites|quota)\b.*\bclaude\b)",
            11,
            |_, texte| {
                static R: OnceLock<Regex> = OnceLock::new();
                let r = R.get_or_init(|| Regex::new(r"^(?:envoie|ecris|reponds?|dis a)\b").unwrap());
                if r.is_match(&normaliser(texte)) { None } else { Some(vec![appel("activite_claude", json!({}))]) }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_registre::Avant;

    #[test]
    fn evenements_et_limites() {
        let d = std::env::temp_dir().join(format!("jarvis-test-claude-{}", std::process::id()));
        let proj = d.join("p1");
        std::fs::create_dir_all(&proj).unwrap();
        let f = proj.join("s.jsonl");
        let lignes = [
            r#"{"type":"summary"}"#,
            r#"{"type":"user","message":{"content":"corrige le bug"}}"#,
            r#"{"type":"user","message":{"content":"<system> bruit"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":" Je regarde. "},{"type":"tool_use","name":"Read","input":{"file_path":"a.rs"}}]}}"#,
        ];
        std::fs::write(&f, lignes.join("\n")).unwrap();
        // la 1re ligne est toujours ignoree (comme en Python)
        let ev = evenements(&f, 400_000);
        assert_eq!(ev, vec!["L'UTILISATEUR DEMANDE : corrige le bug", "CLAUDE DIT : Je regarde.", "CLAUDE UTILISE Read : a.rs"]);
        assert_eq!(derniere_conversation(&d).unwrap(), f);
        let lim = d.join("claude_barre.json");
        std::fs::write(&lim, r#"{"rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1},"autre":3}}"#).unwrap();
        assert_eq!(limites(&lim), "rate_limits.five_hour.used_percentage = 42.5; rate_limits.five_hour.resets_at = 1; rate_limits.autre = 3");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn regle_claude() {
        let mut reg = Registre::new(crate::commun::ctx_test());
        Claude.installer(&mut reg);
        assert!(matches!(reg.avant("qu'est-ce que Claude fait ?"), Avant::Appels { .. }));
        assert_eq!(reg.avant("envoie un message a claude qui travaille"), Avant::Rien);
    }
}
