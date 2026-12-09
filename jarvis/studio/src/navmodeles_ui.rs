//! Navigateur de modèles (Réglages > Modèles) et fenêtre de choix du modèle de l'en-tête du chat.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke};

use crate::app::{App, segments};
use crate::fournisseurs;
use crate::navmodeles::{self, EtatTest, Filtres, InfoModele};
use crate::reglages_pages::{bouton_primaire, carte};
use crate::themes::Theme;

#[derive(Clone, Default)]
pub struct Liste {
    pub modeles: Vec<InfoModele>,
    pub chargement: bool,
    pub erreur: Option<String>,
}

pub type Listes = Arc<Mutex<HashMap<String, Liste>>>;

pub struct EtatNav {
    pub listes: Listes,
    pub tests: Arc<Mutex<HashMap<String, EtatTest>>>,
    pub fournisseur: String,
    pub recherche: String,
    pub filtres: Filtres,
    auto_fait: bool,
    pub selecteur: bool,
    sel_recherche: String,
    sel_tentes: HashSet<String>,
}

impl Default for EtatNav {
    fn default() -> Self {
        let mut m = HashMap::new();
        for d in fournisseurs::catalogue() {
            if let Some(l) = navmodeles::en_cache(d.id) {
                m.insert(d.id.to_string(), Liste { modeles: l, ..Default::default() });
            }
        }
        EtatNav {
            listes: Arc::new(Mutex::new(m)),
            tests: Default::default(),
            fournisseur: String::new(),
            recherche: String::new(),
            filtres: Filtres::default(),
            auto_fait: false,
            selecteur: false,
            sel_recherche: String::new(),
            sel_tentes: HashSet::new(),
        }
    }
}

fn cle_fav(fid: &str, id: &str) -> String {
    format!("{fid}|{id}")
}

/// « 131072 » -> « 128K », « 1048576 » -> « 1M ».
pub fn contexte_court(n: u64) -> String {
    if n == 0 {
        String::new()
    } else if n >= 1_000_000 {
        format!("{}M", (n as f64 / 1_048_576.0).round().max(1.0))
    } else {
        format!("{}K", (n as f64 / 1024.0).round().max(1.0))
    }
}

fn prix_court(i: &InfoModele) -> String {
    match (i.prix_entree, i.prix_sortie) {
        (Some(a), Some(b)) if i.gratuit && a == 0.0 && b == 0.0 => "gratuit".into(),
        (Some(a), Some(b)) => format!("${} / ${}", nb(a), nb(b)),
        _ => String::new(),
    }
}

fn nb(x: f64) -> String {
    if x >= 100.0 { format!("{x:.0}") } else if x >= 1.0 { format!("{x:.2}").trim_end_matches('0').trim_end_matches('.').to_string() } else { format!("{x:.3}").trim_end_matches('0').trim_end_matches('.').to_string() }
}

fn puce(ui: &mut egui::Ui, texte: &str, c: Color32) {
    egui::Frame::new().fill(c.gamma_multiply(0.18)).stroke(Stroke::new(1.0, c.gamma_multiply(0.55))).corner_radius(8).inner_margin(egui::Margin::symmetric(6, 1)).show(ui, |ui| {
        ui.label(RichText::new(texte).size(11.0).color(c));
    });
}

fn badges(ui: &mut egui::Ui, th: &Theme, i: &InfoModele, recommande: bool, defaut: bool) {
    if defaut {
        puce(ui, "Par défaut", th.accent_txt);
    }
    if recommande {
        puce(ui, "⭐ Recommandé pour l'agent", th.avert);
    }
    if !i.chat {
        puce(ui, "Embedding / autre", th.faible);
    }
    if i.raisonnement {
        puce(ui, "Raisonnement", th.accent2);
    }
    if i.code {
        puce(ui, "Code", th.accent_txt);
    }
    if i.vision {
        puce(ui, "Vision", th.succes);
    }
    if i.outils {
        puce(ui, "Outils", th.accent_txt);
    }
    if i.gratuit {
        puce(ui, "Gratuit", th.succes);
    }
}

enum Action {
    Fav(String),
    Tester(String),
    Defaut(String),
    Utiliser(String),
}

