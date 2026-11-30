//! `core/mise_a_jour.py` : Jarvis regarde les « Releases » du dépôt GitHub ([mise_a_jour] de config.toml). Si une
//! version plus récente existe, il télécharge Installer-Jarvis.exe et le lance en mode automatique (l'installeur
//! arrête Jarvis et la barre, remplace les fichiers, puis relance Jarvis). Seulement sur une copie INSTALLÉE
//! (présence de installation.log), jamais dans le dossier de développement.
//!
//! Le réseau est derrière le trait [`Reseau`] : la vraie version passe par `curl.exe` (livré avec Windows, pas de
//! dépendance TLS dans le binaire) ; les tests en donnent une fausse, qui ne télécharge ni n'installe rien.

use crate::util::{lire_texte, vrai};
use jarvis_registre::{Ctx, Module, Registre};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub version: String,
    pub url: String,
}

impl Info {
    pub fn json(&self) -> Value {
        json!({"version": self.version, "url": self.url})
    }
}

#[derive(Debug)]
pub enum ErreurReseau {
    /// `requests.RequestException` : GitHub injoignable
    Injoignable(String),
    /// toute autre erreur
    Autre(String),
}

/// Ce qui touche au réseau et au système pour mettre à jour.
pub trait Reseau: Send + Sync {
    /// `derniere_version(depot)` : la dernière Release (None si GitHub ne répond pas 200 ou sans Installer-Jarvis.exe).
    fn derniere_version(&self, depot: &str) -> Result<Option<Info>, ErreurReseau>;
    /// Télécharge `url` vers `cible` (via `cible.part`, puis renommé).
    fn telecharger(&self, url: &str, cible: &Path) -> Result<(), ErreurReseau>;
    /// Lance l'installeur, détaché : `--auto --dossier <racine> --sans-raccourcis --relancer`.
    fn lancer_installeur(&self, installeur: &Path, racine: &Path) -> Result<(), ErreurReseau>;
}

/// La vraie : `curl.exe`.
pub struct Curl;

const SANS_FENETRE: u32 = 0x0800_0000;
const DETACHE: u32 = 0x0000_0008 | 0x0000_0200;

fn curl(args: &[&str]) -> Result<std::process::Output, ErreurReseau> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("curl.exe")
        .args(args)
        .creation_flags(SANS_FENETRE)
        .output()
        .map_err(|e| ErreurReseau::Autre(format!("curl.exe : {e}")))
}

impl Reseau for Curl {
    fn derniere_version(&self, depot: &str) -> Result<Option<Info>, ErreurReseau> {
        let url = format!("https://api.github.com/repos/{depot}/releases/latest");
        let sortie = curl(&["-sS", "-L", "--max-time", "10", "-H", "Accept: application/vnd.github+json", "-H", "User-Agent: Jarvis-mise-a-jour", "-w", "\n%{http_code}", &url])?;
        if !sortie.status.success() {
            return Err(ErreurReseau::Injoignable(String::from_utf8_lossy(&sortie.stderr).to_string()));
        }
        let texte = String::from_utf8_lossy(&sortie.stdout).to_string();
        let (corps, code) = texte.rsplit_once('\n').unwrap_or((&texte, ""));
        if code.trim() != "200" {
            return Ok(None);
        }
        let j: Value = serde_json::from_str(corps).map_err(|e| ErreurReseau::Autre(e.to_string()))?;
        Ok(info_depuis_release(&j))
    }

    fn telecharger(&self, url: &str, cible: &Path) -> Result<(), ErreurReseau> {
        let part = PathBuf::from(format!("{}.part", cible.display()));
        let sortie = curl(&["-sS", "-L", "--fail", "--connect-timeout", "60", "--speed-time", "60", "--speed-limit", "1", "-o", &part.to_string_lossy(), url])?;
        if !sortie.status.success() {
            let _ = std::fs::remove_file(&part);
            return Err(ErreurReseau::Injoignable(String::from_utf8_lossy(&sortie.stderr).to_string()));
        }
        std::fs::rename(&part, cible).map_err(|e| ErreurReseau::Autre(e.to_string()))
    }

