//! `modules/personnalite.py` : changer la façon de parler de Jarvis à la voix (« sois plus court », « parle comme
//! un pirate », « redeviens normal »). Les consignes sont écrites dans prompt-systeme.txt, sous la ligne
//! « Ajouté à la voix » ; prompt-systeme.defaut.txt reste intact.

use crate::config::{prompt, prompt_defaut, prompt_systeme};
use crate::util::{ecrire_texte, lignes, lire_texte, tronquer};
use jarvis_registre::{Ctx, Module, Param, Registre, Resultat, appel};
use regex_lite::Regex;
use serde_json::json;
use std::sync::OnceLock;

pub const MARQUE: &str = "# ── Ajouté à la voix (« redeviens normal » pour tout enlever) ──";

fn lire(ctx: &Ctx) -> Vec<String> {
    prompt_systeme(ctx); // crée prompt-systeme.txt depuis le défaut s'il manque
    lire_texte(&prompt(ctx)).map(|t| lignes(&t)).unwrap_or_default()
}

fn retire_tiret(l: &str) -> String {
    l.strip_prefix("- ").unwrap_or(l).trim().to_string()
}

pub fn consignes_ajoutees_de(l: &[String]) -> Vec<String> {
    match l.iter().position(|x| x == MARQUE) {
        None => Vec::new(),
        Some(i) => l[i + 1..].iter().filter(|x| !x.trim().is_empty() && !x.starts_with('#')).map(|x| retire_tiret(x)).collect(),
    }
}

pub fn consignes_ajoutees(ctx: &Ctx) -> Vec<String> {
    consignes_ajoutees_de(&lire(ctx))
}

fn enregistrer(ctx: &Ctx, l: &[String]) {
    let _ = ecrire_texte(&prompt(ctx), &(l.join("\n") + "\n"));
}

pub fn ajouter(ctx: &Ctx, consigne: &str) -> Vec<String> {
    let mut l = lire(ctx);
    if !l.iter().any(|x| x == MARQUE) {
        l.push(String::new());
        l.push(MARQUE.to_string());
    }
    l.push(format!("- {consigne}"));
    enregistrer(ctx, &l);
    consignes_ajoutees_de(&l)
}

pub fn retirer_derniere(ctx: &Ctx) -> String {
    let mut l = lire(ctx);
    if consignes_ajoutees_de(&l).is_empty() {
        return String::new();
    }
    let marque = l.iter().position(|x| x == MARQUE).unwrap();
    for i in (marque + 1..l.len()).rev() {
        if !l[i].trim().is_empty() && !l[i].starts_with('#') {
            let enlevee = retire_tiret(&l.remove(i));
            enregistrer(ctx, &l);
            return enlevee;
        }
    }
    String::new()
}

/// Remet le prompt de base (l'ancien est gardé dans prompt-systeme.ancien.txt).
pub fn par_defaut(ctx: &Ctx) -> bool {
    let (p, d) = (prompt(ctx), prompt_defaut(ctx));
    if !d.is_file() {
        return false;
    }
    if p.is_file() {
        let _ = std::fs::copy(&p, p.with_file_name("prompt-systeme.ancien.txt"));
    }
    std::fs::copy(&d, &p).is_ok()
}

fn majuscule(t: &str) -> String {
    let mut c = t.chars();
    match c.next() {
        Some(p) => p.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// `\W*` de Python (Unicode) : saute tout ce qui n'est ni lettre, ni chiffre, ni `_`.
fn saute_non_mots(t: &str) -> &str {
    t.trim_start_matches(|c: char| !(c.is_alphanumeric() || c == '_'))
}

/// Retire `prefixe` (sans tenir compte de la casse) au début de `t`.
fn sans_prefixe_ci<'a>(t: &'a str, prefixe: &str) -> Option<&'a str> {
    let mut it = t.char_indices();
    for p in prefixe.chars() {
        let (_, c) = it.next()?;
        if c.to_lowercase().next() != p.to_lowercase().next() {
            return None;
        }
    }
    Some(it.next().map_or("", |(i, _)| &t[i..]))
}

fn re_prefixe_jarvis() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)^\s*(?:(?:hey|ok|dis)\s+)?jarvis").unwrap())
}

