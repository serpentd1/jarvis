//! Pages « Mon PC » et « Modèles recommandés » (Réglages > IA locale), animation de scan, installation avec Ollama (avec
//! confirmation), test de vitesse et déblocage « Local complet ».

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke, vec2};

use crate::app::{App, segments};
use crate::catalogue_local::{self as cat, Deblocage, Evaluation, Machine, Verdict};
use crate::materiel::{self, Materiel, Niveau, SEUIL_VITESSE_TOKS, Scan, Vitesse, Vitesses};
use crate::ollama::{self, Progression};
use crate::reglages_pages::{bouton_primaire, carte};
use crate::themes::Theme;

#[derive(Clone)]
pub enum EtatVit {
    EnCours(String),
    Erreur(String),
}

pub struct EtatPc {
    pub scan: Scan,
    pub vitesses: Arc<Mutex<Vitesses>>,
    pub vit_etat: Arc<Mutex<HashMap<String, EtatVit>>>,
    pub pull: Arc<Mutex<Progression>>,
    pub annuler: Arc<AtomicBool>,
    pub confirmer: Option<Evaluation>,
    pub onglet: String,
    pub deblocage: Deblocage,
    rescan_fait: bool,
}

impl Default for EtatPc {
    fn default() -> Self {
        EtatPc {
            scan: Default::default(),
            vitesses: Arc::new(Mutex::new(materiel::charger_vitesses())),
            vit_etat: Default::default(),
            pull: Default::default(),
            annuler: Default::default(),
            confirmer: None,
            onglet: "pc".into(),
            deblocage: Deblocage::default(),
            rescan_fait: true,
        }
    }
}

pub fn couleur_niveau(n: Niveau) -> Color32 {
    match n {
        Niveau::Modeste => Color32::from_rgb(222, 125, 60),
        Niveau::Correct => Color32::from_rgb(70, 140, 225),
        Niveau::Puissant => Color32::from_rgb(55, 170, 105),
        Niveau::Ultra => Color32::from_rgb(160, 95, 235),
    }
}

fn go(mo: u64) -> String {
    format!("{:.1} Go", mo as f64 / 1024.0).replace('.', ",")
}

impl App {
    pub fn pc_materiel(&self) -> Option<Materiel> {
        self.pc.scan.lock().ok().and_then(|s| s.materiel.clone())
    }

    pub fn pc_scanner(&self, ctx: &egui::Context) {
        materiel::lancer_scan(&self.pc.scan, ctx);
    }

    /// Recalcule le déblocage « Local complet » (PC Ultra + grand modèle installé + vitesse suffisante) et le publie pour le routeur.
    pub fn pc_maj_deblocage(&mut self) {
        let Some(m) = self.pc_materiel() else { return };
        let v = self.pc.vitesses.lock().map(|v| v.clone()).unwrap_or_default();
        let d = cat::evaluer_deblocage(m.niveau(), &m.installes(), &v, cat::catalogue());
        cat::definir_local_complet(d.actif);
        self.pc.deblocage = d;
        // une installation terminée : on relit les modèles installés
        let fini = self.pc.pull.lock().map(|p| p.fini).unwrap_or(false);
        if fini && !self.pc.rescan_fait {
            self.pc.rescan_fait = true;
        }
    }

    fn base_locale(&self, id: &str) -> String {
        self.reglages.urls.get(id).filter(|u| !u.trim().is_empty()).cloned().unwrap_or_else(|| if id == "lmstudio" { "http://127.0.0.1:1234/v1".into() } else { "http://127.0.0.1:11434/v1".into() })
    }

