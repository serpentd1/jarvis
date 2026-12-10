//! Autorisations : qui a le droit de faire quoi.
//!
//! Trois niveaux d'outils : Lire (libre), Modifier (accord demandé, « Toujours » possible), Dangereux (accord à chaque fois).
//! Quatre modes, à la manière de Claude Code (Maj+Tab pour passer de l'un à l'autre) :
//! - Demander (défaut) ; - Accepter les modifications automatiquement (Dangereux demande encore) ;
//! - Plan (lecture seule : l'agent propose un plan, n'agit qu'après validation) ; - Tout autoriser (MODE LIBRE).
//! Toute action d'un outil passe par `Gestion::soumettre`.

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::Sender;

use eframe::egui::{self, RichText};

use crate::themes::Theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Niveau {
    Lire,
    Modifier,
    Dangereux,
}

impl Niveau {
    pub fn libelle(self) -> &'static str {
        match self {
            Niveau::Lire => "Lire",
            Niveau::Modifier => "Modifier",
            Niveau::Dangereux => "Dangereux",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModePermission {
    Demander,
    AccepterModifs,
    Plan,
    ToutAutoriser,
}

pub const MODES: [ModePermission; 4] = [ModePermission::Demander, ModePermission::AccepterModifs, ModePermission::Plan, ModePermission::ToutAutoriser];

impl ModePermission {
    pub fn libelle(self) -> &'static str {
        match self {
            ModePermission::Demander => "Demander",
            ModePermission::AccepterModifs => "Accepter les modifications",
            ModePermission::Plan => "Plan (lecture seule)",
            ModePermission::ToutAutoriser => "Tout autoriser",
        }
    }
    pub fn court(self) -> &'static str {
        match self {
            ModePermission::Demander => "Demander",
            ModePermission::AccepterModifs => "Modifs auto",
            ModePermission::Plan => "Plan",
            ModePermission::ToutAutoriser => "Tout autoriser",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            ModePermission::Demander => "demander",
            ModePermission::AccepterModifs => "modifs",
            ModePermission::Plan => "plan",
            ModePermission::ToutAutoriser => "tout",
        }
    }
    pub fn depuis(s: &str) -> ModePermission {
        match s {
            "modifs" => ModePermission::AccepterModifs,
            "plan" => ModePermission::Plan,
            "tout" => ModePermission::ToutAutoriser,
            _ => ModePermission::Demander,
        }
    }
    pub fn suivant(self) -> ModePermission {
        let i = MODES.iter().position(|m| *m == self).unwrap_or(0);
        MODES[(i + 1) % MODES.len()]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    UneFois,
    Toujours,
    Refuser,
}

/// Une demande d'accord en attente. `reponse` : le fil qui attend la décision (None pour la démo).
pub struct Demande {
    /// Identifiant unique (l'API Studio s'en sert pour répondre à la bonne demande).
    pub id: u64,
    pub outil: String,
    pub niveau: Niveau,
    pub detail: String,
    pub reponse: Option<Sender<Decision>>,
}

#[derive(Default)]
pub struct Gestion {
    /// Interrupteur « TOUT AUTORISER » (MODE LIBRE).
    pub tout_autoriser: bool,
    /// Le mode choisi quand TOUT AUTORISER est éteint (Demander, Accepter les modifs, Plan).
    pub base: Option<ModePermission>,
    pub toujours: HashSet<String>,
    pub en_attente: VecDeque<Demande>,
}

impl Gestion {
    pub fn mode(&self) -> ModePermission {
        if self.tout_autoriser {
            ModePermission::ToutAutoriser
        } else {
            self.base.filter(|m| *m != ModePermission::ToutAutoriser).unwrap_or(ModePermission::Demander)
        }
    }

    /// Faut-il demander ? (faux = c'est autorisé tout de suite)
    pub fn faut_demander(&self, niveau: Niveau, outil: &str) -> bool {
        if self.tout_autoriser {
            return false;
        }
        match niveau {
            Niveau::Lire => false,
            Niveau::Modifier => self.mode() != ModePermission::AccepterModifs && !self.toujours.contains(outil),
            Niveau::Dangereux => true,
        }
    }

    /// Reçoit une demande : répond tout de suite si c'est libre, sinon la met en file (le bandeau l'affiche).
    pub fn soumettre(&mut self, d: Demande) {
        if !self.faut_demander(d.niveau, &d.outil) {
            if let Some(r) = &d.reponse {
                let _ = r.send(Decision::UneFois);
            }
            return;
        }
        self.en_attente.push_back(d);
    }

    /// Applique la décision de l'utilisateur à la première demande de la file.
    pub fn repondre(&mut self, dec: Decision) {
        let Some(d) = self.en_attente.pop_front() else { return };
        if dec == Decision::Toujours && d.niveau == Niveau::Modifier {
            self.toujours.insert(d.outil.clone());
        }
        if let Some(r) = d.reponse {
            let _ = r.send(dec);
        }
    }

    /// Tout refuser (ex. quand on coupe la génération).
    pub fn tout_refuser(&mut self) {
        while !self.en_attente.is_empty() {
            self.repondre(Decision::Refuser);
        }
    }
}

/// Le bandeau d'accord, à placer sous la barre de titre. Renvoie la décision prise ce tour-ci.
pub fn bandeau(ui: &mut egui::Ui, g: &Gestion, th: &Theme) -> Option<Decision> {
    let d = g.en_attente.front()?;
    let mut choix = None;
    let couleur = if d.niveau == Niveau::Dangereux { th.danger } else { th.avert };
    egui::Frame::new()
        .fill(th.carte)
        .stroke(egui::Stroke::new(1.5, couleur))
        .corner_radius(th.r(12))
        .shadow(th.ombre_douce(14))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("🔐 Accord demandé ({})", d.niveau.libelle())).color(couleur).strong());
                ui.label(RichText::new(format!("{} : {}", d.outil, d.detail)).color(th.texte));
                if g.en_attente.len() > 1 {
                    ui.label(RichText::new(format!("(+{} en attente)", g.en_attente.len() - 1)).color(th.faible));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Refuser").clicked() {
                        choix = Some(Decision::Refuser);
                    }
                    if d.niveau == Niveau::Modifier && ui.button("Toujours").clicked() {
                        choix = Some(Decision::Toujours);
                    }
                    if ui.add(egui::Button::new(RichText::new("Autoriser une fois").color(th.texte_sur_accent)).fill(th.accent)).clicked() {
                        choix = Some(Decision::UneFois);
                    }
                });
            });
        });
    choix
}
