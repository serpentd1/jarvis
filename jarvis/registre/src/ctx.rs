//! `Ctx` : ce que les modules Python lisaient dans `ctx`, partagé et thread-safe (clonable à bas prix).

use crate::pont::Pont;
use crate::stockage::Stockage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Ce que l'hôte (JarvisVoix.exe) fournit aux modules : la voix et l'état de Jarvis (`ctx.etat` en Python).
pub trait Hote: Send + Sync {
    /// Jarvis dit cette phrase à voix haute dès qu'il est libre (`ctx.etat.annoncer`).
    fn dire(&self, texte: &str);
    /// Le micro (écoute du « Hey Jarvis ») est-il allumé ?
    fn micro(&self) -> bool;
    /// Allume ou coupe le micro.
    fn definir_micro(&self, actif: bool);
    /// État vocal et dernier texte : `("repos", "Prêt")`…
    fn etat(&self) -> (String, String);
    /// Ce que l'utilisateur regarde dans l'île (`POST /selection`), avec son heure `"t"` ; None si rien.
    fn selection(&self) -> Option<Value>;
    /// Arrête Jarvis (`ctx.etat.quitter.set()`).
    fn quitter(&self);
}

/// Hôte « muet » pour les tests : il garde les phrases dites.
#[derive(Default)]
pub struct HoteMuet {
    pub dit: Mutex<Vec<String>>,
    pub micro: AtomicBool,
}

impl Hote for HoteMuet {
    fn dire(&self, texte: &str) {
        self.dit.lock().unwrap().push(texte.to_string());
    }
    fn micro(&self) -> bool {
        self.micro.load(Ordering::SeqCst)
    }
    fn definir_micro(&self, actif: bool) {
        self.micro.store(actif, Ordering::SeqCst);
    }
    fn etat(&self) -> (String, String) {
        ("repos".into(), String::new())
    }
    fn selection(&self) -> Option<Value> {
        None
    }
    fn quitter(&self) {}
}

/// Client de la barre de Jarvis (127.0.0.1:47802, `[givre] url`). Barre absente : les appels échouent en
/// silence (`None`) et on n'insiste pas pendant 10 s, comme `core/givre.py`.
pub struct Barre {
    port: u16,
    absente_jusqua: Mutex<Option<Instant>>,
}

impl Barre {
    pub fn new(port: u16) -> Barre {
        Barre { port, absente_jusqua: Mutex::new(None) }
    }

    /// `GET chemin` ; le JSON de la réponse, ou None (barre absente, erreur, 404).
    pub fn get(&self, chemin: &str) -> Option<Value> {
        self.appel("GET", chemin, None, Duration::from_secs(3))
    }

    /// `POST chemin` avec un corps JSON.
    pub fn post(&self, chemin: &str, corps: &Value) -> Option<Value> {
        self.appel("POST", chemin, Some(corps), Duration::from_secs(3))
    }

    /// `POST chemin` avec un délai de réponse long (outils de la barre qui peuvent durer : 330 s dans pc_rust.py).
    pub fn post_delai(&self, chemin: &str, corps: &Value, delai: Duration) -> Option<Value> {
        self.appel("POST", chemin, Some(corps), delai)
    }

    /// Notification dans l'île (`POST /notif`), envoyée en arrière-plan. `source` : « jarvis », « discord »…
    pub fn notif(&self, titre: &str, texte: &str, source: &str) {
        let (port, corps) = (self.port, json!({"titre": titre, "texte": texte, "source": source}));
        std::thread::spawn(move || {
            let _ = crate::http::requete("POST", port, "/notif", Some(&corps), &[], Duration::from_millis(1500));
        });
    }

    /// La barre répond-elle ?
    pub fn disponible(&self) -> bool {
        self.get("/etat").is_some_and(|v| v["ok"].as_bool().unwrap_or(false))
    }

    fn appel(&self, methode: &str, chemin: &str, corps: Option<&Value>, delai: Duration) -> Option<Value> {
        if self.absente_jusqua.lock().unwrap().is_some_and(|t| Instant::now() < t) {
            return None;
        }
        match crate::http::requete(methode, self.port, chemin, corps, &[], delai) {
            Ok((404, _)) => None,
            Ok((_, v)) if !v.is_null() => Some(v),
            Ok(_) => None,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::ConnectionRefused || e.kind() == std::io::ErrorKind::TimedOut {
                    *self.absente_jusqua.lock().unwrap() = Some(Instant::now() + Duration::from_secs(10));
                }
                None
            }
        }
    }
}

struct Interne {
    config: Value,
    jarvis: PathBuf,
    donnees: PathBuf,
    hote: Arc<dyn Hote>,
    pont: Arc<Pont>,
    barre: Barre,
    stockages: Mutex<HashMap<String, Arc<Stockage>>>,
    simulation: bool,
    appels: Mutex<Vec<(String, Value)>>,
    _n: AtomicU64,
}

/// Le contexte partagé des modules. `Clone` ne copie rien (un compteur de références).
#[derive(Clone)]
pub struct Ctx(Arc<Interne>);