    fn lancer_installeur(&self, installeur: &Path, racine: &Path) -> Result<(), ErreurReseau> {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(installeur)
            .args(["--auto", "--dossier", &racine.to_string_lossy(), "--sans-raccourcis", "--relancer"])
            .creation_flags(DETACHE)
            .spawn()
            .map(|_| ())
            .map_err(|e| ErreurReseau::Autre(e.to_string()))
    }
}

/// La réponse de l'API GitHub `releases/latest` -> `{version, url}` (None sans Installer-Jarvis.exe).
pub fn info_depuis_release(j: &Value) -> Option<Info> {
    let url = j.get("assets")?.as_array()?.iter().find(|a| a["name"] == "Installer-Jarvis.exe")?["browser_download_url"].as_str()?.to_string();
    Some(Info { version: j["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string(), url })
}

/// `version_locale` : le fichier VERSION (« 0.0.0 » s'il manque).
pub fn version_locale(ctx: &Ctx) -> String {
    lire_texte(&ctx.dossier_jarvis().join("VERSION")).map(|t| t.trim().to_string()).unwrap_or_else(|_| "0.0.0".into())
}

/// `en_nombres` : « v1.2.3-beta » -> (1, 2, 3).
pub fn en_nombres(version: &str) -> (u64, u64, u64) {
    let mut m: Vec<u64> = version.trim().trim_start_matches(['v', 'V']).split('.').map(|x| x.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect();
    m.extend([0, 0, 0]);
    (m[0], m[1], m[2])
}

/// `depot_configure` : [mise_a_jour] depot, sinon le fichier DEPOT de l'installeur, « » si aucun. `cfg` : toute la config.
pub fn depot_configure(ctx: &Ctx, cfg: &Value) -> String {
    let depot = cfg["mise_a_jour"]["depot"].as_str().unwrap_or("").trim().to_string();
    if !depot.is_empty() {
        return depot;
    }
    lire_texte(&ctx.dossier_jarvis().join("DEPOT")).map(|t| t.trim().to_string()).unwrap_or_default()
}

fn est_installee(ctx: &Ctx) -> bool {
    ctx.dossier_jarvis().join("installation.log").exists()
}

/// `verifier_maintenant` : vérification à la demande (bouton des Paramètres), sans rien installer.
/// `{"etat": "a_jour" | "disponible" | "erreur", "message": …, "info": {…} si disponible}`.
pub fn verifier_maintenant(ctx: &Ctx, cfg: &Value, reseau: &dyn Reseau) -> Value {
    let locale = version_locale(ctx);
    let depot = depot_configure(ctx, cfg);
    if depot.is_empty() {
        return json!({"etat": "erreur", "message": "Aucun dépôt de mises à jour n'est configuré ([mise_a_jour] depot dans config.toml, ou fichier DEPOT)."});
    }
    if !est_installee(ctx) {
        return json!({"etat": "erreur", "message": "Cette copie de Jarvis est un dossier de développement (pas d'installation.log) : les mises à jour ne s'y appliquent pas."});
    }
    let info = match reseau.derniere_version(&depot) {
        Ok(i) => i,
        Err(ErreurReseau::Injoignable(_)) => return json!({"etat": "erreur", "message": "Impossible de joindre GitHub : vérifie ta connexion Internet."}),
        Err(ErreurReseau::Autre(e)) => {
            ctx.avert(&format!("vérification de mise à jour impossible : {e}"));
            return json!({"etat": "erreur", "message": "La vérification des mises à jour a échoué."});
        }
    };
    let Some(info) = info else {
        return json!({"etat": "erreur", "message": format!("Aucune version téléchargeable trouvée sur le dépôt {depot}.")});
    };
    if en_nombres(&info.version) > en_nombres(&locale) {
        return json!({"etat": "disponible", "info": info.json(), "message": format!("Nouvelle version {} disponible (tu as la {locale}).", info.version)});
    }
    json!({"etat": "a_jour", "message": format!("Jarvis est à jour (version {locale}).")})
}

/// `appliquer` : télécharge l'installeur de la nouvelle version, l'annonce, attend `pause` (8 s : le temps de le
/// dire) puis le lance (il arrêtera puis relancera Jarvis).
pub fn appliquer(ctx: &Ctx, info: &Info, reseau: &dyn Reseau, pause: Duration) -> Result<(), ErreurReseau> {
    let cible = std::env::temp_dir().join(format!("Installer-Jarvis-{}.exe", info.version));
    reseau.telecharger(&info.url, &cible)?;
    ctx.dire(&format!("Une nouvelle version de Jarvis est arrivée, la {}. Je me mets à jour, je reviens dans une minute.", info.version));
    std::thread::sleep(pause);
    ctx.info(&format!("Mise à jour vers {}", info.version));
    reseau.lancer_installeur(&cible, ctx.dossier_jarvis())
}

/// Faut-il surveiller les mises à jour ? (auto, un dépôt, et une copie installée)
pub fn a_surveiller(ctx: &Ctx) -> Option<String> {
    let cfg = ctx.config();
    let auto = cfg["mise_a_jour"].get("auto").is_none_or(vrai);
    let depot = depot_configure(ctx, cfg);
    (auto && !depot.is_empty() && est_installee(ctx)).then_some(depot)
}

/// `demarrer` : la boucle de fond (1 min après le démarrage, puis toutes les `verifier_toutes_les_heures` heures).
pub fn boucle(ctx: &Ctx, depot: &str, reseau: &dyn Reseau, attente_debut: Duration, pause_annonce: Duration) {
    std::thread::sleep(attente_debut);
    let heures = match ctx.cfg("mise_a_jour", "verifier_toutes_les_heures") {
        Some(v) if v.as_f64().is_some() => v.as_f64().unwrap(),
        _ => 6.0,
    };
    loop {
        match reseau.derniere_version(depot) {
            Ok(Some(info)) if en_nombres(&info.version) > en_nombres(&version_locale(ctx)) => {
                if appliquer(ctx, &info, reseau, pause_annonce).is_ok() {
                    return;
                }
                ctx.avert("vérification de mise à jour impossible");
            }
            Ok(_) => {}
            Err(_) => ctx.avert("vérification de mise à jour impossible"),
        }
        std::thread::sleep(Duration::from_secs_f64(heures * 3600.0));
    }
}

/// Le module : la tâche de fond de mise à jour automatique (les boutons des Paramètres sont dans `parametres`).
pub struct MiseAJour;

impl Module for MiseAJour {
    fn installer(&self, reg: &mut Registre) {
        if reg.ctx().simulation() || a_surveiller(&reg.ctx()).is_none() {
            return; // pas configuré, ou dossier de développement
        }
        reg.tache(|ctx| {
            if let Some(depot) = a_surveiller(&ctx) {
                boucle(&ctx, &depot, &Curl, Duration::from_secs(60), Duration::from_secs(8));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::essai::{Faux, ctx_tmp, ctx_tmp_cfg};

    #[test]
    fn versions() {
        assert_eq!(en_nombres("v1.2.3-beta"), (1, 2, 3));
        assert_eq!(en_nombres("2.0"), (2, 0, 0));
        assert_eq!(en_nombres("x"), (0, 0, 0));
        assert!(en_nombres("1.10.0") > en_nombres("1.9.9"));
    }

    #[test]
    fn release_github_simulee() {
        let j = json!({"tag_name": "v1.4.0", "assets": [{"name": "autre.zip", "browser_download_url": "https://x/a"}, {"name": "Installer-Jarvis.exe", "browser_download_url": "https://x/i.exe"}]});
        assert_eq!(info_depuis_release(&j), Some(Info { version: "1.4.0".into(), url: "https://x/i.exe".into() }));
        assert_eq!(info_depuis_release(&json!({"tag_name": "v1", "assets": []})), None);
    }

    #[test]
    fn verification_sans_rien_installer() {
        let (ctx, d, _) = ctx_tmp("maj");
        std::fs::write(d.join("VERSION"), "1.0.0\n").unwrap();
        let faux = Faux::avec(Some(("1.4.0", "https://x/i.exe")));
        let cfg = json!({"mise_a_jour": {"depot": "", "auto": true}});
        assert!(verifier_maintenant(&ctx, &cfg, &faux)["message"].as_str().unwrap().starts_with("Aucun dépôt"));
        std::fs::write(d.join("DEPOT"), "moi/jarvis\n").unwrap();
        assert!(verifier_maintenant(&ctx, &cfg, &faux)["message"].as_str().unwrap().contains("dossier de développement"));
        std::fs::write(d.join("installation.log"), "x").unwrap();
        let r = verifier_maintenant(&ctx, &cfg, &faux);
        assert_eq!(r, json!({"etat": "disponible", "info": {"version": "1.4.0", "url": "https://x/i.exe"}, "message": "Nouvelle version 1.4.0 disponible (tu as la 1.0.0)."}));
        assert_eq!(r.as_object().unwrap().keys().collect::<Vec<_>>(), ["etat", "info", "message"]);
        *faux.reponse.lock().unwrap() = Ok(Some(Info { version: "1.0.0".into(), url: "u".into() }));
        assert_eq!(verifier_maintenant(&ctx, &cfg, &faux), json!({"etat": "a_jour", "message": "Jarvis est à jour (version 1.0.0)."}));
        *faux.reponse.lock().unwrap() = Ok(None);
        assert_eq!(verifier_maintenant(&ctx, &cfg, &faux)["message"], "Aucune version téléchargeable trouvée sur le dépôt moi/jarvis.");
        *faux.reponse.lock().unwrap() = Err("hors ligne".into());
        assert_eq!(verifier_maintenant(&ctx, &cfg, &faux)["message"], "Impossible de joindre GitHub : vérifie ta connexion Internet.");
        // rien n'a ete telecharge ni lance
        assert!(faux.trace.lock().unwrap().iter().all(|t| t.starts_with("api ")));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn appliquer_annonce_puis_lance() {
        let (ctx, d, hote) = ctx_tmp("maj2");
        let faux = Faux::avec(None);
        appliquer(&ctx, &Info { version: "1.4.0".into(), url: "https://x/i.exe".into() }, &faux, Duration::from_millis(1)).unwrap();
        assert_eq!(*faux.trace.lock().unwrap(), vec!["telecharger https://x/i.exe -> Installer-Jarvis-1.4.0.exe", "lancer Installer-Jarvis-1.4.0.exe"]);
        assert_eq!(hote.dit.lock().unwrap()[0], "Une nouvelle version de Jarvis est arrivée, la 1.4.0. Je me mets à jour, je reviens dans une minute.");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn surveillance_seulement_si_installee() {
        let (ctx, d, _) = ctx_tmp_cfg("maj3", json!({"mise_a_jour": {"auto": true, "depot": "moi/jarvis"}}));
        assert_eq!(a_surveiller(&ctx), None, "dossier de developpement");
        std::fs::write(d.join("installation.log"), "x").unwrap();
        assert_eq!(a_surveiller(&ctx), Some("moi/jarvis".into()));
        let (ctx2, d2, _) = ctx_tmp_cfg("maj4", json!({"mise_a_jour": {"auto": false, "depot": "moi/jarvis"}}));
        std::fs::write(d2.join("installation.log"), "x").unwrap();
        assert_eq!(a_surveiller(&ctx2), None);
        let _ = (std::fs::remove_dir_all(d), std::fs::remove_dir_all(d2));
    }

    #[test]
    fn boucle_applique_une_version_plus_recente() {
        let (ctx, d, _) = ctx_tmp_cfg("maj5", json!({"mise_a_jour": {"verifier_toutes_les_heures": 6}}));
        std::fs::write(d.join("VERSION"), "1.0.0").unwrap();
        let faux = Faux::avec(Some(("1.1.0", "https://x/i.exe")));
        boucle(&ctx, "moi/jarvis", &faux, Duration::ZERO, Duration::from_millis(1)); // rend la main apres avoir « installe »
        assert_eq!(faux.trace.lock().unwrap().len(), 3);
        assert!(faux.trace.lock().unwrap()[2].starts_with("lancer Installer-Jarvis-1.1.0"));
        let _ = std::fs::remove_dir_all(d);
    }
}