    /// Bouton « Tester la vitesse » : mesure réelle en streaming sur un modèle déjà installé.
    pub fn pc_test_vitesse(&self, ctx: &egui::Context, serveur: &str, modele: &str) {
        let (base, etat, vit, ctx, modele) = (self.base_locale(serveur), self.pc.vit_etat.clone(), self.pc.vitesses.clone(), ctx.clone(), modele.to_string());
        if let Ok(mut e) = etat.lock() {
            e.insert(modele.clone(), EtatVit::EnCours("Démarrage…".into()));
        }
        std::thread::spawn(move || {
            let (e2, c2, m2) = (etat.clone(), ctx.clone(), modele.clone());
            let rapport = move |t: &str| {
                if let Ok(mut e) = e2.lock() {
                    e.insert(m2.clone(), EtatVit::EnCours(t.to_string()));
                }
                c2.request_repaint();
            };
            match materiel::tester_vitesse(&base, &modele, &rapport) {
                Ok(v) => {
                    if let Ok(mut m) = vit.lock() {
                        m.insert(modele.clone(), v);
                        materiel::enregistrer_vitesses(&m);
                    }
                    if let Ok(mut e) = etat.lock() {
                        e.remove(&modele);
                    }
                }
                Err(m) => {
                    if let Ok(mut e) = etat.lock() {
                        e.insert(modele, EtatVit::Erreur(m));
                    }
                }
            }
            ctx.request_repaint();
        });
    }
}

// ---------------------------------------------------------------- éléments graphiques

/// Une petite animation de scan : un radar qui tourne, et la liste de ce qui est vérifié.
pub fn animation_scan(ui: &mut egui::Ui, th: &Theme, temps: f64) {
    let (r, _) = ui.allocate_exact_size(vec2(110.0, 110.0), egui::Sense::hover());
    let c = r.center();
    let p = ui.painter();
    for (k, rayon) in [18.0_f32, 34.0, 50.0].iter().enumerate() {
        p.circle_stroke(c, *rayon, Stroke::new(1.0, th.accent.gamma_multiply(0.25 + 0.1 * k as f32)));
    }
    let a = (temps * 2.6) as f32;
    // thème plat : un seul trait fixe, pas de traînée dégradée
    for i in 0..(if th.effets_lumineux { 14 } else { 1 }) {
        let ai = a - i as f32 * 0.09;
        let f = 1.0 - i as f32 / 14.0;
        p.line_segment([c, c + vec2(ai.cos(), ai.sin()) * 50.0], Stroke::new(2.0, th.accent.gamma_multiply(0.55 * f)));
    }
    p.circle_filled(c, 3.5, th.accent);
    let etapes = ["Processeur", "Mémoire", "Carte graphique", "Disque", "Ollama et LM Studio"];
    let k = ((temps * 1.6) as usize) % etapes.len();
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    ui.add_space(4.0);
    ui.label(RichText::new(format!("Vérification : {}…", etapes[k])).color(th.faible));
}

fn badge_niveau(ui: &mut egui::Ui, n: Niveau, taille: f32) {
    let c = couleur_niveau(n);
    egui::Frame::new().fill(c).corner_radius(12).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
        ui.label(RichText::new(n.libelle().to_uppercase()).strong().size(taille).color(Color32::WHITE));
    });
}

fn jauge(ui: &mut egui::Ui, th: &Theme, niveau: Niveau) {
    let l = ui.available_width().min(560.0);
    let (r, _) = ui.allocate_exact_size(vec2(l, 34.0), egui::Sense::hover());
    let p = ui.painter();
    let seg = l / 4.0;
    for (i, n) in [Niveau::Modeste, Niveau::Correct, Niveau::Puissant, Niveau::Ultra].iter().enumerate() {
        let x = r.min.x + seg * i as f32;
        let rect = egui::Rect::from_min_size(egui::pos2(x + 1.0, r.min.y), vec2(seg - 2.0, 14.0));
        let actif = n.rang() <= niveau.rang();
        p.rect_filled(rect, 5.0, if actif { couleur_niveau(*n) } else { th.bordure });
        p.text(egui::pos2(x + seg / 2.0, r.min.y + 26.0), egui::Align2::CENTER_CENTER, n.libelle(), egui::FontId::proportional(11.5), if *n == niveau { th.texte } else { th.faible });
    }
}

