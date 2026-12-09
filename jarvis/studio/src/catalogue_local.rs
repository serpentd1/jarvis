//! Modèles locaux recommandés : catalogue JSON embarqué (`catalogue_local.json`), classement pour CE PC (✅ agent, ⚠️ discuter,
//! ❌ trop gros), meilleur choix, et règle du déblocage « Local complet » (PC Ultra + grand modèle installé + vitesse suffisante).
//! Les modèles géants du cloud n'apparaissent jamais ici.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

use crate::materiel::{BANDE_PASSANTE_GPU_GO_S, BANDE_PASSANTE_RAM_GO_S, Materiel, Niveau, SEUIL_VITESSE_TOKS, Vitesses};

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Entree {
    pub nom: String,
    /// Tag Ollama (vide : pas installable avec Ollama).
    pub tag: String,
    /// « ollama » (défaut), « lmstudio » ou « bonsai ».
    pub via: String,
    pub lmstudio_nom: String,
    pub taille_go: f32,
    /// Paramètres actifs en Go pour les modèles MoE (sert à estimer la vitesse).
    pub actif_go: f32,
    pub vram_min_go: u64,
    pub ram_min_go: u64,
    pub niveau: String,
    pub outils: bool,
    /// Note « agent » de 1 à 5.
    pub agent: u8,
    pub francais: String,
    pub grand_agent: bool,
    pub experimental: bool,
    pub meilleur: bool,
    pub remarque: String,
}

#[derive(Deserialize, Default)]
struct Fichier {
    #[serde(default)]
    modeles: Vec<Entree>,
}

pub fn catalogue() -> &'static [Entree] {
    static C: OnceLock<Vec<Entree>> = OnceLock::new();
    C.get_or_init(|| serde_json::from_str::<Fichier>(include_str!("catalogue_local.json")).map(|f| f.modeles).unwrap_or_default())
}

/// Ce qu'il faut savoir du PC pour classer les modèles.
#[derive(Clone, Copy, Debug)]
pub struct Machine {
    pub niveau: Niveau,
    pub vram_go: f32,
    pub ram_go: f32,
}

