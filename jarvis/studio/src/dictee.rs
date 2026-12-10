//! La dictée (bouton micro de la zone de saisie) et l'« oreille » de l'API Studio (écoute pour l'île).
//!
//! Le micro et la transcription tournent dans des fils à part ; l'interface ne fait que lire un état (atomiques) et un canal.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::api_studio::Oreille;
use crate::capture::{self, Params};
use crate::transcription;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EtatDictee {
    Repos,
    Ecoute,
    Transcription,
}

fn etat_de(n: u8) -> EtatDictee {
    match n {
        1 => EtatDictee::Ecoute,
        2 => EtatDictee::Transcription,
        _ => EtatDictee::Repos,
    }
}

pub struct Dictee {
    etat: Arc<AtomicU8>,
    niveau: Arc<AtomicU32>,
    arret: Arc<AtomicBool>,
    tx: Sender<Result<String, String>>,
    rx: Receiver<Result<String, String>>,
    /// Le dernier message d'erreur, affiché sous la zone de saisie.
    pub erreur: Option<String>,
}

impl Default for Dictee {
    fn default() -> Self {
        let (tx, rx) = channel();
        Dictee { etat: Arc::new(AtomicU8::new(0)), niveau: Arc::new(AtomicU32::new(0)), arret: Arc::new(AtomicBool::new(false)), tx, rx, erreur: None }
    }
}

impl Dictee {
    pub fn etat(&self) -> EtatDictee {
        etat_de(self.etat.load(Ordering::Relaxed))
    }

    /// Volume du micro, de 0 à 1.
    pub fn niveau(&self) -> f32 {
        f32::from_bits(self.niveau.load(Ordering::Relaxed))
    }

    /// Clic sur le micro : démarre l'écoute, ou l'arrête (la transcription suit).
    pub fn basculer(&mut self, ctx: &egui::Context) {
        match self.etat() {
            EtatDictee::Transcription => {}
            EtatDictee::Ecoute => self.arret.store(true, Ordering::SeqCst),
            EtatDictee::Repos => {
                self.erreur = None;
                if let Err(e) = transcription::disponible() {
                    self.erreur = Some(e);
                    return;
                }
                self.arret.store(false, Ordering::SeqCst);
                self.etat.store(1, Ordering::SeqCst);
                let (etat, niveau, arret, tx, ctx) = (self.etat.clone(), self.niveau.clone(), self.arret.clone(), self.tx.clone(), ctx.clone());
                let lance = std::thread::Builder::new().name("dictee".into()).spawn(move || {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<String, String> {
                        let enr = capture::enregistrer(&Params::dictee(), &arret, &niveau).map_err(|e| e.message())?;
                        if !enr.parole || enr.pcm.len() < capture::TAUX as usize / 3 {
                            return Err("Je n'ai rien entendu. Parle plus près du micro, puis réessaie.".into());
                        }
                        etat.store(2, Ordering::SeqCst);
                        ctx.request_repaint();
                        let t = transcription::transcrire(&enr.pcm)?;
                        if t.trim().is_empty() {
                            return Err("Je n'ai rien compris. Réessaie en parlant plus distinctement.".into());
                        }
                        Ok(t)
                    }))
                    .unwrap_or_else(|_| Err("La dictée a rencontré un problème inattendu.".to_string()));
                    let _ = tx.send(r);
                    etat.store(0, Ordering::SeqCst);
                    ctx.request_repaint();
                });
                if lance.is_err() {
                    self.etat.store(0, Ordering::SeqCst);
                    self.erreur = Some("Impossible de lancer la dictée.".into());
                }
            }
        }
    }

    /// À appeler à chaque image : renvoie le texte dicté quand la transcription est terminée.
    pub fn sondage(&mut self) -> Option<String> {
        let mut texte = None;
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Ok(t) => texte = Some(t),
                Err(e) => self.erreur = Some(e),
            }
        }
        texte
    }

    pub fn arreter_tout(&self) {
        self.arret.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn simuler(&mut self, etat: EtatDictee, niveau: f32, erreur: Option<&str>) {
        self.etat.store(etat as u8, Ordering::SeqCst);
        self.niveau.store(niveau.to_bits(), Ordering::SeqCst);
        self.erreur = erreur.map(str::to_string);
    }
}