fn ligne_mesure(ui: &mut egui::Ui, th: &Theme, nom: &str, valeur: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{nom} :")).color(th.faible));
        ui.label(RichText::new(valeur).strong());
    });
}

// ---------------------------------------------------------------- page « Mon PC »

pub fn page_mon_pc(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    let Some(m) = app.pc_materiel() else {
        carte(ui, th, |ui| {
            ui.horizontal(|ui| {
                let t = ctx.input(|i| i.time);
                animation_scan(ui, th, t);
            });
        });
        if !app.pc.scan.lock().map(|s| s.en_cours).unwrap_or(false) {
            app.pc_scanner(ctx);
        }
        return;
    };
    carte(ui, th, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Niveau de ton PC").size(14.0).color(th.faible));
            badge_niveau(ui, m.niveau(), 15.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("↻ Vérifier à nouveau").clicked() {
                    if let Ok(mut s) = app.pc.scan.lock() {
                        s.materiel = None;
                    }
                    app.pc_scanner(ctx);
                }
            });
        });
        ui.add_space(6.0);
        jauge(ui, th, m.niveau());
        ui.add_space(4.0);
        ui.label(RichText::new(phrase_niveau(m.niveau())).color(th.faible).size(13.0));
    });
    ui.add_space(8.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("Ce que Studio a trouvé").strong());
        ui.add_space(4.0);
        ligne_mesure(ui, th, "Processeur", &format!("{} ({} cœurs, {} threads)", m.cpu, m.coeurs, m.threads));
        ligne_mesure(ui, th, "Mémoire (RAM)", &format!("{} au total, {} libres", go(m.ram_totale_mo), go(m.ram_libre_mo)));
        if m.gpus.is_empty() {
            ligne_mesure(ui, th, "Carte graphique", "aucune carte dédiée détectée (le processeur fera le calcul : lent)");
        }
        for g in &m.gpus {
            let libre = g.libre_mo.map(|l| format!(", {} libres", go(l))).unwrap_or_default();
            ligne_mesure(ui, th, "Carte graphique", &format!("{} : {} de VRAM{libre}", g.nom, go(g.vram_mo)));
        }
        ligne_mesure(ui, th, &format!("Disque ({})", m.disque_nom), &format!("{} libres (là où Ollama range ses modèles)", go(m.disque_libre_mo)));
        for (nom, s) in [("Ollama", &m.ollama), ("LM Studio", &m.lmstudio)] {
            let etat = if s.lance { format!("lancé, {} modèle(s) installé(s)", s.modeles.len()) } else if s.installe { "installé, mais pas lancé".to_string() } else { "non installé".to_string() };
            ligne_mesure(ui, th, nom, &etat);
        }
    });
    ui.add_space(8.0);
    bandeau_deblocage(app, ui, th);
    ui.add_space(8.0);
    // ---- test de vitesse
    carte(ui, th, |ui| {
        ui.label(RichText::new("Test de vitesse d'un modèle local").strong());
        ui.label(RichText::new(format!("Mesure réelle en streaming sur un modèle déjà installé (≈ 200 tokens). Il faut au moins {SEUIL_VITESSE_TOKS:.0} tokens/s, en constante, pour débloquer le mode Local complet.")).color(th.faible).size(12.5));
        ui.add_space(4.0);
        let mut a_tester: Option<(&str, String)> = None;
        let vit = app.pc.vitesses.lock().map(|v| v.clone()).unwrap_or_default();
        let etats = app.pc.vit_etat.lock().map(|e| e.clone()).unwrap_or_default();
        let mut aucun = true;
        for (serveur, liste) in [("ollama", &m.ollama.modeles), ("lmstudio", &m.lmstudio.modeles)] {
            for nom in liste.iter().filter(|n| !n.to_lowercase().contains("embed")) {
                aucun = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(nom).monospace());
                    let en_cours = matches!(etats.get(nom), Some(EtatVit::EnCours(_)));
                    if ui.add_enabled(!en_cours, egui::Button::new("Tester la vitesse").corner_radius(th.r(8))).clicked() {
                        a_tester = Some((serveur, nom.clone()));
                    }
                    match etats.get(nom) {
                        Some(EtatVit::EnCours(t)) => {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(RichText::new(t).color(th.faible).size(12.0));
                        }
                        Some(EtatVit::Erreur(e)) => {
                            ui.label(RichText::new(format!("✗ {e}")).color(th.danger).size(12.0));
                        }
                        None => {
                            if let Some(v) = vit.get(nom) {
                                let ok = v.suffisante();
                                ui.label(RichText::new(format!("{} {:.0} tokens/s (le plus lent : {:.0})", if ok { "✓" } else { "✗" }, v.toks, v.toks_min)).color(if ok { th.succes } else { th.avert }).size(12.5));
                            }
                        }
                    }
                });
            }
        }
        if aucun {
            ui.label(RichText::new(if m.ollama.lance || m.lmstudio.lance { "Aucun modèle installé : voir « Modèles recommandés »." } else { "Ollama et LM Studio ne sont pas lancés : lance l'un des deux, puis vérifie à nouveau." }).color(th.faible));
        }
        if let Some((s, n)) = a_tester {
            app.pc_test_vitesse(ctx, s, &n);
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Obtenir une clé NVIDIA gratuite (tutoriel)").clicked() {
            app.tuto.ouvrir(None);
        }
        ui.label(RichText::new("Une clé donne accès aux très gros modèles, sans rien demander à ton PC.").color(th.faible).size(12.5));
    });
}

