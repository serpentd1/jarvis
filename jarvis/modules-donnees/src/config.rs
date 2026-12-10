//! `core/config.py` : lecture de config.toml (avec les valeurs par defaut), ecriture d'une valeur en gardant les
//! commentaires, et le prompt systeme. Le fichier est `JARVIS_CONFIG` s'il est defini, sinon `config.toml` dans le
//! dossier de Jarvis.

use crate::util::{ecrire_texte, ecrire_texte_verrouille, lignes, lire_texte, py_str};
use jarvis_registre::Ctx;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// `config.DEFAUTS`
pub fn defauts() -> Value {
    json!({
        "general": {"nom": "Jarvis", "phrase_demarrage": "Jarvis est prêt.", "lancer_givre": true, "givre_exe": "", "givre_arguments": ""},
        "micro": {"appareil": "", "seuil_activation": 0.5, "silence_fin": 0.6, "duree_max": 20, "attente_debut": 6,
                  "conversation": 5, "conversation_continue": true, "fin_conversation": 60, "volume_conversation": 350,
                  "ding": true, "interrompre": true, "couper_en_parlant": true,
                  "mots_pour_couper": 2, "baisser_le_son": true},
        "transcription": {"modele": "large-v3-turbo", "appareil": "auto", "precision": "int8_float16", "mots": "Jarvis, Pronote"},
        "voix": {"voix": "denise", "modele": "", "lenteur": 1.0, "volume": 1.0, "sortie": ""},
        "conversation": {"modele": "nvidia/nemotron-3.5-super-vl-120b-a12b", "mode_casque": false, "couper_apres": 0.3,
                         "seuil_voix_pendant": 0.85, "delai_sortie_ms": 0, "journal_latence": true, "enregistrer_derniere_phrase": false},
        "cerveau": {"ollama_url": "http://127.0.0.1:11434", "modele": "qwen3.5:4b", "modele_rapide": "", "historique": 3,
                    "contexte": 8192, "garder_en_memoire": "30m", "temperature": 0.4},
        "givre": {"url": "http://127.0.0.1:47802"},
        "serveur": {"port": 47801, "port_voix": 47804, "port_modules": 47803},
        "annonces": {"actif": true, "pronote": true, "mail": true, "discord": true, "minuteur": true, "telephone": true,
                     "telephone_applis": false, "ne_pas_deranger": "", "lire_reponses_ile": false},
        "discord": {"confirmer_avant_envoi": true, "memoire": 30},
        "meteo": {"ville": ""},
        "deezer": {"utilisateur": ""},
        "mise_a_jour": {"auto": true, "depot": "", "verifier_toutes_les_heures": 6},
        "applis": {},
        "sites": {},
        "fichiers": {"dossiers": ["bureau", "documents", "telechargements", "images"], "profondeur": 6},
        "concentration": {"minutes": 25, "fermer_sites": ["youtube", "discord", "tiktok", "instagram", "netflix", "twitch"],
                          "fermer_applis": ["discord"]}
    })
}

/// `FICHIER_CONFIG`
pub fn fichier_config(ctx: &Ctx) -> PathBuf {
    match std::env::var("JARVIS_CONFIG") {
        Ok(c) if !c.is_empty() => PathBuf::from(c),
        _ => ctx.dossier_jarvis().join("config.toml"),
    }
}

/// `config.PROMPT`
pub fn prompt(ctx: &Ctx) -> PathBuf {
    ctx.dossier_jarvis().join("prompt-systeme.txt")
}

/// `config.PROMPT_DEFAUT`
pub fn prompt_defaut(ctx: &Ctx) -> PathBuf {
    ctx.dossier_jarvis().join("prompt-systeme.defaut.txt")
}

/// `config.charger()` : config.toml complete par les valeurs par defaut (config.defaut.toml copie s'il manque).
pub fn charger(ctx: &Ctx) -> Value {
    let fichier = fichier_config(ctx);
    let defaut = ctx.dossier_jarvis().join("config.defaut.toml");
    if !fichier.exists() && defaut.exists() {
        let _ = std::fs::copy(&defaut, &fichier);
    }
    let lu: Value = std::fs::read_to_string(&fichier)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| serde_json::to_value(t).ok())
        .unwrap_or_else(|| json!({}));
    let mut sortie = Map::new();
    if let Value::Object(d) = defauts() {
        for (section, valeurs) in d {
            let mut fusion = valeurs.as_object().cloned().unwrap_or_default();
            if let Some(Value::Object(l)) = lu.get(&section) {
                for (k, v) in l {
                    fusion.insert(k.clone(), v.clone());
                }
            }
            sortie.insert(section, Value::Object(fusion));
        }
    }
    Value::Object(sortie)
}