/// « Jarvis, à partir de maintenant sois plus court ! » -> « Sois plus court. »
pub fn nettoyer_consigne(texte: &str) -> String {
    let mut t = texte;
    if let Some(m) = re_prefixe_jarvis().find(t) {
        t = saute_non_mots(&t[m.end()..]);
    }
    let t = t.trim();
    let mut t = t;
    for prefixe in ["à partir de maintenant", "a partir de maintenant", "désormais", "dorénavant", "maintenant"] {
        if let Some(reste) = sans_prefixe_ci(t, prefixe) {
            t = reste.strip_prefix(',').unwrap_or(reste).trim_start();
            break;
        }
    }
    let t = t.trim_matches(|c| " .!?,".contains(c));
    if t.is_empty() { String::new() } else { majuscule(t) + "." }
}

fn re_apres_maintenant() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(?:a partir de maintenant|desormais|dorenavant) .+$").unwrap())
}

pub struct Personnalite;

impl Module for Personnalite {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        reg.outil(
            "personnalite",
            "Change la façon de parler de Jarvis (son prompt système), à la demande : ajouter une consigne (« sois plus court », « parle comme un pirate »), enlever la dernière, revenir au prompt de base, ou dire le prompt actuel.",
            vec![
                ("action", Param::schema(json!({"type": "string", "enum": ["ajouter", "retirer_derniere", "defaut", "lire"]}))),
                ("consigne", Param::texte("la consigne à ajouter, telle que dite (ex : sois plus court)")),
            ],
            &["action"],
            move |a| {
                let action = a.texte("action").unwrap_or_default();
                match action.as_str() {
                    "ajouter" => {
                        let consigne = nettoyer_consigne(&a.texte("consigne").unwrap_or_default());
                        if consigne.is_empty() {
                            return Resultat::echec("Dis-moi comment tu veux que je parle.");
                        }
                        ajouter(&ctx, &consigne);
                        let sans_point = consigne.strip_suffix('.').unwrap_or(&consigne).to_lowercase();
                        Resultat::dire(format!("D'accord, je retiens : {sans_point}. Dis « redeviens normal » pour revenir comme avant."))
                    }
                    "retirer_derniere" => {
                        let enlevee = retirer_derniere(&ctx);
                        Resultat::dire(if enlevee.is_empty() { "Tu ne m'as rien demandé de changer.".to_string() } else { format!("J'ai enlevé : {enlevee}") })
                    }
                    "defaut" => {
                        if !par_defaut(&ctx) {
                            return Resultat::echec("Je ne trouve pas mon prompt de base.");
                        }
                        Resultat::dire("C'est fait, je reparle normalement.")
                    }
                    _ => {
                        let ajouts = consignes_ajoutees(&ctx);
                        let texte = prompt_systeme(&ctx);
                        Resultat::dire(if ajouts.is_empty() {
                            "Je parle avec ma personnalité de base : tu ne m'as rien demandé de changer.".to_string()
                        } else {
                            format!("Ce que tu m'as demandé : {}", ajouts.join(" "))
                        })
                        .avec_pour_ia(format!(
                            "Ton prompt système actuel (fichier prompt-systeme.txt) :\n{}\nRésume-le à l'oral en deux ou trois phrases, et dis qu'on peut le changer à la voix (« sois plus court », « parle comme un pirate », « redeviens normal »).",
                            tronquer(&texte, 3000)
                        ))
                    }
                }
            },
        );