fn puce_filtre(ui: &mut egui::Ui, th: &Theme, texte: &str, actif: &mut bool) {
    let r = ui.add(
        egui::Button::new(RichText::new(texte).size(12.5).color(if *actif { th.texte_sur_accent } else { th.texte }))
            .fill(if *actif { th.accent } else { th.carte })
            .stroke(Stroke::new(1.0, if *actif { th.accent } else { th.bordure }))
            .corner_radius(th.r(14))
            .min_size(egui::vec2(0.0, 24.0)),
    );
    if r.clicked() {
        *actif = !*actif;
    }
}

// ---------------------------------------------------------------- logique

impl App {
    /// Récupère la liste COMPLÈTE d'un fournisseur (hors de l'interface), met en cache, et alimente aussi l'ancienne liste de noms.
    pub fn nav_charger(&self, ctx: &egui::Context, id: &str) {
        let Some(f) = self.fournisseurs().into_iter().find(|f| f.id() == id) else { return };
        let (listes, anciens, ctx, id) = (self.nav.listes.clone(), self.modeles.clone(), ctx.clone(), id.to_string());
        if let Ok(mut l) = listes.lock() {
            l.entry(id.clone()).or_default().chargement = true;
        }
        std::thread::spawn(move || {
            let r = f.modeles_riches();
            if let Ok(mut l) = listes.lock() {
                let e = l.entry(id.clone()).or_default();
                e.chargement = false;
                match r {
                    Ok(m) => {
                        e.erreur = None;
                        if let Ok(mut a) = anciens.lock() {
                            a.insert(id.clone(), m.iter().filter(|x| x.chat).map(|x| x.id.clone()).collect());
                        }
                        e.modeles = m;
                    }
                    Err(m) => e.erreur = Some(m),
                }
            }
            ctx.request_repaint();
        });
    }

    pub fn nav_tester(&self, ctx: &egui::Context, fid: &str, modele: &str) {
        let Some(f) = self.fournisseurs().into_iter().find(|f| f.id() == fid) else { return };
        let (tests, ctx, cle, modele) = (self.nav.tests.clone(), ctx.clone(), cle_fav(fid, modele), modele.to_string());
        if let Ok(mut t) = tests.lock() {
            t.insert(cle.clone(), EtatTest::EnCours);
        }
        std::thread::spawn(move || {
            let r = navmodeles::tester(f.as_ref(), &modele);
            if let Ok(mut t) = tests.lock() {
                t.insert(cle, r);
            }
            ctx.request_repaint();
        });
    }

    pub fn definir_modele(&mut self, fid: &str, modele: &str) {
        if fid == fournisseurs::ID_PERSO {
            self.reglages.perso.modele = modele.to_string();
        } else {
            self.reglages.modeles.insert(fid.to_string(), modele.to_string());
        }
        self.sauver_reglages();
    }

    fn basculer_favori(&mut self, fid: &str, id: &str) {
        let c = cle_fav(fid, id);
        if let Some(p) = self.reglages.favoris.iter().position(|x| *x == c) {
            self.reglages.favoris.remove(p);
        } else {
            self.reglages.favoris.push(c);
        }
        self.sauver_reglages();
    }

    /// Les fournisseurs montrés : ceux qui ont une clé, NVIDIA (liste publique tentée sans clé), Ollama et LM Studio.
    fn nav_visibles(&self) -> Vec<(String, String, bool)> {
        self.fournisseurs().iter().filter(|f| f.a_une_cle() || matches!(f.id(), "nvidia" | "ollama" | "lmstudio")).map(|f| (f.id().to_string(), f.nom().to_string(), f.local())).collect()
    }

    /// Le texte du bouton de l'en-tête du chat.
    pub fn libelle_modele_courant(&self) -> String {
        if self.reglages.mode == "auto" {
            return "Auto · meilleur disponible".into();
        }
        let fs = self.fournisseurs();
        let Some(f) = fs.iter().find(|f| f.id() == self.reglages.mode) else { return self.reglages.mode.clone() };
        let m = f.modele_defaut();
        format!("{} · {}", f.nom(), if m.is_empty() { "automatique".to_string() } else { modeles_court(&m) })
    }
}

fn modeles_court(m: &str) -> String {
    let c = m.rsplit('/').next().unwrap_or(m);
    if c.chars().count() > 30 { c.chars().take(29).collect::<String>() + "…" } else { c.to_string() }
}