/// `config.ecrire_valeur` : change une valeur dans config.toml (texte, nombre ou oui/non) en gardant les commentaires.
pub fn ecrire_valeur(ctx: &Ctx, section: &str, cle: &str, valeur: &Value) -> std::io::Result<()> {
    let fichier = fichier_config(ctx);
    // lire, changer, écrire sous le verrou du fichier (le Python écrit aussi config.toml), écriture atomique
    jarvis_registre::fichier_sur::avec_verrou(&fichier, || ecrire_valeur_verrouille(&fichier, section, cle, valeur))
}

fn ecrire_valeur_verrouille(fichier: &std::path::Path, section: &str, cle: &str, valeur: &Value) -> std::io::Result<()> {
    let mut l = lignes(&lire_texte(fichier)?);
    let litteral = match valeur {
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        v => format!("\"{}\"", py_str(v).replace('\\', "\\\\").replace('"', "\\\"")),
    };
    let nouvelle = format!("{cle} = {litteral}");
    let (mut debut, mut fin): (Option<usize>, Option<usize>) = (None, None);
    let entete = format!("[{section}]");
    for (i, ligne) in l.iter().enumerate() {
        let s = ligne.trim();
        if s.starts_with('[') {
            if debut.is_some() && fin.is_none() {
                fin = Some(i);
            }
            if s == entete {
                debut = Some(i);
            }
        }
    }
    match debut {
        None => {
            l.push(String::new());
            l.push(entete);
            l.push(nouvelle);
        }
        Some(d) => {
            let bout = fin.unwrap_or(l.len());
            let trouve = (d + 1..bout.max(d + 1)).find(|&i| {
                let t = l[i].trim();
                t.strip_prefix(cle).is_some_and(|reste| reste.trim_start().starts_with('='))
            });
            match trouve {
                Some(i) => l[i] = nouvelle,
                None => l.insert(d + 1, nouvelle),
            }
        }
    }
    ecrire_texte_verrouille(fichier, &(l.join("\n") + "\n"))
}

/// `config.prompt_systeme()` : le prompt de l'IA (lignes `#` retirees) ; copie le defaut s'il manque.
pub fn prompt_systeme(ctx: &Ctx) -> String {
    let (p, d) = (prompt(ctx), prompt_defaut(ctx));
    if !p.is_file() && d.is_file() {
        match lire_texte(&d) {
            Ok(t) => {
                let _ = ecrire_texte(&p, &t);
            }
            Err(_) => return String::new(),
        }
    }
    let Ok(t) = lire_texte(&p) else { return String::new() };
    lignes(&t).into_iter().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_tmp(nom: &str) -> (Ctx, PathBuf) {
        let d = std::env::temp_dir().join(format!("jarvis-donnees-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        (Ctx::nouveau(json!({}), d.clone(), d.join("appdata"), std::sync::Arc::new(jarvis_registre::HoteMuet::default()), std::sync::Arc::new(jarvis_registre::Pont::new())), d)
    }

    #[test]
    fn ecriture_garde_commentaires() {
        let (ctx, d) = ctx_tmp("cfg");
        std::fs::write(d.join("config.toml"), "# haut\r\n[micro]\r\n# seuil\r\nseuil_activation = 0.5\r\nding = true\r\n\r\n[voix]\r\nvoix = \"denise\"\r\n").unwrap();
        ecrire_valeur(&ctx, "micro", "ding", &json!(false)).unwrap();
        ecrire_valeur(&ctx, "micro", "appareil", &json!("WO \"Mic\"")).unwrap();
        ecrire_valeur(&ctx, "voix", "lenteur", &json!(1.2)).unwrap();
        ecrire_valeur(&ctx, "annonces", "actif", &json!(true)).unwrap();
        let t = std::fs::read_to_string(d.join("config.toml")).unwrap();
        assert_eq!(
            t,
            "# haut\r\n[micro]\r\nappareil = \"WO \\\"Mic\\\"\"\r\n# seuil\r\nseuil_activation = 0.5\r\nding = false\r\n\r\n[voix]\r\nlenteur = 1.2\r\nvoix = \"denise\"\r\n\r\n[annonces]\r\nactif = true\r\n"
        );
        let c = charger(&ctx);
        assert_eq!(c["micro"]["ding"], false);
        assert_eq!(c["micro"]["appareil"], "WO \"Mic\"");
        assert_eq!(c["micro"]["silence_fin"], 0.6);
        assert_eq!(c["voix"]["voix"], "denise");
        assert_eq!(c["annonces"]["actif"], true);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn prompt_copie_le_defaut() {
        let (ctx, d) = ctx_tmp("prompt");
        std::fs::write(d.join("prompt-systeme.defaut.txt"), "# commentaire\nTu es Jarvis.\nSois bref.\n").unwrap();
        assert_eq!(prompt_systeme(&ctx), "Tu es Jarvis.\nSois bref.");
        assert!(d.join("prompt-systeme.txt").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }
}