        // Python : « en (?!plus fort|moins fort) » ; regex-lite n'a pas de lookahead : on capture la suite et on refuse
        // à la main (en laissant la 3e alternative, « à partir de maintenant … », gagner comme en Python).
        reg.regle(
            r"^(?:(?:a partir de maintenant|desormais|dorenavant|maintenant) )?(?:sois|soit|soyez) (?:plus|moins|un peu plus|un peu moins) .+$|^(?:(?:a partir de maintenant|desormais|dorenavant|maintenant) )?(?:parle|parles|reponds|reponde) (?:moi )?(?:comme|en (?P<enreste>.*)|plus (?:court|bref|simplement|serieusement)|moins long|toujours|avec).*$|^(?:a partir de maintenant|desormais|dorenavant) .+$",
            21,
            |m, t| {
                if let Some(reste) = m.name("enreste").map(|g| g.as_str()) {
                    if (reste.starts_with("plus fort") || reste.starts_with("moins fort")) && !re_apres_maintenant().is_match(&m[0]) {
                        return None;
                    }
                }
                Some(vec![appel("personnalite", json!({"action": "ajouter", "consigne": t}))])
            },
        );
        reg.regle(
            r"^(?:redeviens normal|reparle normalement|parle normalement|sois normal|arrete de parler comme .+|(?:remets?|reviens a|retourne a) (?:ton |le )?(?:prompt|comportement|personnalite)(?: systeme)?(?: de base| par defaut| normal| d'origine)?|reinitialise (?:ton |le )?prompt(?: systeme)?)$",
            21,
            |_, _| Some(vec![appel("personnalite", json!({"action": "defaut"}))]),
        );
        reg.regle(r"^(?:enleve|oublie|annule) (?:ta |la )?derniere (?:consigne|regle|modification)$", 21, |_, _| {
            Some(vec![appel("personnalite", json!({"action": "retirer_derniere"}))])
        });
        reg.regle(r"^(?:quel est|c'est quoi|dis moi|montre moi|lis moi) (?:ton|le) prompt(?: (?:de )?systeme)?$", 21, |_, _| {
            Some(vec![appel("personnalite", json!({"action": "lire"}))])
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::ctx_tmp;
    use jarvis_registre::Avant;

    #[test]
    fn nettoie() {
        assert_eq!(nettoyer_consigne("Jarvis, à partir de maintenant sois plus court !"), "Sois plus court.");
        assert_eq!(nettoyer_consigne("hey jarvis désormais, parle comme un pirate"), "Parle comme un pirate.");
        assert_eq!(nettoyer_consigne("Jarvis, éloigne-toi"), "Éloigne-toi.");
        assert_eq!(nettoyer_consigne("  ... "), "");
        assert_eq!(nettoyer_consigne("sois gentil"), "Sois gentil.");
    }

    #[test]
    fn ecrit_dans_le_prompt() {
        let (ctx, d, _) = ctx_tmp("personnalite");
        std::fs::write(d.join("prompt-systeme.defaut.txt"), "# c\nTu es Jarvis.\n").unwrap();
        let mut reg = Registre::new(ctx.clone());
        Personnalite.installer(&mut reg);
        let r = reg.executer("personnalite", json!({"action": "ajouter", "consigne": "Jarvis, sois plus court !"}));
        assert_eq!(r.dire, "D'accord, je retiens : sois plus court. Dis « redeviens normal » pour revenir comme avant.");
        reg.executer("personnalite", json!({"action": "ajouter", "consigne": "parle comme un pirate"}));
        let brut = std::fs::read(d.join("prompt-systeme.txt")).unwrap();
        assert_eq!(String::from_utf8(brut).unwrap(), format!("Tu es Jarvis.\r\n\r\n{MARQUE}\r\n- Sois plus court.\r\n- Parle comme un pirate.\r\n"));
        let r = reg.executer("personnalite", json!({"action": "lire"}));
        assert_eq!(r.dire, "Ce que tu m'as demandé : Sois plus court. Parle comme un pirate.");
        assert!(r.pour_ia.starts_with("Ton prompt système actuel (fichier prompt-systeme.txt) :\nTu es Jarvis."));
        assert_eq!(reg.executer("personnalite", json!({"action": "retirer_derniere"})).dire, "J'ai enlevé : Parle comme un pirate.");
        assert_eq!(reg.executer("personnalite", json!({"action": "defaut"})).dire, "C'est fait, je reparle normalement.");
        assert!(d.join("prompt-systeme.ancien.txt").is_file());
        assert_eq!(reg.executer("personnalite", json!({"action": "retirer_derniere"})).dire, "Tu ne m'as rien demandé de changer.");
        assert_eq!(reg.executer("personnalite", json!({"action": "ajouter", "consigne": " !"})).ok, false);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn regles() {
        let (ctx, d, _) = ctx_tmp("personnalite2");
        let mut reg = Registre::new(ctx);
        Personnalite.installer(&mut reg);
        let args = |p: &str| match reg.avant(p) {
            Avant::Appels { appels, .. } => Some(appels[0].1.clone()),
            _ => None,
        };
        assert_eq!(args("Sois plus court").unwrap(), json!({"action": "ajouter", "consigne": "Sois plus court"}));
        assert!(args("parle comme un pirate").is_some());
        assert!(args("parle plus simplement").is_some());
        assert!(args("parle en anglais").is_some());
        assert!(args("parle en plus fort").is_none(), "lookahead du Python");
        assert!(args("à partir de maintenant parle en plus fort").is_some(), "3e alternative du Python");
        assert_eq!(args("redeviens normal").unwrap()["action"], "defaut");
        assert_eq!(args("enlève la dernière consigne").unwrap()["action"], "retirer_derniere");
        assert_eq!(args("c'est quoi ton prompt").unwrap()["action"], "lire");
        let _ = std::fs::remove_dir_all(d);
    }
}
