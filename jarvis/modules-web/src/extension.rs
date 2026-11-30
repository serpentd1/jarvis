//! Aide à installer l'extension Chrome de Jarvis : « installe l'extension », « ouvre le dossier de
//! l'extension ». (modules/extension.py)

use crate::partage::lancer_processus;
use jarvis_registre::{Module, Registre, Resultat, appel};
use serde_json::json;
use std::path::PathBuf;

pub struct Extension;

const ETAPES: &str = "Dans la page des extensions, active le mode développeur en haut à droite, clique sur « Charger l'extension non empaquetée », choisis le dossier extension-chrome qui vient de s'ouvrir, puis recharge ton onglet Discord.";

pub fn trouver_chrome() -> Option<PathBuf> {
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var).filter(|b| !b.is_empty()) {
            let chrome = PathBuf::from(base).join("Google").join("Chrome").join("Application").join("chrome.exe");
            if chrome.is_file() {
                return Some(chrome);
            }
        }
    }
    None
}

impl Module for Extension {
    fn installer(&self, reg: &mut Registre) {
        let ctx = reg.ctx();
        let dossier = ctx.dossier_jarvis().join("extension-chrome");
        let (c, d) = (ctx.clone(), dossier.clone());
        reg.outil(
            "installer_extension_chrome",
            "Aide à installer l'extension Chrome de Jarvis (nécessaire pour Discord et les vidéos) : ouvre la page des extensions de Chrome et le dossier de l'extension.",
            vec![],
            &[],
            move |_a| {
                if c.pont().connecte() {
                    return Resultat::dire("L'extension Chrome est déjà installée et connectée.");
                }
                lancer_processus("explorer.exe", &[&d.display().to_string()]);
                if let Some(chrome) = trouver_chrome() {
                    lancer_processus(&chrome.display().to_string(), &["chrome://extensions/"]);
                    return Resultat::dire(format!("J'ai ouvert la page des extensions de Chrome et le dossier de l'extension. {ETAPES}"));
                }
                Resultat::dire(format!("J'ai ouvert le dossier de l'extension. Dans Chrome, va sur la page chrome deux points slash slash extensions. {ETAPES}"))
            },
        );
        reg.contexte(move |_q| format!("L'extension Chrome de Jarvis est dans le dossier {} ; pour aider à l'installer, appelle l'outil installer_extension_chrome.", dossier.display()));
        reg.regle(
            r"\b(installe|installer|ouvre|ouvrir|montre|trouve|ou est|est ou|charge|charger|ajoute)\b.*\bextension\b|\bextension\b.*\b(installe|installer|dossier|ou est|est ou|chemin)\b",
            12,
            |_m, _t| Some(vec![appel("installer_extension_chrome", json!({}))]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::partage::OUVERTS;
    use jarvis_registre::{Ctx, HoteMuet, Pont, Sortie};
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    #[test]
    fn aide_sans_rien_ouvrir() {
        let d = std::env::temp_dir().join("jarvis-web-extension");
        let ctx = Ctx::nouveau(json!({}), d.clone(), d.clone(), Arc::new(HoteMuet::default()), Arc::new(Pont::new()));
        let mut reg = Registre::new(ctx.clone());
        Extension.installer(&mut reg);
        assert_eq!(
            reg.contexte_texte(""),
            format!("L'extension Chrome de Jarvis est dans le dossier {} ; pour aider à l'installer, appelle l'outil installer_extension_chrome.", d.join("extension-chrome").display())
        );
        assert_eq!(reg.avant("installe l'extension").json(), json!({"appels": [["installer_extension_chrome", {}]]}));
        assert_eq!(reg.avant("où est le dossier de l'extension ?").json(), json!({"appels": [["installer_extension_chrome", {}]]}));
        let r = reg.executer("installer_extension_chrome", json!({}));
        assert!(r.dire.starts_with("J'ai ouvert ") && r.dire.ends_with("recharge ton onglet Discord."));
        assert!(OUVERTS.lock().unwrap().iter().any(|o| o.starts_with("lancer explorer.exe")));
        let (tx, _rx) = channel::<Sortie>();
        ctx.pont().connecter(tx);
        assert_eq!(reg.executer("installer_extension_chrome", json!({})).dire, "L'extension Chrome est déjà installée et connectée.");
    }
}