fn phrase_niveau(n: Niveau) -> &'static str {
    match n {
        Niveau::Modeste => "Pas de carte graphique puissante (moins de 6 Go de VRAM) : de petits modèles pour discuter. Pour l'agent, une clé API reste préférable.",
        Niveau::Correct => "6 à 11 Go de VRAM : de bons petits modèles peuvent faire un agent simple.",
        Niveau::Puissant => "12 à 23 Go de VRAM : des modèles de 14 à 24 milliards de paramètres, assez bons pour l'agent.",
        Niveau::Ultra => "24 Go de VRAM et 32 Go de RAM (ou 48 Go de VRAM) : les gros modèles locaux tournent, le mode Local complet est possible.",
    }
}

/// Le bandeau « Mode Local complet débloqué », ou l'explication de ce qui manque.
pub fn bandeau_deblocage(app: &App, ui: &mut egui::Ui, th: &Theme) {
    let d = &app.pc.deblocage;
    if d.actif {
        egui::Frame::new().fill(th.succes.gamma_multiply(0.18)).stroke(Stroke::new(1.5, th.succes)).corner_radius(th.r(14)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("🔓 Mode Local complet débloqué").strong().size(16.0).color(th.succes));
            ui.label(format!("Les limites du mode Local ont sauté, comme avec une clé API (contexte long, plusieurs bots, flux sans limite d'une fois par heure). Modèle de référence : {}.", d.modele.clone().unwrap_or_default()));
        });
    } else {
        carte(ui, th, |ui| {
            ui.label(RichText::new("🔒 Mode Local limité").strong().size(15.0));
            ui.label(RichText::new("Contexte court, un seul bot à la fois, flux « Pour toi » une fois par heure. Pour débloquer le mode Local complet, il faut :").color(th.faible).size(12.5));
            ui.add_space(2.0);
            if app.pc_materiel().is_none() {
                ui.label("• La vérification du PC n'est pas terminée.");
            }
            for m in &d.manques {
                ui.horizontal_wrapped(|ui| {
                    ui.label("•");
                    ui.add(egui::Label::new(m.as_str()).wrap());
                });
            }
            ui.label(RichText::new("Avec une clé API (par exemple NVIDIA, gratuite), tout est débloqué tout de suite.").color(th.faible).size(12.5));
        });
    }
}

// ---------------------------------------------------------------- page « Modèles recommandés »

fn etoiles(n: u8) -> String {
    format!("{}{}", "★".repeat(n.min(5) as usize), "☆".repeat(5 - n.min(5) as usize))
}