/// Insère `dicte` dans `saisie` à la position `debut..fin` (en caractères ; une sélection est remplacée).
/// Ajoute une espace avant/après si besoin. Renvoie le nouveau texte et la position du curseur après l'insertion.
pub fn inserer_a(saisie: &str, debut: usize, fin: usize, dicte: &str) -> (String, usize) {
    let dicte = dicte.trim();
    let car: Vec<char> = saisie.chars().collect();
    let (a, b) = (debut.min(fin).min(car.len()), debut.max(fin).min(car.len()));
    let avant: String = car[..a].iter().collect();
    let apres: String = car[b..].iter().collect();
    let mut milieu = String::new();
    if car[..a].last().is_some_and(|c| !c.is_whitespace()) {
        milieu.push(' ');
    }
    milieu.push_str(dicte);
    if car[b..].first().is_some_and(|c| !c.is_whitespace() && !matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')')) {
        milieu.push(' ');
    }
    let curseur = avant.chars().count() + milieu.chars().count();
    (format!("{avant}{milieu}{apres}"), curseur)
}

/// Insère le texte dicté dans la zone de saisie (identifiant `id`) à la position du curseur, puis place le curseur après.
pub fn appliquer(ctx: &egui::Context, id: egui::Id, saisie: &mut String, dicte: &str) {
    use egui::text::{CCursor, CCursorRange};
    let n = saisie.chars().count();
    let etat = egui::TextEdit::load_state(ctx, id);
    let (a, b) = etat
        .as_ref()
        .and_then(|s| s.cursor.char_range())
        .map(|r| {
            let (p, q): (usize, usize) = (r.primary.index.into(), r.secondary.index.into());
            (p.min(q), p.max(q))
        })
        .unwrap_or((n, n));
    let (nouveau, curseur) = inserer_a(saisie, a, b, dicte);
    *saisie = nouveau;
    let mut etat = etat.unwrap_or_default();
    etat.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(curseur))));
    etat.store(ctx, id);
}

// ---------------------------------------------------------------------------------------------------- l'oreille de l'API

/// Écoute pour l'île : enregistre jusqu'à ~1,2 s de silence, transcrit en local.
#[derive(Default)]
pub struct OreilleReelle {
    arret: Mutex<Option<Arc<AtomicBool>>>,
    ecoute: AtomicBool,
}

impl Oreille for OreilleReelle {
    fn ecouter(&self, max_secondes: u32) -> Result<String, String> {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.ecouter_interne(max_secondes))).unwrap_or_else(|_| Err("L'écoute a rencontré un problème inattendu.".to_string()));
        self.ecoute.store(false, Ordering::SeqCst);
        r
    }

    fn arreter(&self) {
        if let Some(a) = self.arret.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            a.store(true, Ordering::SeqCst);
        }
    }

    fn ecoute(&self) -> bool {
        self.ecoute.load(Ordering::SeqCst)
    }
}

impl OreilleReelle {
    fn ecouter_interne(&self, max_secondes: u32) -> Result<String, String> {
        transcription::disponible()?;
        let arret = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.arret.lock() {
            *g = Some(arret.clone());
        }
        self.ecoute.store(true, Ordering::SeqCst);
        let niveau = AtomicU32::new(0);
        let r = capture::enregistrer(&Params::api(max_secondes), &arret, &niveau);
        self.ecoute.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.arret.lock() {
            *g = None;
        }
        let enr = r.map_err(|e| e.message())?;
        if !enr.parole || enr.pcm.len() < capture::TAUX as usize / 3 {
            return Err("Je n'ai rien entendu.".into());
        }
        let t = transcription::transcrire(&enr.pcm)?;
        if t.trim().is_empty() {
            return Err("Je n'ai rien compris.".into());
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_au_curseur() {
        assert_eq!(inserer_a("", 0, 0, "bonjour"), ("bonjour".into(), 7));
        assert_eq!(inserer_a("ab cd", 2, 2, "xx"), ("ab xx cd".into(), 5));
        assert_eq!(inserer_a("ab cd", 3, 3, "xx"), ("ab xx cd".into(), 6));
        // sélection remplacée, accents comptés en caractères
        assert_eq!(inserer_a("éé ZZ fin", 3, 5, " ok "), ("éé ok fin".into(), 5));
        assert_eq!(inserer_a("fin.", 3, 3, "voilà"), ("fin voilà.".into(), 9));
        assert_eq!(inserer_a("abc", 99, 99, "d"), ("abc d".into(), 5));
    }

    #[test]
    fn dictee_ne_demarre_pas_sans_moteur_et_ne_plante_pas() {
        let ctx = egui::Context::default();
        let mut d = Dictee::default();
        if transcription::racine().is_none() {
            d.basculer(&ctx);
            assert_eq!(d.etat(), EtatDictee::Repos);
            assert!(d.erreur.as_deref().is_some_and(|e| e.contains("moteur de transcription")));
        }
    }
}