fn liste_de(app: &App, fid: &str) -> Liste {
    app.nav.listes.lock().ok().and_then(|l| l.get(fid).cloned()).unwrap_or_default()
}

// ---------------------------------------------------------------- la page « Modèles »

const HAUTEUR_LIGNE: f32 = 50.0;

pub fn page(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    let visibles = app.nav_visibles();
    if visibles.is_empty() {
        return;
    }
    if !app.nav.auto_fait {
        app.nav.auto_fait = true;
        let fs = app.fournisseurs();
        for f in fs.iter().filter(|f| f.a_une_cle() || f.local()) {
            let vide = liste_de(app, f.id()).modeles.is_empty();
            if vide {
                app.nav_charger(ctx, f.id());
            }
        }
    }
    if !visibles.iter().any(|v| v.0 == app.nav.fournisseur) {
        app.nav.fournisseur = visibles[0].0.clone();
    }
    let fid = app.nav.fournisseur.clone();
    let (nom_f, local_f) = visibles.iter().find(|v| v.0 == fid).map(|v| (v.1.clone(), v.2)).unwrap_or_default();
    let liste = liste_de(app, &fid);
    let fs = app.fournisseurs();
    let courant = fs.iter().find(|f| f.id() == fid).map(|f| f.modele_defaut()).unwrap_or_default();
    let a_cle = fs.iter().find(|f| f.id() == fid).is_some_and(|f| f.a_une_cle());

    ui.add_space(14.0);
    ui.label(RichText::new("Navigateur de modèles").size(20.0).strong());
    ui.label(RichText::new("Tous les modèles que chaque fournisseur propose vraiment, avec recherche, filtres et test.").color(th.faible).size(13.0));
    ui.add_space(8.0);

    let items: Vec<(String, &str, Option<String>)> = visibles
        .iter()
        .map(|v| {
            let n = liste_de(app, &v.0).modeles.iter().filter(|m| m.chat).count();
            (if n > 0 { format!("{} ({n})", v.1) } else { v.1.clone() }, v.0.as_str(), None)
        })
        .collect();
    if let Some(n) = segments(ui, th, &items, &fid) {
        app.nav.fournisseur = n;
        return;
    }
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.nav.recherche).hint_text("🔍 Rechercher un modèle, un éditeur…").desired_width(320.0).margin(egui::Margin::symmetric(8, 6)));
        if ui.button("↻ Actualiser").on_hover_text("Redemande la liste à ce fournisseur").clicked() {
            app.nav_charger(ctx, &fid);
        }
        let n_total = liste.modeles.iter().filter(|m| m.chat).count();
        let filtres = app.nav.filtres;
        let n_aff = liste.modeles.iter().filter(|m| navmodeles::passe(m, &filtres, &app.nav.recherche)).count();
        let t = if n_aff == n_total || (filtres.autres && n_aff == liste.modeles.len()) { format!("{n_aff} modèles") } else { format!("{n_aff} sur {n_total} modèles") };
        ui.label(RichText::new(t).strong());
        if liste.chargement {
            ui.add(egui::Spinner::new().size(14.0));
        }
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        let f = &mut app.nav.filtres;
        puce_filtre(ui, th, "Chat", &mut f.chat);
        puce_filtre(ui, th, "Raisonnement", &mut f.raisonnement);
        puce_filtre(ui, th, "Code", &mut f.code);
        puce_filtre(ui, th, "Vision", &mut f.vision);
        puce_filtre(ui, th, "Outils", &mut f.outils);
        puce_filtre(ui, th, "Gratuit", &mut f.gratuit);
        puce_filtre(ui, th, "Afficher embeddings et rerankers", &mut f.autres);
    });
    ui.add_space(6.0);

    if let Some(e) = &liste.erreur {
        carte(ui, th, |ui| {
            ui.label(RichText::new(format!("Impossible de charger la liste de {nom_f} : {e}")).color(th.danger));
            if fid == "nvidia" {
                ui.label(RichText::new("La liste de NVIDIA est parfois publique, parfois réservée aux clés valides.").color(th.faible).size(12.5));
                if ui.button("Obtenir une clé NVIDIA gratuite (tutoriel)").clicked() {
                    app.tuto.ouvrir(None);
                }
            }
            if local_f {
                ui.label(RichText::new("Le serveur local n'est pas lancé, ou il n'a aucun modèle chargé.").color(th.faible).size(12.5));
            }
        });
        ui.add_space(6.0);
    }
    if liste.modeles.is_empty() {
        if liste.erreur.is_none() && !liste.chargement {
            carte(ui, th, |ui| {
                ui.label(if fid == "nvidia" && !a_cle {
                    "Pas encore de liste. Studio essaie d'abord la liste publique de NVIDIA, sans clé."
                } else {
                    "Pas encore de liste : clique sur « Actualiser »."
                });
                if bouton_primaire(ui, th, "Charger la liste").clicked() {
                    app.nav_charger(ctx, &fid);
                }
            });
        }
        return;
    }
    if fid == "nvidia" && !a_cle {
        ui.label(RichText::new("Liste affichée sans clé valide : pour discuter avec ces modèles, ajoute une clé NVIDIA gratuite.").color(th.avert).size(12.5));
        if ui.link("Voir le tutoriel pour obtenir la clé").clicked() {
            app.tuto.ouvrir(None);
        }
        ui.add_space(4.0);
    }

    let mut action: Option<Action> = None;
    let recs = navmodeles::recommandes(&fid, &liste.modeles);

    // ---- les plus puissants pour l'agent (cloud seulement)
    if !local_f && !recs.is_empty() && app.nav.recherche.trim().is_empty() {
        ui.label(RichText::new("⭐ Les plus puissants pour l'agent").size(16.0).strong());
        ui.label(RichText::new("Choisis parmi les modèles réellement disponibles chez ce fournisseur, classés du plus au moins puissant.").color(th.faible).size(12.0));
        ui.add_space(4.0);
        let largeur_carte = ((ui.available_width().min(860.0) - 40.0) / 3.0).floor().max(200.0);
        let numerotes: Vec<(usize, usize)> = recs.iter().cloned().enumerate().collect();
        for fila in numerotes.chunks(3) {
        ui.horizontal_top(|ui| {
            for (rang, i) in fila.iter().map(|(r, i)| (*r, i)) {
                let m = &liste.modeles[*i];
                egui::Frame::new().fill(th.carte).stroke(Stroke::new(if rang == 0 { 2.0 } else { 1.0 }, if rang == 0 { th.accent } else { th.bordure })).corner_radius(th.r(14)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                    ui.set_width(largeur_carte - 24.0);
                    ui.set_min_height(128.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(modeles_court(&m.nom)).strong().size(15.0));
                            if let Some(t) = navmodeles::taille_params(&m.id) {
                                puce(ui, &t, th.accent_txt);
                            }
                        });
                        ui.label(RichText::new(&m.editeur).color(th.faible).size(11.5));
                        ui.horizontal_wrapped(|ui| {
                            if m.raisonnement {
                                puce(ui, "Raisonnement", th.accent2);
                            }
                            if m.outils {
                                puce(ui, "Outils", th.accent_txt);
                            }
                            if m.vision {
                                puce(ui, "Vision", th.succes);
                            }
                            if m.code {
                                puce(ui, "Code", th.accent_txt);
                            }
                        });
                        puce(ui, &format!("☁️ tourne sur les serveurs {nom_f}"), th.succes);
                        ui.add_space(2.0);
                        let actuel = m.id == courant;
                        if ui.add_enabled(!actuel, egui::Button::new(RichText::new(if actuel { "✓ Utilisé" } else { "Utiliser pour l'agent" }).strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10))).clicked() {
                            action = Some(Action::Utiliser(m.id.clone()));
                        }
                    });
                });
            }
        });
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Tous les modèles").size(16.0).strong());
        ui.add_space(2.0);
    }

    // ---- la liste complète
    let filtres = app.nav.filtres;
    let affiches: Vec<usize> = liste.modeles.iter().enumerate().filter(|(_, m)| navmodeles::passe(m, &filtres, &app.nav.recherche)).map(|(i, _)| i).collect();
    // favoris en haut
    let favs = app.reglages.favoris.clone();
    let mut ordre = affiches.clone();
    ordre.sort_by_key(|i| !favs.contains(&cle_fav(&fid, &liste.modeles[*i].id)));
    let tests = app.nav.tests.lock().map(|t| t.clone()).unwrap_or_default();
    if ordre.is_empty() {
        ui.label(RichText::new("Aucun modèle ne correspond à la recherche et aux filtres.").color(th.faible));
    }
    egui::ScrollArea::vertical().id_salt("nav_liste").max_height(460.0).auto_shrink([false, false]).show_rows(ui, HAUTEUR_LIGNE, ordre.len(), |ui, plage| {
        for k in plage {
            let m = &liste.modeles[ordre[k]];
            let fav = favs.contains(&cle_fav(&fid, &m.id));
            let est_defaut = m.id == courant;
            let rec = recs.iter().any(|i| liste.modeles[*i].id == m.id);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), HAUTEUR_LIGNE - 4.0), Layout::left_to_right(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new(if fav { "★" } else { "☆" }).size(17.0).color(if fav { th.avert } else { th.faible })).frame(false)).on_hover_text("Favori").clicked() {
                    action = Some(Action::Fav(m.id.clone()));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(modeles_court(&m.nom)).strong());
                        if !m.editeur.is_empty() {
                            ui.label(RichText::new(&m.editeur).color(th.faible).size(11.5));
                        }
                        if let Some(t) = navmodeles::taille_params(&m.id) {
                            ui.label(RichText::new(t).color(th.faible).size(11.5));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        badges(ui, th, m, rec, est_defaut);
                        if !m.detail.is_empty() {
                            ui.label(RichText::new(&m.detail).color(th.faible).size(11.5));
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if m.chat && ui.add_enabled(!est_defaut, egui::Button::new("Définir par défaut").corner_radius(th.r(8))).clicked() {
                        action = Some(Action::Defaut(m.id.clone()));
                    }
                    if m.chat && ui.add(egui::Button::new("Tester").corner_radius(th.r(8))).on_hover_text("Envoie « Bonjour » et mesure la latence").clicked() {
                        action = Some(Action::Tester(m.id.clone()));
                    }
                    match tests.get(&cle_fav(&fid, &m.id)) {
                        Some(EtatTest::EnCours) => {
                            ui.add(egui::Spinner::new().size(14.0));
                        }
                        Some(EtatTest::Ok { ms_total, ms_premier, extrait }) => {
                            ui.label(RichText::new(format!("✓ {ms_premier} ms · {ms_total} ms")).color(th.succes).size(12.0)).on_hover_text(format!("Réponse : {extrait}"));
                        }
                        Some(EtatTest::Ko(e)) => {
                            ui.label(RichText::new("✗ échec").color(th.danger).size(12.0)).on_hover_text(e.as_str());
                        }
                        None => {
                            let c = contexte_court(m.contexte);
                            let p = prix_court(m);
                            let t = [c, p].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                            ui.label(RichText::new(t).color(th.faible).size(11.5)).on_hover_text("Contexte · prix ($ par million de tokens, entrée / sortie)");
                        }
                    }
                });
            });
        }
    });

    match action {
        Some(Action::Fav(id)) => app.basculer_favori(&fid, &id),
        Some(Action::Tester(id)) => app.nav_tester(ctx, &fid, &id),
        Some(Action::Defaut(id)) => app.definir_modele(&fid, &id),
        Some(Action::Utiliser(id)) => {
            app.definir_modele(&fid, &id);
            app.reglages.mode = fid.clone();
            app.sauver_reglages();
        }
        None => {}
    }
}

