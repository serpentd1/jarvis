//! Pont avec l'extension Chrome (WebSocket ws://127.0.0.1:47801/extension). Même protocole que `core/pont.py` :
//!
//! * l'extension envoie des événements `{"type": "discord_message", ...}` ;
//! * Jarvis envoie des commandes `{"commande": "video", "action": "pause", "id": 7}` et l'extension répond
//!   `{"type": "reponse", "id": 7, "ok": true, ...}`.
//!
//! Les modules utilisent [`Pont::commande`], [`Pont::connecte`] et [`Pont::abonner`] (via `ctx.pont()`).
//! Le serveur WebSocket de l'hôte utilise [`Pont::connecter`], [`Pont::recevoir`] et [`Pont::deconnecter`].

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Ce que le serveur WebSocket doit envoyer à l'extension.
pub enum Sortie {
    /// Un message texte (JSON).
    Texte(String),
    /// Fermer la connexion (une connexion plus récente la remplace).
    Fermer,
}

type Abonne = Arc<dyn Fn(Value) + Send + Sync>;

#[derive(Default)]
struct Etat {
    connexion: Option<(u64, Sender<Sortie>)>,
    attentes: HashMap<u64, Sender<Value>>,
}

#[derive(Default)]
pub struct Pont {
    etat: Mutex<Etat>,
    abonnes: Mutex<HashMap<String, Vec<Abonne>>>,
    ids: AtomicU64,
    connexions: AtomicU64,
}

impl Pont {
    pub fn new() -> Pont {
        Pont::default()
    }

    /// L'extension est-elle connectée ?
    pub fn connecte(&self) -> bool {
        self.etat.lock().unwrap().connexion.is_some()
    }

    /// Appelle `f(evenement)` (dans un fil à part) à chaque événement `type_evenement` de l'extension.
    pub fn abonner(&self, type_evenement: &str, f: impl Fn(Value) + Send + Sync + 'static) {
        self.abonnes.lock().unwrap().entry(type_evenement.to_string()).or_default().push(Arc::new(f));
    }

    /// Y a-t-il un abonné Rust pour ce type d'événement ?
    pub fn a_un_abonne(&self, type_evenement: &str) -> bool {
        self.abonnes.lock().unwrap().get(type_evenement).is_some_and(|v| !v.is_empty())
    }

    /// Envoie une commande à Chrome et attend sa réponse (`delai`, 10 s dans les modules Python).
    /// Toujours un JSON : en cas d'échec `{"ok": false, "erreur": "..."}`.
    pub fn commande(&self, donnees: Value, delai: Duration) -> Value {
        let id = self.ids.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx_rep, rx_rep) = channel();
        {
            let mut e = self.etat.lock().unwrap();
            let Some((_, sortie)) = &e.connexion else {
                return json!({"ok": false, "erreur": "l'extension Chrome n'est pas connectée"});
            };
            let mut d = if donnees.is_object() { donnees } else { json!({}) };
            d["id"] = json!(id);
            if sortie.send(Sortie::Texte(d.to_string())).is_err() {
                return json!({"ok": false, "erreur": "l'extension Chrome n'est pas connectée"});
            }
            e.attentes.insert(id, tx_rep);
        }
        let rep = rx_rep.recv_timeout(delai);
        self.etat.lock().unwrap().attentes.remove(&id);
        rep.unwrap_or_else(|_| json!({"ok": false, "erreur": "Chrome n'a pas répondu à temps"}))
    }

    /// (hôte) Une extension vient de se connecter : renvoie son numéro de connexion. La plus récente remplace
    /// l'ancienne, qui reçoit [`Sortie::Fermer`].
    pub fn connecter(&self, sortie: Sender<Sortie>) -> u64 {
        let n = self.connexions.fetch_add(1, Ordering::SeqCst) + 1;
        let ancienne = self.etat.lock().unwrap().connexion.replace((n, sortie));
        if let Some((_, s)) = ancienne {
            let _ = s.send(Sortie::Fermer);
        }
        n
    }

    /// (hôte) La connexion `n` est terminée.
    pub fn deconnecter(&self, n: u64) {
        let mut e = self.etat.lock().unwrap();
        if e.connexion.as_ref().is_some_and(|(c, _)| *c == n) {
            e.connexion = None;
        }
    }

    /// (hôte) Un message texte reçu de l'extension. Les réponses réveillent [`Pont::commande`], les événements
    /// vont aux abonnés Rust. Renvoie l'événement quand AUCUN abonné Rust ne l'a pris : l'hôte le relaie alors
    /// au Python de secours.
    pub fn recevoir(&self, texte: &str) -> Option<Value> {
        let d: Value = serde_json::from_str(texte).ok().filter(Value::is_object)?;
        match d["type"].as_str() {
            Some("reponse") => {
                if let Some(id) = d["id"].as_u64() {
                    if let Some(tx) = self.etat.lock().unwrap().attentes.get(&id) {
                        let _ = tx.send(d);
                    }
                }
                None
            }
            Some("pong") | Some("bonjour") | None => None,
            Some(type_) => {
                let abonnes = self.abonnes.lock().unwrap().get(type_).cloned().unwrap_or_default();
                if abonnes.is_empty() {
                    return Some(d);
                }
                for f in abonnes {
                    let d = d.clone();
                    std::thread::spawn(move || {
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(d))).is_err() {
                            crate::journal::erreur("evenement de l'extension en erreur");
                        }
                    });
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commande_et_reponse() {
        let pont = Arc::new(Pont::new());
        assert_eq!(pont.commande(json!({"commande": "x"}), Duration::from_millis(50))["ok"], false);
        let (tx, rx) = channel();
        let n = pont.connecter(tx);
        let p2 = pont.clone();
        let t = std::thread::spawn(move || p2.commande(json!({"commande": "video"}), Duration::from_secs(2)));
        let Sortie::Texte(envoye) = rx.recv().unwrap() else { panic!() };
        let id = serde_json::from_str::<Value>(&envoye).unwrap()["id"].as_u64().unwrap();
        assert!(pont.recevoir(&json!({"type": "reponse", "id": id, "ok": true}).to_string()).is_none());
        assert_eq!(t.join().unwrap()["ok"], true);
        // pas de reponse : delai
        let r = pont.commande(json!({"commande": "x"}), Duration::from_millis(50));
        assert_eq!(r["erreur"], "Chrome n'a pas répondu à temps");
        // evenement sans abonne : rendu a l'hote ; une nouvelle connexion remplace l'ancienne
        assert!(pont.recevoir(r#"{"type":"discord_message"}"#).is_some());
        let (tx2, _rx2) = channel();
        pont.connecter(tx2);
        while let Ok(m) = rx.try_recv() {
            if matches!(m, Sortie::Fermer) {
                return pont.deconnecter(n);
            }
        }
        panic!("l'ancienne connexion devait etre fermee");
    }
}