fn puce(ui: &mut egui::Ui, texte: &str, c: Color32) {
    egui::Frame::new().fill(c.gamma_multiply(0.18)).stroke(Stroke::new(1.0, c.gamma_multiply(0.55))).corner_radius(8).inner_margin(egui::Margin::symmetric(6, 1)).show(ui, |ui| {
        ui.label(RichText::new(texte).size(11.0).color(c));
    });
}

fn taille_txt(e: &cat::Entree) -> String {
    if e.taille_go <= 0.0 { "taille inconnue".into() } else { format!("{:.1} Go", e.taille_go).replace('.', ",") }
}

pub fn page_recommandes(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    let Some(m) = app.pc_materiel() else {
        carte(ui, th, |ui| {
            animation_scan(ui, th, ctx.input(|i| i.time));
        });
        if !app.pc.scan.lock().map(|s| s.en_cours).unwrap_or(false) {
            app.pc_scanner(ctx);
        }
        return;
    };
    let machine = Machine::de(&m);
    let installes = m.installes();
    let classes = cat::classer(&machine, &installes);
    let mut demande: Option<Evaluation> = None;

    progression_installation(app, ui, th, ctx);

    // ---- le meilleur choix
    let meilleur = cat::meilleur_choix(&classes).cloned();
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(2.0, th.accent)).corner_radius(th.r(16)).inner_margin(egui::Margin::same(18)).shadow(if th.ombres_fortes { th.ombre_douce(16) } else { egui::Shadow::NONE }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Meilleur choix pour Jarvis sur ton PC").size(13.0).color(th.accent_txt).strong());
        match &meilleur {
            Some(b) => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&b.entree.nom).size(24.0).strong());
                    badge_niveau(ui, machine.niveau, 12.0);
                });
                ui.label(RichText::new(format!("{} · {} · {}", taille_txt(&b.entree), if b.toks > 0.0 { format!("≈ {:.0} tokens/s (estimé)", b.toks) } else { "vitesse non estimée".into() }, if b.verdict == Verdict::Agent { "fait le travail pour l'agent" } else { "juste pour discuter" })).color(th.faible));
                if !b.entree.remarque.is_empty() {
                    ui.label(RichText::new(&b.entree.remarque).size(12.5));
                }
                ui.add_space(6.0);
                actions_modele(app, ui, th, b, &m, &mut demande);
            }
            None => {
                ui.label(RichText::new("Aucun modèle local ne convient vraiment à ce PC").size(20.0).strong());
                ui.label(RichText::new("Le plus simple : une clé NVIDIA gratuite, qui donne accès à de très gros modèles hébergés chez NVIDIA.").color(th.faible));
                ui.add_space(6.0);
                if bouton_primaire(ui, th, "Obtenir une clé NVIDIA gratuite").clicked() {
                    app.tuto.ouvrir(None);
                }
            }
        }
    });
    ui.add_space(10.0);

    for (verdict, titre, replie) in [(Verdict::Agent, "✅ Fait le travail pour l'agent", false), (Verdict::Discuter, "⚠️ Juste pour discuter", false), (Verdict::TropGros, "❌ Trop gros pour ton PC", true)] {
        let liste: Vec<&Evaluation> = classes.iter().filter(|e| e.verdict == verdict).collect();
        if liste.is_empty() {
            continue;
        }
        let corps = |ui: &mut egui::Ui, app: &mut App, demande: &mut Option<Evaluation>| {
            for e in &liste {
                carte(ui, th, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&e.entree.nom).strong().size(15.0));
                        puce(ui, &taille_txt(&e.entree), th.accent_txt);
                        puce(ui, &format!("niveau {}", e.entree.niveau.to_lowercase()), couleur_niveau(Niveau::depuis(&e.entree.niveau)));
                        if e.entree.outils {
                            puce(ui, "outils natifs", th.succes);
                        }
                        if e.entree.experimental {
                            puce(ui, "expérimental", th.avert);
                        }
                        if e.entree.grand_agent {
                            puce(ui, "grand agent", th.accent2);
                        }
                        if e.installe.is_some() {
                            ui.label(RichText::new("Déjà installé ✅").color(th.succes).strong());
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("Agent {}", etoiles(e.entree.agent))).size(12.5));
                        ui.label(RichText::new(format!("· Français : {}", e.entree.francais)).color(th.faible).size(12.5));
                        if e.toks > 0.0 && e.verdict != Verdict::TropGros {
                            ui.label(RichText::new(format!("· ≈ {:.0} tokens/s (estimé)", e.toks)).color(th.faible).size(12.5));
                        }
                    });
                    ui.label(RichText::new(format!("{}{}", e.raison, if e.entree.remarque.is_empty() { String::new() } else { format!(" — {}", e.entree.remarque) })).color(th.faible).size(12.0));
                    if e.verdict != Verdict::TropGros {
                        ui.add_space(2.0);
                        actions_modele(app, ui, th, e, &m, demande);
                    }
                });
                ui.add_space(4.0);
            }
        };
        if replie {
            egui::CollapsingHeader::new(RichText::new(format!("{titre} ({})", liste.len())).strong().size(16.0)).id_salt("trop_gros").show(ui, |ui| corps(ui, app, &mut demande));
        } else {
            ui.label(RichText::new(format!("{titre} ({})", liste.len())).strong().size(16.0));
            ui.add_space(4.0);
            corps(ui, app, &mut demande);
        }
        ui.add_space(6.0);
    }
    ui.label(RichText::new("Vitesses estimées d'après la mémoire de ta carte : le test de vitesse (page Mon PC) donne la vraie mesure. Les modèles géants du cloud (Nemotron 3 Ultra, Kimi, GLM…) sont dans Modèles, avec une clé.").color(th.faible).size(12.0));
    if demande.is_some() {
        app.pc.confirmer = demande;
    }
}

