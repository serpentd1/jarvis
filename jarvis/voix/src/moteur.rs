//! Le moteur : le registre d'outils Rust (jarvis-registre) + le Python de secours, fusionnes derriere les routes
//! /cerveau/* et /api/{nom} de 127.0.0.1:47801 (memes JSON que le Python seul, core/serveur.py).
//!
//! Regles de fusion (pendant que les modules passent du Python au Rust) :
//! * outils : la liste Python (dans son ordre) ou, en cas de doublon, l'outil Rust prend la place ; puis les
//!   outils Rust qui n'existent pas en Python ;
//! * outil : Rust s'il le connait, sinon le Python de secours (lance a la demande) ;
//! * avant : intercepteur Rust, puis Python ; sinon le raccourci de priorite la plus basse (Rust si egalite) ;
//! * contexte : texte Rust puis texte Python ; apres / fin : les deux registres ;
//! * confirmer : les identifiants Rust sont > 1 000 000 000, ceux du Python sont petits.

use crate::config::Config;
use crate::orchestre::Msg;
use crate::secours::Secours;
use jarvis_registre::{Avant, Hote, Pont, Registre};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Codes de sortie de JarvisVoix.exe (les memes que main.py ; Jarvis.exe les lit).
pub const SORTIE_QUITTER: i32 = 0;
pub const SORTIE_REDEMARRER: i32 = 3;
pub const SORTIE_COUPER_VOIX: i32 = 4;

/// Ce que les modules voient de Jarvis (`ctx.etat` en Python) : la voix, l'etat, la selection.
pub struct HoteVoix {
    pub tx: Sender<Msg>,
    pub micro: Arc<AtomicBool>,
    pub etat: Arc<Mutex<(String, String)>>,
    pub selection: Mutex<Option<Value>>,
    pub sortie: AtomicI32,
}

impl HoteVoix {
    /// Demande l'arret de JarvisVoix avec ce code de sortie.
    pub fn arreter(&self, code: i32) {
        self.sortie.store(code, Ordering::SeqCst);
        let _ = self.tx.send(Msg::Quitter);
    }
}

impl Hote for HoteVoix {
    fn dire(&self, texte: &str) {
        let _ = self.tx.send(Msg::Dire(texte.trim().to_string()));
    }
    fn micro(&self) -> bool {
        self.micro.load(Ordering::SeqCst)
    }
    fn definir_micro(&self, actif: bool) {
        self.micro.store(actif, Ordering::SeqCst);
        let _ = self.tx.send(Msg::Micro(actif));
    }
    fn etat(&self) -> (String, String) {
        self.etat.lock().unwrap().clone()
    }
    fn selection(&self) -> Option<Value> {
        self.selection.lock().unwrap().clone()
    }
    fn quitter(&self) {
        self.arreter(SORTIE_QUITTER);
    }
}

pub struct Moteur {
    pub cfg: Config,
    pub registre: Arc<Registre>,
    pub pont: Arc<Pont>,
    pub secours: Arc<Secours>,
    pub hote: Arc<HoteVoix>,
    pub jeton: String,
}

const DELAI_PYTHON: Duration = Duration::from_secs(130);

fn erreur(code: u16, texte: &str) -> (u16, Value) {
    (code, json!({"ok": false, "erreur": texte}))
}

/// Decode « %C3%A9 » et « + » d'une chaine de requete.
fn decoder(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'+' => o.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                o.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("0"), 16).unwrap_or(b'%'));
                i += 2;
            }
            c => o.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).to_string()
}

/// « a=1&b=x%20y » -> {"a": "1", "b": "x y"} (comme `dict(request.query)` : la derniere valeur gagne).
pub fn parametres(requete: &str) -> Value {
    let mut m = serde_json::Map::new();
    for p in requete.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        m.insert(decoder(k), Value::String(decoder(v)));
    }
    Value::Object(m)
}