impl Ctx {
    /// Construit le contexte. `config` : tout config.toml en JSON (sections `[general]`, `[givre]`…, défauts
    /// compris) ; `jarvis` : le dossier de Jarvis (main.py, config.toml, modeles\) ; `donnees` : `%APPDATA%\Jarvis`.
    pub fn nouveau(config: Value, jarvis: PathBuf, donnees: PathBuf, hote: Arc<dyn Hote>, pont: Arc<Pont>) -> Ctx {
        let port_barre = config["givre"]["url"].as_str().and_then(|u| u.rsplit(':').next()).and_then(|p| p.trim_matches('/').parse().ok()).unwrap_or(47802);
        Ctx(Arc::new(Interne {
            config,
            jarvis,
            donnees,
            hote,
            pont,
            barre: Barre::new(port_barre),
            stockages: Mutex::default(),
            simulation: false,
            appels: Mutex::default(),
            _n: AtomicU64::new(0),
        }))
    }

    /// Contexte de test : config vide, hôte muet, dossiers temporaires.
    pub fn pour_tests() -> Ctx {
        let tmp = std::env::temp_dir().join("jarvis-registre-tests");
        Ctx::nouveau(json!({}), tmp.clone(), tmp, Arc::new(HoteMuet::default()), Arc::new(Pont::new()))
    }

    /// Même contexte mais en mode simulation : les outils ne sont pas exécutés, [`Ctx::appels_simules`] les liste
    /// (équivalent de `python main.py --test`).
    pub fn simule(&self) -> Ctx {
        Ctx(Arc::new(Interne {
            config: self.0.config.clone(),
            jarvis: self.0.jarvis.clone(),
            donnees: self.0.donnees.clone(),
            hote: self.0.hote.clone(),
            pont: self.0.pont.clone(),
            barre: Barre::new(self.0.barre.port),
            stockages: Mutex::default(),
            simulation: true,
            appels: Mutex::default(),
            _n: AtomicU64::new(0),
        }))
    }

    pub fn simulation(&self) -> bool {
        self.0.simulation
    }

    /// Les outils « appelés » en simulation, dans l'ordre.
    pub fn appels_simules(&self) -> Vec<(String, Value)> {
        self.0.appels.lock().unwrap().clone()
    }

    pub(crate) fn noter_appel(&self, nom: &str, args: &Value) {
        self.0.appels.lock().unwrap().push((nom.to_string(), args.clone()));
    }

    // ── config ───────────────────────────────────────────
    /// Toute la config en JSON.
    pub fn config(&self) -> &Value {
        &self.0.config
    }

    /// Une valeur de config (`section`, `cle`), None si absente.
    pub fn cfg(&self, section: &str, cle: &str) -> Option<&Value> {
        self.0.config.get(section)?.get(cle)
    }

    /// Une valeur de config en texte (chaîne vide si absente).
    pub fn cfg_txt(&self, section: &str, cle: &str) -> String {
        match self.cfg(section, cle) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        }
    }

    /// Une valeur de config en nombre (0 si absente ou illisible).
    pub fn cfg_num(&self, section: &str, cle: &str) -> f64 {
        match self.cfg(section, cle) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
            Some(Value::Bool(b)) => f64::from(u8::from(*b)),
            _ => 0.0,
        }
    }

    /// Une valeur de config en oui/non (faux si absente).
    pub fn cfg_oui(&self, section: &str, cle: &str) -> bool {
        match self.cfg(section, cle) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
            Some(Value::String(s)) => !s.is_empty(),
            _ => false,
        }
    }

    // ── dossiers ─────────────────────────────────────────
    /// Le dossier de Jarvis (celui de main.py, config.toml, modeles\, extension-chrome\).
    pub fn dossier_jarvis(&self) -> &Path {
        &self.0.jarvis
    }

    /// `%APPDATA%\Jarvis` (journaux, réglages de la barre, flags).
    pub fn dossier_donnees(&self) -> &Path {
        &self.0.donnees
    }

    // ── voix et état ─────────────────────────────────────
    /// Jarvis dit `texte` à voix haute dès qu'il est libre.
    pub fn dire(&self, texte: &str) {
        if !texte.trim().is_empty() {
            self.0.hote.dire(texte);
        }
    }

    /// L'hôte : micro, état vocal, sélection, quitter.
    pub fn hote(&self) -> &dyn Hote {
        &*self.0.hote
    }

    // ── barre, extension, stockage, journal ──────────────
    /// Le client de la barre (47802).
    pub fn barre(&self) -> &Barre {
        &self.0.barre
    }

    /// Le pont avec l'extension Chrome.
    pub fn pont(&self) -> &Arc<Pont> {
        &self.0.pont
    }

    /// Envoie une commande à l'extension Chrome et attend sa réponse (`delai`) : raccourci de `pont().commande`.
    pub fn extension(&self, commande: Value, delai: Duration) -> Value {
        self.0.pont.commande(commande, delai)
    }

    /// La base JSON `nom` (`%APPDATA%\Jarvis\donnees\<nom>.json`). Le même objet est rendu à chaque appel.
    pub fn stockage(&self, nom: &str, defaut: Value) -> Arc<Stockage> {
        let mut s = self.0.stockages.lock().unwrap();
        s.entry(nom.to_string()).or_insert_with(|| Arc::new(Stockage::ouvrir(&self.0.donnees.join("donnees"), nom, defaut))).clone()
    }

    pub fn info(&self, message: &str) {
        crate::journal::info(message)
    }
    pub fn avert(&self, message: &str) {
        crate::journal::avert(message)
    }
    pub fn erreur(&self, message: &str) {
        crate::journal::erreur(message)
    }
}