/// Boutons d'une carte : installer avec Ollama (avec confirmation), ou instructions LM Studio / Bonsai.
fn actions_modele(app: &mut App, ui: &mut egui::Ui, th: &Theme, e: &Evaluation, m: &Materiel, demande: &mut Option<Evaluation>) {
    if e.installe.is_some() {
        ui.label(RichText::new("Déjà installé ✅").color(th.succes));
        return;
    }
    match e.entree.via.as_str() {
        "lmstudio" => {
            ui.label(RichText::new(format!("Dans LM Studio : onglet Découvrir, cherche « {} », puis télécharge.", e.entree.lmstudio_nom)).size(12.5));
            if ui.button("Ouvrir LM Studio").clicked() {
                match materiel::chemin_lmstudio() {
                    Some(p) => {
                        let _ = crate::outils_pc::ouvrir_cible(&p.to_string_lossy());
                    }
                    None => crate::outils_pc::ouvrir_url("https://lmstudio.ai"),
                }
            }
        }
        "bonsai" => {
            ui.label(RichText::new("Demande le fork llama.cpp de PrismML (voir IA locale > Serveurs, Bonsai). Pas d'installation automatique.").size(12.5).color(th.faible));
        }
        _ => {
            if !m.ollama.installe {
                if ui.button("Installer Ollama d'abord (ollama.com)").clicked() {
                    crate::outils_pc::ouvrir_url("https://ollama.com/download");
                }
            } else if !m.ollama.lance {
                ui.label(RichText::new("Lance Ollama, puis clique sur « Vérifier à nouveau » (page Mon PC).").color(th.avert).size(12.5));
            } else {
                let occupe = app.pc.pull.lock().map(|p| !p.tag.is_empty() && !p.fini && p.erreur.is_none()).unwrap_or(false);
                if ui.add_enabled(!occupe, egui::Button::new(RichText::new("Installer avec Ollama").strong()).corner_radius(th.r(8))).clicked() {
                    *demande = Some(e.clone());
                }
            }
        }
    }
}