impl Moteur {
    fn python(&self, methode: &str, chemin: &str, corps: Option<&Value>, lancer: bool) -> Option<(u16, Value)> {
        self.secours.appel(methode, chemin, corps, DELAI_PYTHON, lancer)
    }

    /// `POST /cerveau/{quoi}` : (code HTTP, JSON).
    pub fn cerveau(&self, quoi: &str, d: &Value) -> (u16, Value) {
        match quoi {
            "outils" => (200, self.outils()),
            "outil" => self.outil(d),
            "confirmer" => self.confirmer(d),
            "avant" => (200, self.avant(d["texte"].as_str().unwrap_or(""))),
            "contexte" => (200, self.contexte(d["question"].as_str().unwrap_or(""))),
            "apres" => {
                self.apres(d["question"].as_str().unwrap_or(""), d["reponse"].as_str().unwrap_or(""), d);
                (200, json!({"ok": true}))
            }
            "fin" => (200, json!({"ok": true, "dire": self.fin().unwrap_or_default()})),
            _ => erreur(404, "route inconnue"),
        }
    }

    fn outils(&self) -> Value {
        let rust = self.registre.schemas();
        let tous_rust = self.registre.noms_outils();
        let nom = |s: &Value| s["function"]["name"].as_str().unwrap_or("").to_string();
        let python = self.python("POST", "/cerveau/outils", Some(&json!({})), true).filter(|r| r.0 == 200);
        let mut sortie: Vec<Value> = Vec::new();
        if let Some((_, j)) = &python {
            for s in j["outils"].as_array().cloned().unwrap_or_default() {
                let n = nom(&s);
                if tous_rust.contains(&n) {
                    // doublon : l'outil Rust prend la place (et s'il est cache a l'IA, il disparait)
                    if let Some(r) = rust.iter().find(|r| nom(r) == n) {
                        sortie.push(r.clone());
                    }
                } else {
                    sortie.push(s);
                }
            }
        }
        for r in rust {
            let n = nom(&r);
            if !sortie.iter().any(|s| nom(s) == n) {
                sortie.push(r);
            }
        }
        json!({"ok": true, "outils": sortie})
    }

    fn outil(&self, d: &Value) -> (u16, Value) {
        let nom = d["nom"].as_str().unwrap_or("");
        let args = d.get("args").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
        if self.registre.a_outil(nom) {
            return (200, self.registre.executer_json(nom, args));
        }
        match self.python("POST", "/cerveau/outil", Some(&json!({"nom": nom, "args": args})), true) {
            Some(r) => r,
            None => (200, self.registre.executer_json(nom, args)), // « Je ne sais pas encore faire ça. »
        }
    }

    fn confirmer(&self, d: &Value) -> (u16, Value) {
        let id = d["id"].as_u64().unwrap_or(0);
        if let Some(v) = self.registre.confirmer(id) {
            return (200, v);
        }
        self.python("POST", "/cerveau/confirmer", Some(&json!({"id": id})), false)
            .unwrap_or((200, json!({"ok": false, "dire": "Il n'y a plus rien à confirmer."})))
    }

    fn avant(&self, texte: &str) -> Value {
        let rust = self.registre.avant(texte);
        if let Avant::Dire(d) = &rust {
            return json!({"ok": true, "dire": d});
        }
        let py = self.python("POST", "/cerveau/avant", Some(&json!({"texte": texte})), true).filter(|r| r.0 == 200).map(|r| r.1);
        if let Some(p) = &py {
            if let Some(d) = p["dire"].as_str().filter(|d| !d.is_empty()) {
                return json!({"ok": true, "dire": d});
            }
            if p["oubli"].as_bool().unwrap_or(false) {
                return json!({"ok": true, "oubli": true});
            }
        }
        if rust == Avant::Oubli {
            return json!({"ok": true, "oubli": true});
        }
        let appels_py = py.as_ref().and_then(|p| p["appels"].as_array().map(|a| (a.clone(), p["priorite"].as_i64().unwrap_or(50))));
        match (rust, appels_py) {
            (Avant::Appels { appels, priorite }, Some((_, pp))) if priorite as i64 <= pp => json!({"ok": true, "appels": appels.iter().map(|(n, a)| json!([n, a])).collect::<Vec<_>>()}),
            (_, Some((a, _))) => json!({"ok": true, "appels": a}),
            (r @ Avant::Appels { .. }, None) => {
                let mut j = r.json();
                j["ok"] = json!(true);
                j
            }
            _ => json!({"ok": true}),
        }
    }

