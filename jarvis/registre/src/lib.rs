//! # jarvis-registre
//!
//! L'équivalent Rust du registre Python (`modules/__init__.py`). Un **module** est une valeur qui implémente
//! [`Module`] ; son `installer` enregistre dans un [`Registre`] :
//!
//! * des **outils** ([`Registre::outil`]) proposés à l'IA, qui renvoient un [`Resultat`] ;
//! * des **règles** ([`Registre::regle`]) : une expression régulière sur le texte normalisé, qui renvoie la liste
//!   des outils à appeler (raccourcis sans IA) ;
//! * des **contextes** ([`Registre::contexte`]), des **API** `/api/{nom}` ([`Registre::api`]), des
//!   **intercepteurs**, des **fins de conversation**, des **après-échanges** et des **tâches de fond**.
//!
//! Tout ce que les modules Python lisaient dans `ctx` est dans [`Ctx`] : config, dossiers, `dire`, client de la
//! barre, extension Chrome ([`Pont`]), stockage JSON ([`Stockage`]) et journal.
//!
//! Le registre est indépendant de la voix : l'hôte (JarvisVoix.exe) le sert sous `/cerveau/*` et `/api/*` et
//! fusionne ses listes avec celles du Python de secours (les outils Rust gagnent en cas de doublon).
//!
//! ```
//! use jarvis_registre::*;
//! struct Bonjour;
//! impl Module for Bonjour {
//!     fn installer(&self, reg: &mut Registre) {
//!         reg.outil("dire_bonjour", "Dit bonjour.", vec![("nom", Param::texte("prénom"))], &["nom"],
//!             |a| Resultat::dire(format!("Bonjour {} !", a.texte("nom").unwrap_or_default())));
//!         reg.regle(r"^salut (?P<nom>\w+)$", 50, |m, _| Some(vec![appel("dire_bonjour", serde_json::json!({"nom": &m["nom"]}))]));
//!     }
//! }
//! let mut reg = Registre::new(Ctx::pour_tests());
//! Bonjour.installer(&mut reg);
//! assert_eq!(reg.executer("dire_bonjour", serde_json::json!({"nom": "Léa"})).dire, "Bonjour Léa !");
//! ```

pub mod ctx;
pub mod duree;
pub mod http;
pub mod fichier_sur;
pub mod jeton;
pub mod json_sur;
pub mod journal;
pub mod pilotage;
pub mod pont;
pub mod registre;
pub mod resultat;
pub mod securite;
pub mod stockage;
pub mod temps;
pub mod texte;

pub use ctx::{Barre, Ctx, Hote, HoteMuet};
pub use duree::{duree_en_secondes, nombre};
pub use pont::{Pont, Sortie};
pub use registre::{Appel, Args, Avant, Param, Registre, appel};
pub use resultat::Resultat;
pub use stockage::Stockage;
pub use texte::{masquer_codes, normaliser, sans_accents};

/// Un module de Jarvis (un fichier `modules/*.py` porté en Rust). Chaque lot de modules est un crate qui
/// expose une valeur implémentant ce trait ; l'hôte appelle `installer` au démarrage, une seule fois.
pub trait Module: Send + Sync {
    /// Enregistre les outils, règles, contextes, API… du module. Les closures qui ont besoin de la config, de
    /// `dire`, de la barre… capturent `reg.ctx()`.
    fn installer(&self, reg: &mut Registre);
}