fn progression_installation(app: &mut App, ui: &mut egui::Ui, th: &Theme, ctx: &egui::Context) {
    let p = app.pc.pull.lock().map(|p| p.clone()).unwrap_or_default();
    if p.tag.is_empty() {
        return;
    }
    carte(ui, th, |ui| {
        ui.label(RichText::new(format!("Installation de {}", p.tag)).strong());
        if let Some(e) = &p.erreur {
            ui.label(RichText::new(e).color(th.danger));
            if ui.button("Fermer").clicked() {
                if let Ok(mut x) = app.pc.pull.lock() {
                    *x = Progression::default();
                }
            }
        } else if p.fini {
            ui.label(RichText::new("✓ Installé.").color(th.succes));
            if ui.button("Fermer et revérifier le PC").clicked() {
                if let Ok(mut x) = app.pc.pull.lock() {
                    *x = Progression::default();
                }
                if let Ok(mut s) = app.pc.scan.lock() {
                    s.materiel = None;
                }
                app.pc_scanner(ctx);
            }
        } else {
            let (d, t) = p.octets();
            ui.add(egui::ProgressBar::new(p.fraction()).show_percentage().desired_width(ui.available_width().min(520.0)));
            ui.label(RichText::new(format!("{} — {} / {}", p.statut, go(d / 1_048_576), go(t / 1_048_576))).color(th.faible).size(12.0));
            if ui.button("Annuler").clicked() {
                app.pc.annuler.store(true, Ordering::Relaxed);
            }
        }
    });
    ui.add_space(8.0);
}

/// La boîte de confirmation : le téléchargement ne démarre que sur ce clic.
pub fn fenetre_confirmation(app: &mut App, ctx: &egui::Context) {
    let Some(e) = app.pc.confirmer.clone() else { return };
    let th = app.theme;
    let libre = app.pc_materiel().map(|m| m.disque_libre_mo).unwrap_or(0);
    let besoin_mo = (e.entree.taille_go as f64 * 1024.0) as u64;
    let assez = libre > besoin_mo + 2048;
    let mut ouvert = true;
    let mut lancer = false;
    let mut annuler = false;
    egui::Window::new(format!("Installer {} ?", e.entree.nom)).open(&mut ouvert).collapsible(false).resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.label(format!("Ollama va télécharger {} ({}).", e.entree.tag, taille_txt(&e.entree)));
        ui.label(format!("Taille du téléchargement : {}", taille_txt(&e.entree)));
        ui.label(RichText::new(format!("Espace libre sur le disque : {}", go(libre))).color(if assez { th.succes } else { th.danger }));
        if !assez {
            ui.label(RichText::new("Il n'y a pas assez de place. Libère de l'espace avant d'installer.").color(th.danger));
        }
        ui.label(RichText::new("Le téléchargement ne démarre que si tu cliques sur « Installer ». Tu peux l'annuler à tout moment.").color(th.faible).size(12.5));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(assez, egui::Button::new(RichText::new("Installer").strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10)).min_size(vec2(0.0, 30.0))).clicked() {
                lancer = true;
            }
            if ui.button("Annuler").clicked() {
                annuler = true;
            }
        });
    });
    if lancer {
        app.pc.annuler.store(false, Ordering::Relaxed);
        app.pc.rescan_fait = false;
        ollama::installer(&e.entree.tag, app.pc.pull.clone(), app.pc.annuler.clone(), ctx.clone());
        app.pc.confirmer = None;
    } else if annuler || !ouvert {
        app.pc.confirmer = None;
    }
}

// ---------------------------------------------------------------- la page IA locale (onglets)

pub fn onglets(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    let items = [("🖥 Mon PC".to_string(), "pc", None), ("⭐ Modèles recommandés".to_string(), "reco", None), ("Serveurs".to_string(), "serveurs", None)];
    if let Some(n) = segments(ui, th, &items, &app.pc.onglet) {
        app.pc.onglet = n;
    }
    ui.add_space(8.0);
}

pub fn vitesse_connue(app: &App, modele: &str) -> Option<Vitesse> {
    app.pc.vitesses.lock().ok().and_then(|v| v.get(modele).cloned())
}
