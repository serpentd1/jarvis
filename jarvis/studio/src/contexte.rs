//! Le contexte du projet Jarvis donné à l'agent : AGENTS.md (à la racine du dépôt), inclus à la compilation et découpé en
//! trois parties : A (« Jarvis en bref », toujours), B (travailler sur le code, quand la demande le concerne ; aussi
//! disponible à tout moment par l'outil `guide_jarvis`) et C (règles courtes pour les sous-agents).
//! S'y ajoute le « Contexte perso » de l'utilisateur (`contexte-perso.md`, Réglages > Agents).

use std::path::PathBuf;

const BRUT: &str = include_str!("../../../AGENTS.md");

/// En dessous de cette fenêtre de contexte (en jetons), seule la partie A est donnée.
pub const FENETRE_MIN_PARTIE_B: u32 = 16_000;
/// Taille maximale du contexte perso quand la fenêtre est petite (en caractères).
const PERSO_MAX_PETIT: usize = 1_500;
const PERSO_MAX: usize = 8_000;

fn partie_de(brut: &str, lettre: char) -> String {
    let (debut, fin) = (format!("<!-- PARTIE {lettre} -->"), format!("<!-- FIN PARTIE {lettre} -->"));
    let Some(i) = brut.find(&debut) else { return String::new() };
    let reste = &brut[i + debut.len()..];
    let corps = reste.find(&fin).map(|j| &reste[..j]).unwrap_or(reste);
    corps.trim().to_string()
}

pub fn partie_a() -> String {
    partie_de(BRUT, 'A')
}
pub fn partie_b() -> String {
    partie_de(BRUT, 'B')
}
pub fn partie_c() -> String {
    partie_de(BRUT, 'C')
}

/// La demande parle-t-elle de code ou de Jarvis lui-même ? (mots entiers ou débuts de mots, pour ne pas confondre « digital » et « git »)
pub fn demande_de_code(texte: &str) -> bool {
    let t = texte.to_lowercase();
    if t.contains(".rs") || t.contains("cargo.toml") || t.contains("agents.md") {
        return true;
    }
    const DEBUTS: [&str; 22] = [
        "compil", "corrig", "rust", "studio", "barre", "bug", "cargo", "commit", "code", "refactor", "implément", "implement", "dépôt", "depot", "crate", "clippy", "build", "test", "panic", "répar", "repar", "pyramide",
    ];
    const MOTS: [&str; 5] = ["git", "rs", "pr", "clippy", "routeur"];
    t.split(|c: char| !c.is_alphanumeric()).filter(|m| !m.is_empty()).any(|m| MOTS.contains(&m) || DEBUTS.iter().any(|d| m.starts_with(d)))
}

/// Le texte ajouté à la consigne de l'agent principal.
/// `fenetre` : fenêtre de contexte du modèle ; `code` : la demande (ou l'agent) concerne le code ; `perso` : contexte perso.
pub fn pour_agent(fenetre: u32, code: bool, perso: &str) -> String {
    let mut s = format!("\n\n# Contexte du projet Jarvis\n{}", partie_a());
    let grande = fenetre >= FENETRE_MIN_PARTIE_B;
    if code && grande {
        s.push_str("\n\n");
        s.push_str(&partie_b());
    }
    let perso = perso.trim();
    if !perso.is_empty() {
        let max = if grande { PERSO_MAX } else { PERSO_MAX_PETIT };
        s.push_str("\n\n# Contexte perso (écrit par l'utilisateur)\n");
        s.push_str(&perso.chars().take(max).collect::<String>());
    }
    s
}

/// Le texte ajouté à la consigne d'un sous-agent.
pub fn pour_sous_agent() -> String {
    format!("\n\n{}", partie_c())
}

pub fn chemin_perso() -> PathBuf {
    crate::stockage::dossier().join("contexte-perso.md")
}

pub fn lire_perso() -> String {
    std::fs::read_to_string(chemin_perso()).unwrap_or_default()
}

pub fn ecrire_perso(texte: &str) {
    let _ = crate::stockage::ecrire_atomique(&chemin_perso(), texte);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_trois_parties_existent_et_ont_la_bonne_taille() {
        let (a, b, c) = (partie_a(), partie_b(), partie_c());
        assert!(a.contains("Jarvis en bref") && a.contains("47801") && a.contains("api.json"), "{a}");
        assert!(b.contains("compiler_jarvis") && b.contains("relancer-studio.ps1") && b.contains("en-cours-2026-11-25"));
        assert!(c.contains("sous-agents") || c.contains("SOUS"), "{c}");
        assert!(a.chars().count() < 1_800, "partie A trop longue : {}", a.chars().count());
        assert!(c.chars().count() < 1_000, "partie C trop longue : {}", c.chars().count());
        assert!(!a.contains("<!--") && !b.contains("<!--") && !c.contains("<!--"));
        assert!(!a.contains("Gros fichiers") && !c.contains("Plan court"));
    }

    #[test]
    fn consigne_a_toujours_b_pour_le_code_pas_pour_la_meteo() {
        let meteo = pour_agent(128_000, demande_de_code("quelle météo ?"), "");
        assert!(meteo.contains("Jarvis en bref"));
        assert!(!meteo.contains("Gros fichiers"), "la partie B ne doit pas partir pour la météo");
        let code = pour_agent(128_000, demande_de_code("corrige le bug dans routeur.rs puis lance cargo"), "");
        assert!(code.contains("Jarvis en bref") && code.contains("Gros fichiers"));
        // petite fenêtre : seulement A, même pour une demande de code
        let petit = pour_agent(8_192, true, "");
        assert!(petit.contains("Jarvis en bref") && !petit.contains("Gros fichiers"));
    }

    #[test]
    fn detection_des_demandes_de_code() {
        for oui in ["compile Studio", "il y a un bug", "fais un git commit", "regarde app.rs", "Rust ?", "corrige la barre"] {
            assert!(demande_de_code(oui), "{oui}");
        }
        for non in ["quelle météo ?", "mets de la musique", "mon budget digital", "Jarvis, quelle heure est-il ?"] {
            assert!(!demande_de_code(non), "{non}");
        }
    }

    #[test]
    fn sous_agents_recoivent_c_et_le_contexte_perso_est_ajoute() {
        let c = pour_sous_agent();
        assert!(c.contains("UNE tâche") && !c.contains("Jarvis en bref"));
        let p = pour_agent(32_000, false, "  Je m'appelle Test.  ");
        assert!(p.contains("Contexte perso") && p.contains("Je m'appelle Test."));
        assert!(!pour_agent(32_000, false, "   ").contains("Contexte perso"));
        let long = "é".repeat(5_000);
        let p = pour_agent(8_192, false, &long);
        assert!(p.contains(&"é".repeat(PERSO_MAX_PETIT)) && !p.contains(&"é".repeat(PERSO_MAX_PETIT + 1)), "contexte perso borné sur petite fenêtre");
    }
}