impl Machine {
    pub fn de(m: &Materiel) -> Machine {
        Machine { niveau: m.niveau(), vram_go: m.vram_go() as f32, ram_go: m.ram_go() as f32 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    /// ✅ Fait le travail pour l'agent.
    Agent,
    /// ⚠️ Juste pour discuter.
    Discuter,
    /// ❌ Trop gros pour ce PC.
    TropGros,
}

#[derive(Clone, Debug)]
pub struct Evaluation {
    pub entree: Entree,
    pub verdict: Verdict,
    /// Vitesse estimée en tokens/s (0 = non estimable).
    pub toks: f32,
    pub raison: String,
    /// Le nom sous lequel il est déjà installé.
    pub installe: Option<String>,
}

/// Vitesse estimée : la mémoire est le goulot, donc débit mémoire ÷ taille lue à chaque token (paramètres actifs pour un MoE).
pub fn estimer_toks(e: &Entree, m: &Machine) -> f32 {
    if e.taille_go <= 0.0 {
        return 0.0;
    }
    let actif = if e.actif_go > 0.0 { e.actif_go } else { e.taille_go }.max(0.5);
    if m.vram_go >= e.vram_min_go as f32 && m.vram_go > 0.0 {
        let mut v = BANDE_PASSANTE_GPU_GO_S[m.niveau.rang()] / actif * 0.5;
        if e.taille_go > m.vram_go * 0.92 {
            v *= 0.4; // une partie des couches est en RAM
        }
        v
    } else {
        BANDE_PASSANTE_RAM_GO_S / actif * 0.6
    }
}

pub fn est_installe(tag: &str, installes: &[String]) -> Option<String> {
    if tag.is_empty() {
        return None;
    }
    let t = tag.to_lowercase();
    installes.iter().find(|i| {
        let i = i.to_lowercase();
        i == t || i.starts_with(&format!("{t}:")) || i.starts_with(&format!("{t}-"))
    }).cloned()
}

pub fn evaluer(e: &Entree, m: &Machine, installes: &[String]) -> Evaluation {
    let toks = estimer_toks(e, m);
    let tient_gpu = m.vram_go >= e.vram_min_go as f32 && m.vram_go > 0.0;
    let tient_ram = m.ram_go >= e.ram_min_go as f32 && (tient_gpu || e.taille_go <= m.ram_go * 0.8);
    let (verdict, raison) = if !tient_gpu && !tient_ram {
        (Verdict::TropGros, format!("demande {} Go de VRAM ou {} Go de RAM (ton PC : {:.0} Go de VRAM, {:.0} Go de RAM)", e.vram_min_go, e.ram_min_go, m.vram_go, m.ram_go))
    } else if e.experimental || e.agent < 3 || !e.outils {
        (Verdict::Discuter, if e.experimental { "expérimental".to_string() } else { "pas assez fiable pour piloter des outils".to_string() })
    } else if tient_gpu && toks >= SEUIL_VITESSE_TOKS {
        (Verdict::Agent, format!("tient dans la carte graphique, environ {toks:.0} tokens/s"))
    } else if !tient_gpu {
        (Verdict::Discuter, format!("tourne surtout sur le processeur (environ {toks:.0} tokens/s) : trop lent pour l'agent"))
    } else {
        (Verdict::Discuter, format!("environ {toks:.0} tokens/s : il en faut {SEUIL_VITESSE_TOKS:.0} pour l'agent"))
    };
    Evaluation { entree: e.clone(), verdict, toks, raison, installe: est_installe(&e.tag, installes) }
}

/// Tout le catalogue classé pour ce PC : ✅ d'abord (notes décroissantes), puis ⚠️, puis ❌.
pub fn classer(m: &Machine, installes: &[String]) -> Vec<Evaluation> {
    let mut v: Vec<Evaluation> = catalogue().iter().map(|e| evaluer(e, m, installes)).collect();
    let ordre = |x: &Evaluation| match x.verdict {
        Verdict::Agent => 0,
        Verdict::Discuter => 1,
        Verdict::TropGros => 2,
    };
    v.sort_by(|a, b| {
        ordre(a).cmp(&ordre(b)).then(b.entree.agent.cmp(&a.entree.agent)).then(Niveau::depuis(&b.entree.niveau).cmp(&Niveau::depuis(&a.entree.niveau))).then(b.entree.taille_go.total_cmp(&a.entree.taille_go))
    });
    v
}

/// Le meilleur choix : le mieux noté parmi les ✅ ; à défaut, le meilleur modèle pour discuter (jamais un expérimental).
pub fn meilleur_choix(classes: &[Evaluation]) -> Option<&Evaluation> {
    classes.iter().find(|e| e.verdict == Verdict::Agent).or_else(|| classes.iter().find(|e| e.verdict == Verdict::Discuter && !e.entree.experimental))
}

// ---------------------------------------------------------------- déblocage « Local complet »

static LOCAL_COMPLET: AtomicBool = AtomicBool::new(false);

/// Vrai si le mode Local complet est débloqué : les limites du mode Local sautent, comme avec une clé API.
pub fn local_complet() -> bool {
    LOCAL_COMPLET.load(Ordering::Relaxed)
}

pub fn definir_local_complet(v: bool) {
    LOCAL_COMPLET.store(v, Ordering::Relaxed);
}

#[derive(Clone, Debug, Default)]
pub struct Deblocage {
    pub actif: bool,
    pub modele: Option<String>,
    /// Ce qui manque, en phrases claires.
    pub manques: Vec<String>,
}

/// Règle : PC Ultra ET un modèle « grand agent » du catalogue installé ET test de vitesse passé (≥ 15 tokens/s en constante).
pub fn evaluer_deblocage(niveau: Niveau, installes: &[String], vitesses: &Vitesses, cat: &[Entree]) -> Deblocage {
    let mut manques = Vec::new();
    if niveau != Niveau::Ultra {
        manques.push(format!("Ton PC est classé « {} » : le niveau Ultra est nécessaire (24 Go de VRAM et 32 Go de RAM, ou 48 Go de VRAM au total).", niveau.libelle()));
    }
    let grands: Vec<String> = cat.iter().filter(|e| e.grand_agent).filter_map(|e| est_installe(&e.tag, installes)).collect();
    if grands.is_empty() {
        manques.push("Aucun modèle « grand agent » n'est installé (par exemple Qwen 3.6 27B, gpt-oss 120B, Mistral Small 3.2…).".to_string());
    } else if let Some(bon) = grands.iter().find(|n| vitesses.get(*n).is_some_and(|v| v.suffisante())) {
        if manques.is_empty() {
            return Deblocage { actif: true, modele: Some(bon.clone()), manques };
        }
    } else {
        let n = &grands[0];
        manques.push(match vitesses.get(n) {
            Some(v) => format!("{n} a été mesuré à {:.0} tokens/s (le plus lent : {:.0}) : il en faut au moins {SEUIL_VITESSE_TOKS:.0}, en constante.", v.toks, v.toks_min),
            None => format!("Lance le test de vitesse sur {n} : il doit tenir au moins {SEUIL_VITESSE_TOKS:.0} tokens/s en constante."),
        });
    }
    Deblocage { actif: false, modele: None, manques }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materiel::Vitesse;

    fn machine(niveau: Niveau, vram: f32, ram: f32) -> Machine {
        Machine { niveau, vram_go: vram, ram_go: ram }
    }

    fn eval<'a>(l: &'a [Evaluation], tag: &str) -> &'a Evaluation {
        l.iter().find(|e| e.entree.tag == tag).unwrap_or_else(|| panic!("{tag} absent"))
    }

    #[test]
    fn le_catalogue_est_valide_et_sans_geants_cloud() {
        let c = catalogue();
        assert!(c.len() >= 15);
        assert!(c.iter().all(|e| !e.nom.is_empty() && (e.tag.is_empty() == (e.via == "lmstudio"))));
        for interdit in ["nemotron-3", "kimi", "glm", "deepseek-v4", "qwen3.8", "qwen4"] {
            assert!(!c.iter().any(|e| e.tag.contains(interdit)), "{interdit} ne doit pas être proposé en local");
        }
    }