    fn contexte(&self, question: &str) -> Value {
        let mut morceaux = vec![self.registre.contexte_texte(question)];
        if let Some((200, j)) = self.python("POST", "/cerveau/contexte", Some(&json!({"question": question})), true) {
            morceaux.push(j["texte"].as_str().unwrap_or("").to_string());
        }
        morceaux.retain(|m| !m.is_empty());
        json!({"ok": true, "texte": morceaux.join("\n\n")})
    }

    fn apres(&self, question: &str, reponse: &str, d: &Value) {
        self.registre.lancer_apres_echange(question, reponse);
        if self.secours.en_marche() {
            let (secours, d) = (self.secours.clone(), d.clone());
            std::thread::spawn(move || {
                let _ = secours.appel("POST", "/cerveau/apres", Some(&d), DELAI_PYTHON, false);
            });
        }
    }

    /// « Stop » : ce qu'il faut dire (bilan de revision…), None si rien. Les deux registres sont consultes ;
    /// le Python n'est pas lance pour ca (s'il ne tourne pas, il n'a rien en cours).
    pub fn fin(&self) -> Option<String> {
        let mut dire = self.registre.fin();
        if let Some((200, j)) = self.python("POST", "/cerveau/fin", Some(&json!({})), false) {
            if let Some(d) = j["dire"].as_str().filter(|d| !d.is_empty()) {
                dire = Some(d.to_string());
            }
        }
        dire
    }

    /// `GET/POST /api/{nom}` : (code HTTP, JSON). `requete` : la chaine de requete (GET).
    pub fn api(&self, nom: &str, methode: &str, requete: &str, corps: &Value) -> (u16, Value) {
        let donnees = if methode == "POST" { corps.clone() } else { parametres(requete) };
        match self.registre.appeler_api(nom, methode, donnees.clone()) {
            Some(Ok(v)) => return (200, v),
            Some(Err(e)) => return erreur(500, &e),
            None => {}
        }
        let chemin = if methode == "GET" && !requete.is_empty() { format!("/api/{nom}?{requete}") } else { format!("/api/{nom}") };
        self.python(methode, &chemin, (methode == "POST").then_some(&donnees), true)
            .unwrap_or_else(|| erreur(404, "inconnu ou Jarvis démarre encore"))
    }

    /// Un evenement de l'extension que Rust n'a pas pris : le Python de secours le recoit (il le lance si besoin).
    pub fn evenement_extension(&self, evenement: Value) {
        let secours = self.secours.clone();
        std::thread::spawn(move || {
            let _ = secours.appel("POST", "/interne/evenement", Some(&json!({"donnees": evenement})), Duration::from_secs(10), true);
        });
    }

    /// `/oublier` : nouvelle conversation (la barre, et le Python s'il tourne).
    pub fn oublier(&self) {
        let port = self.cfg.port_barre();
        std::thread::spawn(move || {
            let _ = jarvis_registre::http::requete("POST", port, "/cerveau/oublier", Some(&json!({})), &[], Duration::from_secs(2));
        });
        if self.secours.en_marche() {
            let secours = self.secours.clone();
            std::thread::spawn(move || {
                let _ = secours.appel("POST", "/interne/oublier", Some(&json!({})), Duration::from_secs(5), false);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requete_decodee() {
        assert_eq!(parametres("a=1&b=x%20y+z&c=%C3%A9"), json!({"a": "1", "b": "x y z", "c": "é"}));
        assert_eq!(parametres(""), json!({}));
        assert_eq!(parametres("a=%2"), json!({"a": "%2"}));
    }
}