// ---------------------------------------------------------------- la fenêtre de l'en-tête du chat

/// Le bouton de l'en-tête : ouvre la fenêtre de choix.
pub fn bouton_en_tete(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    let t = app.libelle_modele_courant();
    let r = ui.add(egui::Button::new(RichText::new(format!("{t}  ▾")).size(13.0)).fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(10)).min_size(egui::vec2(0.0, 28.0)));
    if r.clicked() {
        app.nav.selecteur = !app.nav.selecteur;
        app.nav.sel_recherche.clear();
    }
}

pub fn fenetre_selecteur(app: &mut App, ctx: &egui::Context) {
    if !app.nav.selecteur {
        return;
    }
    let th = app.theme;
    let fs = app.fournisseurs();
    // charge ce qui manque (une seule tentative par fournisseur et par session)
    for f in fs.iter().filter(|f| f.a_une_cle() || f.local()) {
        if app.nav.sel_tentes.insert(f.id().to_string()) && liste_de(app, f.id()).modeles.is_empty() {
            app.nav_charger(ctx, f.id());
        }
    }
    let mut ouvert = true;
    let mut choix: Option<(String, String)> = None;
    let mut auto = false;
    let mut fermer = false;
    egui::Window::new("Choisir un modèle").open(&mut ouvert).collapsible(false).resizable(true).default_size([540.0, 560.0]).default_pos([ctx.content_rect().center().x - 270.0, 70.0]).show(ctx, |ui| {
        ui.add(egui::TextEdit::singleline(&mut app.nav.sel_recherche).hint_text("🔍 Rechercher un modèle…").desired_width(f32::INFINITY).margin(egui::Margin::symmetric(8, 6)));
        ui.add_space(6.0);
        let recherche = app.nav.sel_recherche.clone();
        let f0 = Filtres::default();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if ui.selectable_label(app.reglages.mode == "auto", "✨ Auto (meilleur disponible)").clicked() {
                auto = true;
            }
            // favoris
            let favs: Vec<(String, String)> = app.reglages.favoris.iter().filter_map(|c| c.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).filter(|(_, m)| recherche.trim().is_empty() || m.to_lowercase().contains(&recherche.trim().to_lowercase())).collect();
            if !favs.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("★ FAVORIS").size(11.0).color(th.faible));
                for (fid, m) in &favs {
                    let nom_f = fs.iter().find(|f| f.id() == fid).map(|f| f.nom().to_string()).unwrap_or_else(|| fid.clone());
                    if ui.selectable_label(false, format!("★ {}  ·  {nom_f}", modeles_court(m))).clicked() {
                        choix = Some((fid.clone(), m.clone()));
                    }
                }
            }
            for f in fs.iter().filter(|f| f.a_une_cle() || f.local() || f.id() == "nvidia") {
                let l = liste_de(app, f.id());
                let courant = f.modele_defaut();
                let recs = navmodeles::recommandes(f.id(), &l.modeles);
                let mut lignes: Vec<&InfoModele> = l.modeles.iter().filter(|m| navmodeles::passe(m, &f0, &recherche)).collect();
                if lignes.is_empty() && !recherche.trim().is_empty() {
                    continue;
                }
                lignes.sort_by_key(|m| !recs.iter().any(|i| l.modeles[*i].id == m.id));
                let titre = format!("{}  ({})", f.nom(), lignes.len());
                egui::CollapsingHeader::new(RichText::new(titre).strong()).id_salt(("sel", f.id())).default_open(app.reglages.mode == f.id() || !recherche.trim().is_empty()).show(ui, |ui| {
                    if lignes.is_empty() {
                        ui.label(RichText::new(if l.chargement { "Chargement…" } else { "Aucun modèle chargé (voir Réglages > Modèles)" }).color(th.faible));
                    }
                    let max = if recherche.trim().is_empty() { 60 } else { 200 };
                    for m in lignes.iter().take(max) {
                        let rec = recs.iter().any(|i| l.modeles[*i].id == m.id);
                        let t = format!("{}{}", if rec { "⭐ " } else { "" }, modeles_court(&m.nom));
                        if ui.selectable_label(m.id == courant && app.reglages.mode == f.id(), t).on_hover_text(&m.id).clicked() {
                            choix = Some((f.id().to_string(), m.id.clone()));
                        }
                    }
                    if lignes.len() > max {
                        ui.label(RichText::new(format!("… et {} autres : affine la recherche", lignes.len() - max)).color(th.faible).size(12.0));
                    }
                });
            }
        });
    });
    if auto {
        app.reglages.mode = "auto".into();
        app.sauver_reglages();
        fermer = true;
    }
    if let Some((fid, m)) = choix {
        app.definir_modele(&fid, &m);
        app.reglages.mode = fid;
        app.sauver_reglages();
        fermer = true;
    }
    if fermer || !ouvert {
        app.nav.selecteur = false;
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_courts() {
        assert_eq!(contexte_court(131072), "128K");
        assert_eq!(contexte_court(1048576), "1M");
        assert_eq!(contexte_court(0), "");
        assert_eq!(nb(3.0), "3");
        assert_eq!(nb(0.15), "0.15");
    }
}