    #[test]
    fn classement_des_recommandations_pour_un_pc_12_go() {
        let m = machine(Niveau::Puissant, 12.0, 32.0);
        let l = classer(&m, &[]);
        assert_eq!(eval(&l, "gpt-oss:20b").verdict, Verdict::Agent);
        assert_eq!(eval(&l, "qwen3.5:9b").verdict, Verdict::Agent);
        assert_eq!(eval(&l, "gpt-oss:120b").verdict, Verdict::TropGros);
        assert_eq!(eval(&l, "qwen3.6:27b").verdict, Verdict::Discuter, "tient en RAM mais trop lent");
        assert_eq!(eval(&l, "hf.co/prism-ml/Bonsai-8B-gguf:Q1_0").verdict, Verdict::Discuter);
        // le meilleur choix est un ✅, du niveau le plus haut parmi les mieux notés
        assert_eq!(meilleur_choix(&l).unwrap().entree.tag, "gpt-oss:20b");
        // ✅ d'abord, ❌ à la fin
        let pos = |t: &str| l.iter().position(|e| e.entree.tag == t).unwrap();
        assert!(pos("gpt-oss:20b") < pos("gpt-oss:120b"));
    }

    #[test]
    fn pc_modeste_sans_carte_graphique() {
        let m = machine(Niveau::Modeste, 0.0, 16.0);
        let l = classer(&m, &[]);
        assert!(l.iter().all(|e| e.verdict != Verdict::Agent), "sans GPU, rien n'est assez rapide pour l'agent");
        assert_eq!(eval(&l, "gpt-oss:120b").verdict, Verdict::TropGros);
        assert_eq!(eval(&l, "qwen3.5:4b").verdict, Verdict::Discuter);
        assert!(meilleur_choix(&l).is_some_and(|b| !b.entree.experimental));
        let vide = classer(&machine(Niveau::Modeste, 0.0, 2.0), &[]);
        assert!(meilleur_choix(&vide).is_none());
    }

    #[test]
    fn pc_8_go_prefere_le_9b() {
        let l = classer(&machine(Niveau::Correct, 8.0, 16.0), &[]);
        assert_eq!(meilleur_choix(&l).unwrap().entree.tag, "qwen3.5:9b");
    }

    #[test]
    fn modele_deja_installe() {
        let inst = vec!["qwen3.5:9b".to_string(), "mistral-small3.2:latest".to_string(), "gpt-oss:20b-q4".to_string()];
        let l = classer(&machine(Niveau::Ultra, 24.0, 64.0), &inst);
        assert!(eval(&l, "qwen3.5:9b").installe.is_some());
        assert!(eval(&l, "mistral-small3.2").installe.is_some());
        assert!(eval(&l, "gpt-oss:20b").installe.is_some());
        assert!(eval(&l, "qwen3.5:4b").installe.is_none());
    }

    fn vit(t: f32, m: f32) -> Vitesse {
        Vitesse { toks: t, toks_min: m, tokens: 200, date_ms: 1 }
    }

    #[test]
    fn regle_du_deblocage() {
        let cat = catalogue();
        let inst = vec!["qwen3.6:27b".to_string()];
        let mut v = Vitesses::new();
        // il manque le test de vitesse
        let d = evaluer_deblocage(Niveau::Ultra, &inst, &v, cat);
        assert!(!d.actif && d.manques.len() == 1 && d.manques[0].contains("test de vitesse"));
        // vitesse trop faible
        v.insert("qwen3.6:27b".into(), vit(12.0, 10.0));
        assert!(!evaluer_deblocage(Niveau::Ultra, &inst, &v, cat).actif);
        // vitesse moyenne bonne mais pas constante
        v.insert("qwen3.6:27b".into(), vit(25.0, 9.0));
        assert!(!evaluer_deblocage(Niveau::Ultra, &inst, &v, cat).actif);
        // tout est bon
        v.insert("qwen3.6:27b".into(), vit(32.0, 28.0));
        let d = evaluer_deblocage(Niveau::Ultra, &inst, &v, cat);
        assert!(d.actif && d.modele.as_deref() == Some("qwen3.6:27b") && d.manques.is_empty());
        // PC pas Ultra : jamais, même avec tout le reste
        let d = evaluer_deblocage(Niveau::Puissant, &inst, &v, cat);
        assert!(!d.actif && d.manques[0].contains("Ultra"));
        // pas de grand modèle (un petit ne compte pas)
        let petits = vec!["qwen3.5:9b".to_string()];
        let mut v2 = Vitesses::new();
        v2.insert("qwen3.5:9b".into(), vit(80.0, 70.0));
        let d = evaluer_deblocage(Niveau::Ultra, &petits, &v2, cat);
        assert!(!d.actif && d.manques[0].contains("grand agent"));
    }
}
