//! Les réglages en pleine page : colonne de rubriques à gauche, page à droite (Échap = retour).

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke};

use crate::app::{self, App, TestEtat, Vue, abreger, ligne_nav_fond, segments, voyant};
use crate::automatisations::{self, Automatisation, Frequence};
use crate::autorisations::{self, ModePermission};
use crate::cles;
use crate::fournisseurs::{self, ID_BONSAI};
use crate::reflexion;
use crate::stockage;
use crate::themes::{self, Theme};

#[derive(PartialEq, Clone, Copy, Default)]
pub enum Rubrique {
    #[default]
    Jarvis,
    Fournisseurs,
    Automatisations,
    Utilisation,
    Configuration,
    Agents,
    Seances,
    Modeles,
    IaLocale,
    Voix,
    Autorisations,
    BacASable,
    Themes,
    Raccourcis,
    APropos,
}

pub(crate) const GROUPES: [(&str, &[(Rubrique, &str, &str)]); 4] = [
    (
        "CONNEXION",
        &[
            (Rubrique::Jarvis, "Jarvis", "J"),
            (Rubrique::Fournisseurs, "Fournisseurs", "☁"),
            (Rubrique::Automatisations, "Automatisations", "⏱"),
            (Rubrique::Utilisation, "Utilisation", "▤"),
            (Rubrique::Configuration, "Configuration", "⚙"),
        ],
    ),
    (
        "AGENTS ET OUTILS",
        &[
            (Rubrique::Agents, "Agents", "☺"),
            (Rubrique::Seances, "Séances", "☰"),
            (Rubrique::Modeles, "Modèles et réflexion", "✦"),
            (Rubrique::IaLocale, "IA locale", "▣"),
        ],
    ),
    (
        "CET ORDINATEUR",
        &[(Rubrique::Voix, "Voix et audio", "♪"), (Rubrique::Autorisations, "Autorisations", "⛨"), (Rubrique::BacASable, "Bac à sable", "▢")],
    ),
    ("SYSTÈME", &[(Rubrique::Themes, "Thèmes", "◐"), (Rubrique::Raccourcis, "Raccourcis", "⌨"), (Rubrique::APropos, "À propos", "i")]),
];

#[derive(Default)]
pub struct EtatReglages {
    pub rubrique: Rubrique,
    auto_ouverte: Option<u64>,
    formulaire: Option<(Automatisation, bool)>, // (brouillon, existe déjà)
    voir_executions: bool,
    instructions: Option<String>,
    contexte_perso: Option<String>,
    sandbox_saisie: String,
    wizard_fournisseur: usize,
    wizard_cle: String,
    wizard_infos: Vec<(String, bool)>,
}

// ---------------------------------------------------------------- éléments communs

pub(crate) fn titre_page(ui: &mut egui::Ui, th: &Theme, titre: &str, sous: &str) {
    ui.add_space(18.0);
    let t = RichText::new(titre).size(28.0).strong();
    ui.label(if th.serif { t.family(egui::FontFamily::Name("serif".into())) } else { t });
    ui.label(RichText::new(sous).color(th.faible).size(14.0));
    ui.add_space(14.0);
}

pub(crate) fn carte<R>(ui: &mut egui::Ui, th: &Theme, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(th.carte)
        .stroke(Stroke::new(1.0, th.bordure))
        .corner_radius(th.r(14))
        .shadow(if th.ombres_fortes { th.ombre_douce(14) } else { egui::Shadow::NONE })
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui)
        })
        .inner
}

pub(crate) fn bouton_primaire(ui: &mut egui::Ui, th: &Theme, t: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(t).strong().color(th.texte_sur_accent)).fill(th.accent).corner_radius(th.r(10)).min_size(egui::vec2(0.0, 32.0)))
}

fn stat(ui: &mut egui::Ui, th: &Theme, largeur: f32, nom: &str, valeur: &str, couleur: Color32) {
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(12)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        ui.set_width(largeur - 26.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(nom).color(th.faible).size(12.5));
            ui.label(RichText::new(valeur).size(22.0).strong().color(couleur));
        });
    });
}

fn icone(ui: &mut egui::Ui, couleur: Color32, texte_sur: Color32, symbole: &str, taille: f32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(taille, taille), egui::Sense::hover());
    ui.painter().rect_filled(r, taille * 0.28, couleur);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, symbole, egui::FontId::proportional(taille * 0.58), texte_sur);
}

fn couleur_rubrique(th: &Theme, i: usize) -> Color32 {
    [th.accent, th.succes, th.avert, th.accent2, th.danger][i % 5]
}

// ---------------------------------------------------------------- la page

pub fn afficher(app: &mut App, root: &mut egui::Ui, ctx: &egui::Context) {
    let th = app.theme;
    egui::Panel::left("reglages_nav")
        .resizable(false)
        .exact_size(260.0)
        .frame(egui::Frame::new().fill(th.panneau).stroke(Stroke::new(1.0, th.bordure)).inner_margin(egui::Margin::symmetric(12, 10)))
        .show(root, |ui| {
            if ui.add(egui::Button::new(RichText::new("←  Retour à l'application   [Échap]").size(13.0).color(th.secondaire)).frame(false)).clicked() {
                app.vue = Vue::Chat;
            }
            ui.add_space(10.0);
            ui.label(RichText::new("Paramètres").size(22.0).strong());
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(ui.available_height() - 80.0).auto_shrink([false, false]).show(ui, |ui| {
                let mut k = 0;
                for (groupe, items) in GROUPES {
                    ui.add_space(8.0);
                    ui.label(RichText::new(groupe).size(11.0).color(th.faible));
                    for (rub, nom, sym) in items.iter() {
                        let actif = app.etat_reglages.rubrique == *rub;
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
                        ligne_nav_fond(ui, &th, rect, actif, resp.hovered());
                        let ic = egui::Rect::from_min_size(rect.left_top() + egui::vec2(8.0, 6.0), egui::vec2(22.0, 22.0));
                        ui.painter().rect_filled(ic, 6.0, couleur_rubrique(&th, k));
                        ui.painter().text(ic.center(), egui::Align2::CENTER_CENTER, *sym, egui::FontId::proportional(13.0), th.fond);
                        ui.painter().text(rect.left_center() + egui::vec2(42.0, 0.0), egui::Align2::LEFT_CENTER, *nom, egui::FontId::proportional(14.0), if actif { th.texte } else { th.secondaire });
                        if resp.clicked() {
                            app.etat_reglages.rubrique = *rub;
                        }
                        k += 1;
                    }
                }
            });
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    icone(ui, th.accent, th.texte_sur_accent, "P", 30.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Propriétaire").strong().size(13.0));
                        ui.label(RichText::new("Jarvis Studio").color(th.faible).size(11.5));
                    });
                });
                ui.separator();
            });
        });
    egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(36, 0))).show(root, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(860.0);
            match app.etat_reglages.rubrique {
                Rubrique::Jarvis => page_jarvis(app, ui, &th),
                Rubrique::Fournisseurs => page_fournisseurs(app, ui, ctx, &th),
                Rubrique::Automatisations => page_automatisations(app, ui, ctx, &th),
                Rubrique::Utilisation => page_utilisation(app, ui, &th),
                Rubrique::Configuration => page_configuration(app, ui, &th),
                Rubrique::Agents => page_agents(app, ui, &th),
                Rubrique::Seances => page_seances(app, ui, &th),
                Rubrique::Modeles => page_modeles(app, ui, ctx, &th),
                Rubrique::IaLocale => page_ia_locale(app, ui, ctx, &th),
                Rubrique::Voix => page_vide(ui, &th, "Voix et audio", "Micro et lecture vocale : bientôt disponible dans Studio. Jarvis gère déjà sa voix de son côté."),
                Rubrique::Autorisations => page_autorisations(app, ui, &th),
                Rubrique::BacASable => page_bac(app, ui, &th),
                Rubrique::Themes => page_themes(app, ui, ctx, &th),
                Rubrique::Raccourcis => page_raccourcis(ui, &th),
                Rubrique::APropos => page_a_propos(ui, &th),
            }
            ui.add_space(30.0);
        });
    });
}

fn page_vide(ui: &mut egui::Ui, th: &Theme, titre: &str, texte: &str) {
    titre_page(ui, th, titre, "Bientôt");
    carte(ui, th, |ui| {
        ui.label(texte);
    });
}

// ---------------------------------------------------------------- Jarvis

fn page_jarvis(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Jarvis", "La connexion entre Studio et l'application Jarvis, sur cet ordinateur.");
    let etat = app.pont.etat();
    carte(ui, th, |ui| {
        ui.horizontal(|ui| {
            voyant(ui, if etat.connecte { th.succes } else { th.danger });
            ui.label(RichText::new(if etat.connecte { "Jarvis est connecté" } else { "Jarvis n'est pas joignable" }).strong().size(16.0));
        });
        if etat.connecte {
            ui.label(RichText::new(format!("État annoncé : {}", if etat.etat.is_empty() { "inconnu" } else { &etat.etat })).color(th.faible));
        } else {
            ui.label(RichText::new(&etat.raison).color(th.faible));
            ui.label(RichText::new("Lance Jarvis : Studio se reconnecte tout seul (toutes les 5 secondes). En attendant, le mode secours répond.").color(th.faible));
        }
        ui.add_space(8.0);
        if bouton_primaire(ui, th, "Vérifier maintenant").clicked() {
            app.pont.rafraichir();
        }
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("Outils de Jarvis disponibles pour l'agent").strong());
        for o in crate::pont_jarvis::OUTILS.iter() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(o.nom).monospace().size(12.5));
                ui.label(RichText::new(o.niveau.libelle()).color(th.faible).size(12.0));
                ui.add(egui::Label::new(RichText::new(o.aide).color(th.faible).size(12.0)).wrap());
            });
        }
    });
}

// ---------------------------------------------------------------- Fournisseurs

fn page_fournisseurs(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    titre_page(ui, th, "Fournisseurs", "Une carte par service d'IA. Les clés sont chiffrées sur cet ordinateur et jamais affichées en clair.");
    let defs = fournisseurs::catalogue();
    let mut a_sauver = false;
    for d in defs {
        if d.retire {
            carte(ui, th, |ui| {
                ui.label(RichText::new(d.nom).strong().size(16.0).color(th.faible));
                ui.label(RichText::new("Retiré par GitHub (juillet 2026)").color(th.avert));
            });
            ui.add_space(8.0);
            continue;
        }
        let source = app.coffre.cle(d.id).map(|(_, s)| s);
        let masque = app.coffre.cle(d.id).map(|(c, _)| cles::masquer(&c));
        let test = app.tests.lock().ok().and_then(|t| t.get(d.id).cloned());
        let configure = !d.cle_requise || source.is_some();
        carte(ui, th, |ui| {
            ui.horizontal(|ui| {
                let (couleur, tip) = match &test {
                    Some(TestEtat::Ok(m)) => (th.succes, m.clone()),
                    Some(TestEtat::Ko(m)) => (th.danger, m.clone()),
                    Some(TestEtat::EnCours) => (th.avert, "Test en cours…".to_string()),
                    None => (if configure { th.avert } else { th.faible }, if configure { "Configuré, pas encore testé".to_string() } else { "Non configuré".to_string() }),
                };
                voyant(ui, couleur);
                ui.label(RichText::new(format!("{}{}", if d.mis_en_avant { "★ " } else { "" }, d.nom)).strong().size(16.0));
                if d.local {
                    ui.label(RichText::new("💻 local").size(12.0).color(th.succes));
                } else {
                    ui.label(RichText::new("☁️ cloud").size(12.0).color(th.accent_txt));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Tester").clicked() {
                        app.lancer_test(ctx, d.id);
                    }
                    ui.label(RichText::new(tip).color(th.faible).size(12.0));
                });
            });
            ui.label(RichText::new(d.description).color(th.faible).size(12.5));
            if d.id == "nvidia" && ui.button("Obtenir une clé NVIDIA gratuite (tutoriel)").clicked() {
                app.tuto.ouvrir(None);
            }
            if d.local || d.id == fournisseurs::ID_PERSO {
                let url = app.reglages.urls.entry(d.id.to_string()).or_insert_with(|| d.url.to_string());
                ui.horizontal(|ui| {
                    ui.label("Adresse");
                    if ui.add(egui::TextEdit::singleline(url).desired_width(340.0)).lost_focus() {
                        a_sauver = true;
                    }
                });
            }
            if d.cle_requise || d.id == fournisseurs::ID_PERSO {
                ui.horizontal(|ui| {
                    match (&masque, source) {
                        (Some(m), Some(s)) => ui.label(RichText::new(format!("Clé : {m}  ({})", s.libelle())).monospace().size(12.5)),
                        _ => ui.label(RichText::new("Aucune clé").color(th.faible)),
                    };
                });
                let mut saisie = app.saisie_cle.remove(d.id).unwrap_or_default();
                let mut enreg = false;
                let mut oublier = false;
                ui.horizontal(|ui| {
                    crate::presse::champ_cle(ui, &mut saisie, d.id, "Coller une clé", 300.0, None);
                    let rempli = !saisie.trim().is_empty();
                    enreg = ui.add_enabled(rempli, egui::Button::new("Enregistrer")).clicked();
                    oublier = source == Some(cles::Source::Studio) && ui.button("Oublier").clicked();
                });
                if enreg {
                    let c = cles::nettoyer(&saisie);
                    saisie.clear();
                    app.coffre.definir(d.id, &c);
                    app.lancer_test(ctx, d.id);
                }
                if oublier {
                    app.coffre.definir(d.id, "");
                }
                app.saisie_cle.insert(d.id.to_string(), saisie);
            }
        });
        ui.add_space(8.0);
    }
    // ---- Recherche web : DuckDuckGo sans clé ; Brave Search ou Tavily si une clé est saisie
    ui.add_space(10.0);
    ui.label(RichText::new("Recherche web").size(20.0).strong());
    ui.label(RichText::new("Sans clé, l'agent cherche avec DuckDuckGo. Une clé Brave Search ou Tavily donne des résultats plus fiables (Brave est utilisé en premier).").color(th.faible).size(13.0));
    ui.add_space(8.0);
    for (id, nom, desc) in [("brave", "Brave Search", "api.search.brave.com : offre gratuite avec limites"), ("tavily", "Tavily", "tavily.com : recherche pensée pour les agents, offre gratuite")] {
        let source = app.coffre.cle(id).map(|(_, s)| s);
        let masque = app.coffre.cle(id).map(|(c, _)| cles::masquer(&c));
        carte(ui, th, |ui| {
            ui.horizontal(|ui| {
                voyant(ui, if source.is_some() { th.succes } else { th.faible });
                ui.label(RichText::new(nom).strong().size(16.0));
                ui.label(RichText::new("🌐 recherche web").size(12.0).color(th.accent_txt));
            });
            ui.label(RichText::new(desc).color(th.faible).size(12.5));
            match (&masque, source) {
                (Some(m), Some(s)) => ui.label(RichText::new(format!("Clé : {m}  ({})", s.libelle())).monospace().size(12.5)),
                _ => ui.label(RichText::new("Aucune clé : DuckDuckGo est utilisé").color(th.faible)),
            };
            let mut saisie = app.saisie_cle.remove(id).unwrap_or_default();
            let (mut enreg, mut oublier) = (false, false);
            ui.horizontal(|ui| {
                crate::presse::champ_cle(ui, &mut saisie, id, "Coller une clé", 300.0, None);
                enreg = ui.add_enabled(!saisie.trim().is_empty(), egui::Button::new("Enregistrer")).clicked();
                oublier = source == Some(cles::Source::Studio) && ui.button("Oublier").clicked();
            });
            if enreg {
                app.coffre.definir(id, &cles::nettoyer(&saisie));
                saisie.clear();
            }
            if oublier {
                app.coffre.definir(id, "");
            }
            app.saisie_cle.insert(id.to_string(), saisie);
        });
        ui.add_space(8.0);
    }
    if app.reglages.perso.nom.is_empty() {        app.reglages.perso.nom = "OpenAI-compatible personnalisé".into();
    }
    if a_sauver {
        app.sauver_reglages();
    }
}

// ---------------------------------------------------------------- Automatisations

pub(crate) fn frequence_form(ui: &mut egui::Ui, f: &mut Frequence) {
    const JOURS: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];
    let nom = match f {
        Frequence::Quotidien { .. } => "Tous les jours",
        Frequence::Heures { .. } => "Toutes les N heures",
        Frequence::Hebdo { .. } => "Chaque semaine",
        Frequence::Demarrage => "Au démarrage",
    };
    egui::ComboBox::from_id_salt("freq").selected_text(nom).show_ui(ui, |ui| {
        if ui.selectable_label(matches!(f, Frequence::Quotidien { .. }), "Tous les jours").clicked() {
            *f = Frequence::Quotidien { h: 8, m: 0 };
        }
        if ui.selectable_label(matches!(f, Frequence::Heures { .. }), "Toutes les N heures").clicked() {
            *f = Frequence::Heures { n: 6 };
        }
        if ui.selectable_label(matches!(f, Frequence::Hebdo { .. }), "Chaque semaine").clicked() {
            *f = Frequence::Hebdo { jour: 1, h: 8, m: 0 };
        }
        if ui.selectable_label(matches!(f, Frequence::Demarrage), "Au démarrage").clicked() {
            *f = Frequence::Demarrage;
        }
    });
    match f {
        Frequence::Quotidien { h, m } => {
            ui.add(egui::DragValue::new(h).range(0..=23).suffix(" h"));
            ui.add(egui::DragValue::new(m).range(0..=59).suffix(" min"));
        }
        Frequence::Heures { n } => {
            ui.add(egui::DragValue::new(n).range(1..=168).suffix(" h"));
        }
        Frequence::Hebdo { jour, h, m } => {
            egui::ComboBox::from_id_salt("jour").selected_text(JOURS[(*jour as usize) % 7]).show_ui(ui, |ui| {
                for (i, j) in JOURS.iter().enumerate() {
                    ui.selectable_value(jour, i as u8, *j);
                }
            });
            ui.add(egui::DragValue::new(h).range(0..=23).suffix(" h"));
            ui.add(egui::DragValue::new(m).range(0..=59).suffix(" min"));
        }
        Frequence::Demarrage => {}
    }
}

fn page_automatisations(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            titre_page(ui, th, "Automatisations", "Des tâches que Jarvis lance tout seul, tant que Studio est ouvert.");
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if bouton_primaire(ui, th, "+ Nouvelle automatisation").clicked() {
                app.etat_reglages.formulaire = Some((Automatisation::default(), false));
            }
        });
    });
    let total_actif = app.autos.iter().filter(|a| a.actif).count();
    let en_pause = app.autos.len() - total_actif;
    let en_echec = app.autos.iter().filter(|a| a.executions.last().is_some_and(|e| !e.ok)).count();
    let en_cours = app.generation.as_ref().is_some_and(|g| app.convs.iter().any(|c| c.id == g.conv && c.titre == "Automatisations")) as usize;
    let l = (ui.available_width() - 30.0) / 4.0;
    ui.horizontal(|ui| {
        stat(ui, th, l, "Planificateur", if total_actif > 0 { "Actif" } else { "Au repos" }, if total_actif > 0 { th.succes } else { th.faible });
        stat(ui, th, l, "En cours", &en_cours.to_string(), th.accent_txt);
        stat(ui, th, l, "En échec", &en_echec.to_string(), if en_echec > 0 { th.danger } else { th.faible });
        stat(ui, th, l, "En pause", &en_pause.to_string(), th.avert);
    });
    ui.add_space(12.0);
    let prochaine = app.autos.iter().filter(|a| a.actif).filter_map(|a| a.prochaine().map(|p| (a.nom.clone(), p))).next();
    carte(ui, th, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Prochaine exécution").color(th.faible).size(12.5));
                match &prochaine {
                    Some((n, p)) => {
                        ui.label(RichText::new(n).strong().size(16.0));
                        ui.label(RichText::new(p).color(th.accent_txt));
                    }
                    None => {
                        ui.label(RichText::new("Aucune automatisation planifiée").color(th.faible));
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(if app.etat_reglages.voir_executions { "Masquer les exécutions" } else { "Voir les exécutions" }).clicked() {
                    app.etat_reglages.voir_executions = !app.etat_reglages.voir_executions;
                }
            });
        });
        if app.etat_reglages.voir_executions {
            ui.separator();
            let mut toutes: Vec<(String, &automatisations::Execution)> = app.autos.iter().flat_map(|a| a.executions.iter().map(move |e| (a.nom.clone(), e))).collect();
            toutes.sort_by_key(|(_, e)| std::cmp::Reverse(e.debut_ms));
            if toutes.is_empty() {
                ui.label(RichText::new("Aucune exécution pour l'instant.").color(th.faible));
            }
            for (n, e) in toutes.iter().take(15) {
                ui.horizontal(|ui| {
                    voyant(ui, if e.ok { th.succes } else { th.danger });
                    ui.label(format!("{n}  ·  {} {}  ·  {} s", e.jour, e.heure, e.duree_s));
                });
            }
        }
    });
    ui.add_space(12.0);

    // formulaire
    let mut enregistrer = false;
    let mut annuler = false;
    if let Some((a, existe)) = app.etat_reglages.formulaire.as_mut() {
        carte(ui, th, |ui| {
            ui.label(RichText::new(if *existe { "Modifier l'automatisation" } else { "Nouvelle automatisation" }).strong().size(16.0));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Nom");
                ui.add(egui::TextEdit::singleline(&mut a.nom).desired_width(320.0));
            });
            ui.label("Consigne (ce que Jarvis doit faire)");
            ui.add(egui::TextEdit::multiline(&mut a.consigne).desired_rows(3).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Quand");
                frequence_form(ui, &mut a.frequence);
            });
            ui.horizontal(|ui| {
                ui.label("Mode");
                egui::ComboBox::from_id_salt("auto_mode").selected_text(if a.mode == "agent" { "Agent" } else { "Chat" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut a.mode, "chat".to_string(), "Chat");
                    ui.selectable_value(&mut a.mode, "agent".to_string(), "Agent");
                });
                ui.label("Réflexion");
                egui::ComboBox::from_id_salt("auto_refl").selected_text(reflexion::Niveau::depuis(&a.reflexion).libelle()).show_ui(ui, |ui| {
                    for n in reflexion::TOUS {
                        ui.selectable_value(&mut a.reflexion, n.id().to_string(), n.libelle());
                    }
                });
            });
            ui.checkbox(&mut a.avec_conversations_du_jour, "Joindre les conversations récentes à la consigne");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if bouton_primaire(ui, th, "Enregistrer").clicked() {
                    enregistrer = true;
                }
                if ui.button("Annuler").clicked() {
                    annuler = true;
                }
            });
        });
        ui.add_space(12.0);
    }
    if enregistrer {
        if let Some((a, existe)) = app.etat_reglages.formulaire.take() {
            if existe {
                if let Some(x) = app.autos.iter_mut().find(|x| x.id == a.id) {
                    let (dj, dm, ex) = (x.dernier_jour.clone(), x.dernier_ms, x.executions.clone());
                    *x = a;
                    x.dernier_jour = dj;
                    x.dernier_ms = dm;
                    x.executions = ex;
                }
            } else {
                app.autos.push(a);
            }
            app.sauver_autos();
        }
    } else if annuler {
        app.etat_reglages.formulaire = None;
    }

    // liste
    ui.label(RichText::new("Planifiées").strong().size(17.0));
    ui.add_space(4.0);
    if app.autos.is_empty() {
        ui.label(RichText::new("Aucune automatisation. Crée-en une avec le bouton en haut.").color(th.faible));
    }
    let mut action: Option<(&str, u64)> = None;
    for a in &mut app.autos {
        let ouverte = app.etat_reglages.auto_ouverte == Some(a.id);
        carte(ui, th, |ui| {
            let r = ui.horizontal(|ui| {
                icone(ui, if a.actif { th.accent } else { th.faible }, th.fond, &a.initiale(), 34.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&a.nom).strong().size(15.0));
                    ui.label(RichText::new(format!("{}  ·  {}", a.frequence.texte(), if a.actif { a.prochaine().unwrap_or_default() } else { "en pause".into() })).color(th.faible).size(12.5));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(if ouverte { "▲" } else { "▼" }).color(th.faible));
                    if ui.checkbox(&mut a.actif, "").changed() {
                        action = Some(("sauver", a.id));
                    }
                    ui.label(RichText::new(format!("dernier : {}", a.dernier_lancement())).color(th.faible).size(12.0));
                });
            });
            if r.response.interact(egui::Sense::click()).clicked() {
                action = Some(("basculer", a.id));
            }
            if ouverte {
                ui.separator();
                ui.add(egui::Label::new(RichText::new(abreger(&a.consigne, 300)).color(th.faible).size(13.0)).wrap());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Modifier").clicked() {
                        action = Some(("modifier", a.id));
                    }
                    if ui.button(if a.actif { "Pause" } else { "Reprendre" }).clicked() {
                        action = Some(("pause", a.id));
                    }
                    if ui.button("Lancer maintenant").clicked() {
                        action = Some(("lancer", a.id));
                    }
                    if ui.add(egui::Button::new(RichText::new("Supprimer").color(th.danger))).clicked() {
                        action = Some(("supprimer", a.id));
                    }
                });
            }
        });
        ui.add_space(6.0);
    }
    if let Some((nom, id)) = action {
        match nom {
            "basculer" => app.etat_reglages.auto_ouverte = if app.etat_reglages.auto_ouverte == Some(id) { None } else { Some(id) },
            "sauver" => app.sauver_autos(),
            "modifier" => {
                if let Some(a) = app.autos.iter().find(|a| a.id == id) {
                    app.etat_reglages.formulaire = Some((a.clone(), true));
                }
            }
            "pause" => {
                if let Some(a) = app.autos.iter_mut().find(|a| a.id == id) {
                    a.actif = !a.actif;
                }
                app.sauver_autos();
            }
            "lancer" => app.lancer_automatisation(ctx, id),
            "supprimer" => {
                app.autos.retain(|a| a.id != id);
                app.sauver_autos();
            }
            _ => {}
        }
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Le moteur vérifie toutes les 30 secondes, uniquement pendant que Studio est ouvert. Une tâche manquée est rattrapée au démarrage. Les résultats arrivent dans la conversation « Automatisations ».").color(th.faible).size(12.5));
}

// ---------------------------------------------------------------- Utilisation

fn page_utilisation(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Utilisation", "Consommation estimée (1 token ≈ 4 caractères). Une estimation, pas une facture.");
    let jour = stockage::jour_texte();
    let (ti, to): (u64, u64) = app.usage.iter().filter(|u| u.jour == jour).fold((0, 0), |a, u| (a.0 + u.tokens_in, a.1 + u.tokens_out));
    let cout: f64 = app.usage.iter().filter(|u| u.jour == jour).map(|u| app::estimer_cout(&u.fournisseur, u.tokens_in as usize, u.tokens_out as usize)).sum();
    let l = (ui.available_width() - 20.0) / 3.0;
    ui.horizontal(|ui| {
        stat(ui, th, l, "Tokens envoyés (aujourd'hui)", &ti.to_string(), th.accent_txt);
        stat(ui, th, l, "Tokens reçus (aujourd'hui)", &to.to_string(), th.accent_txt);
        stat(ui, th, l, "Coût estimé", &format!("≈ {cout:.3} $"), th.succes);
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("Par jour et par fournisseur").strong());
        if app.usage.is_empty() {
            ui.label(RichText::new("Rien enregistré pour l'instant.").color(th.faible));
        }
        for u in app.usage.iter().rev().take(30) {
            ui.label(format!("{}  ·  {}  ·  {} → {} tokens", u.jour, u.fournisseur, u.tokens_in, u.tokens_out));
        }
    });
}

// ---------------------------------------------------------------- Configuration

fn page_configuration(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Configuration", "Instructions de Jarvis et mode de fonctionnement.");
    carte(ui, th, |ui| {
        ui.label(RichText::new("Fournisseur par défaut").strong());
        ui.label(RichText::new("Auto choisit le meilleur disponible et bascule tout seul en cas de panne.").color(th.faible).size(12.5));
        let fs = app.fournisseurs();
        let mut choix = None;
        egui::ComboBox::from_id_salt("cfg_four").selected_text(if app.reglages.mode == "auto" { "Auto".to_string() } else { app.reglages.mode.clone() }).show_ui(ui, |ui| {
            if ui.selectable_label(app.reglages.mode == "auto", "Auto").clicked() {
                choix = Some("auto".to_string());
            }
            for f in &fs {
                if ui.selectable_label(app.reglages.mode == f.id(), f.nom()).clicked() {
                    choix = Some(f.id().to_string());
                }
            }
        });
        if let Some(c) = choix {
            app.reglages.mode = c;
            app.sauver_reglages();
        }
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("Prompt système").strong());
        let mut change = false;
        change |= ui.add(egui::TextEdit::multiline(&mut app.reglages.prompt_systeme).desired_rows(6).desired_width(f32::INFINITY)).changed();
        if ui.button("Rétablir le texte d'origine").clicked() {
            app.reglages.prompt_systeme = stockage::PROMPT_DEFAUT.to_string();
            change = true;
        }
        if change {
            app.sauver_reglages();
        }
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("JARVIS.md : instructions persistantes").strong());
        ui.label(RichText::new("Ajouté à chaque conversation (préférences, contexte, règles). Fichier : Jarvis\\studio\\JARVIS.md dans AppData.").color(th.faible).size(12.5));
        let texte = app.etat_reglages.instructions.get_or_insert_with(stockage::lire_instructions);
        let c = ui.add(egui::TextEdit::multiline(texte).desired_rows(8).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace)).changed();
        if c {
            stockage::ecrire_instructions(texte);
        }
    });
}

// ---------------------------------------------------------------- Agents, séances

fn page_agents(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Agents", "Jarvis et tes bots : chacun est un spécialiste, ouvert d'un clic dans la barre latérale.");
    let mut ouvrir: Option<String> = None;
    let mut modifier: Option<String> = None;
    carte(ui, th, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("✨").size(22.0));
            ui.vertical(|ui| {
                ui.label(RichText::new("Jarvis").strong());
                ui.label(RichText::new("Assistant général, relié à l'application Jarvis").color(th.faible).size(12.5));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("actif").color(th.succes));
            });
        });
    });
    ui.add_space(6.0);
    for b in &app.bots.bots {
        carte(ui, th, |ui| {
            ui.horizontal(|ui| {
                crate::bots_ui::avatar_bot(ui, &b.emoji, b.couleur, 34.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&b.nom).strong());
                    ui.label(RichText::new(format!("{} · {} outil(s) · {}", abreger(&b.description, 70), b.outils.len(), b.autonomie.court())).color(th.faible).size(12.5));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("✏ Modifier").clicked() {
                        modifier = Some(b.id.clone());
                    }
                    if ui.button("💬 Ouvrir").clicked() {
                        ouvrir = Some(b.id.clone());
                    }
                    ui.label(RichText::new("actif").color(th.succes));
                });
            });
        });
        ui.add_space(6.0);
    }
    carte(ui, th, |ui| {
        ui.label(RichText::new("🧩 Sous-agents").strong());
        ui.label(RichText::new("Un agent confie des tâches à des sous-agents (outil deleguer), qui peuvent en lancer d'autres. Arrêter le principal arrête toute la pyramide.").color(th.faible).size(12.5));
        ui.add_space(4.0);
        let mut change_deleg = false;
        let mut change = ui.checkbox(&mut app.reglages.sous_agents, "Activer les sous-agents").changed();
        ui.horizontal_wrapped(|ui| {
            ui.label("Délégation");
            for (id, nom) in [("auto", "Auto (consigne forte)"), ("rarement", "Rarement"), ("jamais", "Jamais")] {
                let actif = app.reglages.delegation == id || (id == "auto" && !["rarement", "jamais"].contains(&app.reglages.delegation.as_str()));
                if ui.selectable_label(actif, nom).clicked() {
                    app.reglages.delegation = id.into();
                    change_deleg = true;
                }
            }
        });
        let r = &mut app.reglages;
        let lignes: [(&str, &mut usize, std::ops::RangeInclusive<usize>); 5] = [
            ("Profondeur maximale", &mut r.sa_profondeur, 1..=5),
            ("Sous-agents par demande (total)", &mut r.sa_total, 1..=100),
            ("En parallèle avec une API", &mut r.sa_parallele_api, 1..=8),
            ("En parallèle avec un modèle local", &mut r.sa_parallele_local, 1..=8),
            ("Étapes maximum par sous-agent", &mut r.sa_etapes, 1..=50),
        ];
        for (nom, v, plage) in lignes {
            ui.horizontal_wrapped(|ui| {
                ui.label(nom);
                change |= ui.add(egui::DragValue::new(v).range(plage)).changed();
            });
        }
        change |= change_deleg;
        if change {
            app.sauver_reglages();
        }
    });
    ui.add_space(6.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("📘 Contexte perso").strong());
        ui.label(RichText::new("Ajouté à la consigne de l'agent, en plus du guide de Jarvis (AGENTS.md, inclus dans l'application). Fichier : Jarvis\\studio\\contexte-perso.md dans AppData.").color(th.faible).size(12.5));
        let texte = app.etat_reglages.contexte_perso.get_or_insert_with(crate::contexte::lire_perso);
        let c = ui.add(egui::TextEdit::multiline(texte).desired_rows(6).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace)).changed();
        if c {
            crate::contexte::ecrire_perso(texte);
        }
    });
    ui.add_space(6.0);
    if let Some(id) = ouvrir {
        app.ouvrir_bot(&id);
    }
    if let Some(id) = modifier {
        if let Some(b) = app.bot_par_id(&id).cloned() {
            app.bots.edition = Some(crate::bots_ui::Edition { brouillon: b, onglet: 1, ..Default::default() });
            app.bots.vue = crate::bots_ui::VueBots::Editeur;
            app.reglages.mode_app = "bots".into();
            app.vue = Vue::Chat;
        }
    }
}
fn page_seances(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Séances", "Tes conversations enregistrées sur cet ordinateur.");
    let mut ouvrir = None;
    for c in &app.convs {
        carte(ui, th, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(abreger(&c.titre, 50)).strong());
                ui.label(RichText::new(format!("{} messages", c.messages.len())).color(th.faible).size(12.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Ouvrir").clicked() {
                        ouvrir = Some(c.id);
                    }
                });
            });
        });
        ui.add_space(4.0);
    }
    if let Some(id) = ouvrir {
        app.actuelle = id;
        app.vue = Vue::Chat;
    }
}

// ---------------------------------------------------------------- Modèles et réflexion

fn page_modeles(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    titre_page(ui, th, "Modèles et réflexion", "Choisis le modèle de chaque fournisseur et le niveau de réflexion.");
    carte(ui, th, |ui| {
        ui.label(RichText::new("Niveau de réflexion").strong());
        let items: Vec<(String, &str, Option<String>)> = reflexion::TOUS.iter().map(|n| (n.libelle().to_string(), n.id(), None)).collect();
        if let Some(n) = segments(ui, th, &items, &app.reglages.reflexion) {
            app.reglages.reflexion = n;
            app.sauver_reglages();
        }
        ui.label(RichText::new("Auto : réflexion poussée pour les questions longues ou difficiles, minimale sinon. Claude (budget de réflexion), OpenAI o-series et gpt-5 (effort), Gemini (budget) et Nemotron/Qwen3 (consigne) sont adaptés ; si un modèle refuse le réglage, il est ignoré et le journal le note.").color(th.faible).size(12.5));
        ui.add_space(4.0);
        if ui.checkbox(&mut app.reglages.rapide, "⚡ Mode rapide : modèle le plus rapide, réflexion minimale").changed() {
            app.sauver_reglages();
        }
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new("↻ Actualiser toutes les listes").corner_radius(th.r(10)).min_size(egui::vec2(0.0, 30.0))).on_hover_text("Redemande la liste des modèles à chaque fournisseur configuré (mise en cache ; liste de secours hors ligne)").clicked() {
            app.actualiser_tous_les_modeles(ctx);
        }
        ui.label(RichText::new("Listes récupérées chez chaque fournisseur, mises en cache.").color(th.faible).size(12.5));
    });
    ui.add_space(6.0);
    crate::navmodeles_ui::page(app, ui, ctx, th);
}

// ---------------------------------------------------------------- IA locale

fn page_ia_locale(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    titre_page(ui, th, "IA locale", "Fais tourner l'IA sur ton ordinateur : gratuit et privé.");
    crate::materiel_ui::onglets(app, ui, th);
    match app.pc.onglet.as_str() {
        "pc" => crate::materiel_ui::page_mon_pc(app, ui, ctx, th),
        "reco" => crate::materiel_ui::page_recommandes(app, ui, ctx, th),
        _ => page_ia_serveurs(app, ui, ctx, th),
    }
}

fn page_ia_serveurs(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    let items = [("☁️ API".to_string(), "api", None), ("💻 Local".to_string(), "local", None), ("✨ Auto".to_string(), "auto", None)];
    carte(ui, th, |ui| {
        ui.label(RichText::new("Provenance des réponses").strong());
        if let Some(p) = segments(ui, th, &items, &app.reglages.provenance) {
            app.reglages.provenance = p;
            app.sauver_reglages();
        }
        ui.label(RichText::new("API : fournisseurs cloud avec clé, toutes les fonctions. Local : Ollama, LM Studio ou Bonsai, contexte court, certaines fonctions grisées (Disponible avec une clé API). Auto : local pour les choses simples, API pour le reste, avec bascule en cas de panne. Le mode secours répond toujours.").color(th.faible).size(12.5));
    });
    ui.add_space(10.0);
    let fs = app.fournisseurs();
    for f in fs.iter().filter(|f| f.local()) {
        carte(ui, th, |ui| {
            let id = f.id().to_string();
            ui.horizontal(|ui| {
                ui.label(RichText::new(f.nom()).strong());
                if ui.button("Détecter").clicked() {
                    app.lancer_test(ctx, &id);
                }
                if let Some(t) = app.tests.lock().ok().and_then(|t| t.get(&id).cloned()) {
                    match t {
                        TestEtat::Ok(m) => ui.label(RichText::new(m).color(th.succes)),
                        TestEtat::Ko(m) => ui.label(RichText::new(m).color(th.danger)),
                        TestEtat::EnCours => ui.label("…"),
                    };
                }
            });
        });
        ui.add_space(6.0);
    }
    carte(ui, th, |ui| {
        ui.label(RichText::new("Installer Bonsai (local)").strong());
        ui.label("1. Installe Bonsai (ou tout serveur compatible OpenAI) depuis son site officiel.");
        ui.label("2. Lance-le : il écoute sur http://127.0.0.1:8080/v1.");
        ui.label("3. Reviens ici et clique sur Détecter.");
        if ui.link("Page de téléchargement de Bonsai").clicked() {
            crate::outils_pc::ouvrir_url("https://github.com/ggml-org/llama.cpp");
        }
        ui.label(RichText::new("Studio ne télécharge rien tout seul.").color(th.faible).size(12.5));
    });
}

// ---------------------------------------------------------------- Autorisations

fn page_autorisations(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Autorisations", "Ce que l'agent peut faire sans te demander.");
    carte(ui, th, |ui| {
        ui.label(RichText::new("Mode d'autorisation (Maj+Tab dans le chat)").strong());
        let mode = app.autor.mode();
        for m in autorisations::MODES {
            if ui.selectable_label(m == mode, m.libelle()).clicked() {
                app.choisir_permission(m);
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Lire : toujours libre. Modifier : demande en mode « Demander ». Dangereux : demande toujours, sauf en TOUT AUTORISER.").color(th.faible).size(12.5));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Autonomie de l'agent");
            for (id, nom) in [("normale", "Normale (30 étapes)"), ("longue", "Longue (100)"), ("maximale", "Maximale (300)")] {
                let actif = app.reglages.autonomie == id || (id == "longue" && !["normale", "maximale"].contains(&app.reglages.autonomie.as_str()));
                if ui.selectable_label(actif, nom).clicked() {
                    app.reglages.autonomie = id.into();
                    app.sauver_reglages();
                }
            }
        });
        ui.label(RichText::new("Nombre maximal d'étapes (appels d'outils) par tour. Le bouton Arrêter reste toujours possible.").color(th.faible).size(12.5));
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        ui.label(RichText::new("Toujours autorisés").strong());
        if app.autor.toujours.is_empty() {
            ui.label(RichText::new("Aucun outil.").color(th.faible));
        }
        let mut retirer = None;
        for t in app.autor.toujours.iter() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t).monospace());
                if ui.small_button("Retirer").clicked() {
                    retirer = Some(t.clone());
                }
            });
        }
        if let Some(t) = retirer {
            app.autor.toujours.remove(&t);
            app.sauver_reglages();
        }
    });
    ui.add_space(10.0);
    carte(ui, th, |ui| {
        let libre = app.autor.tout_autoriser;
        if libre {
            ui.label(RichText::new("MODE LIBRE actif : Jarvis obéit à tout, sans demander.").strong().color(th.danger));
            if ui.button("Désactiver").clicked() {
                app.autor.tout_autoriser = false;
                app.autor.base = Some(ModePermission::Demander);
                app.sauver_reglages();
            }
        } else if ui.add(egui::Button::new(RichText::new("TOUT AUTORISER").strong().color(th.libre_texte)).fill(th.libre_fond)).clicked() {
            app.confirmer_libre = true;
        }
    });
}

fn page_bac(app: &mut App, ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Bac à sable", "Dossiers dans lesquels l'agent a le droit de lire et d'écrire des fichiers (sauf en mode Tout autoriser).");
    carte(ui, th, |ui| {
        let mut retirer = None;
        for (i, d) in app.reglages.sandbox.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(d).monospace());
                if ui.small_button("Retirer").clicked() {
                    retirer = Some(i);
                }
            });
        }
        if app.reglages.sandbox.is_empty() {
            ui.label(RichText::new("Aucun dossier autorisé.").color(th.faible));
        }
        let mut ajouter = false;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.etat_reglages.sandbox_saisie).hint_text("C:\\chemin\\du\\dossier").desired_width(360.0));
            ajouter = ui.button("Ajouter").clicked();
        });
        if let Some(i) = retirer {
            app.reglages.sandbox.remove(i);
            app.sauver_reglages();
        }
        if ajouter && !app.etat_reglages.sandbox_saisie.trim().is_empty() {
            let d = std::mem::take(&mut app.etat_reglages.sandbox_saisie);
            app.reglages.sandbox.push(d.trim().to_string());
            app.sauver_reglages();
        }
    });
}

// ---------------------------------------------------------------- Thèmes

fn miniature(ui: &mut egui::Ui, th: &Theme, indice: usize, actif: bool) -> egui::Response {
    let t = Theme::depuis(indice);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(150.0, 104.0), egui::Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 10.0, t.fond);
    let bande = egui::Rect::from_min_size(rect.left_top(), egui::vec2(38.0, rect.height()));
    p.rect_filled(bande, 10.0, t.panneau);
    p.rect_filled(egui::Rect::from_min_size(rect.left_top() + egui::vec2(46.0, 14.0), egui::vec2(60.0, 14.0)), 6.0, t.bulle_ia);
    p.rect_filled(egui::Rect::from_min_size(rect.left_top() + egui::vec2(84.0, 36.0), egui::vec2(56.0, 14.0)), 6.0, t.bulle_user);
    p.rect_filled(egui::Rect::from_min_size(rect.left_top() + egui::vec2(46.0, 74.0), egui::vec2(60.0, 18.0)), 8.0, t.carte);
    p.circle_filled(rect.left_top() + egui::vec2(124.0, 83.0), 8.0, t.accent);
    p.rect_stroke(rect, 10.0, Stroke::new(if actif { 2.5 } else { 1.0 }, if actif { th.accent } else { th.bordure }), egui::StrokeKind::Inside);
    resp.on_hover_text(t.nom)
}

fn page_themes(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, th: &Theme) {
    titre_page(ui, th, "Thèmes", "Studio suit le thème de Jarvis en direct, ou garde le sien.");
    carte(ui, th, |ui| {
        let suivre = app.reglages.theme_mode == "jarvis";
        let items = [("Suivre le thème de Jarvis".to_string(), "jarvis", None), ("Thème propre à Studio".to_string(), "propre", None)];
        if let Some(m) = segments(ui, th, &items, if suivre { "jarvis" } else { "propre" }) {
            app.reglages.theme_mode = m;
            app.sauver_reglages();
        }
        ui.add_space(6.0);
        if ui.checkbox(&mut app.reglages.decors, "Décors animés (neige, braises, étoiles…)").changed() {
            app.sauver_reglages();
        }
        ui.label(RichText::new(format!("Thème en cours : {}", th.nom)).color(th.faible));
    });
    ui.add_space(10.0);
    ui.label(RichText::new("Galerie").strong().size(17.0));
    ui.add_space(4.0);
    let mut choix = None;
    let autres: Vec<usize> = (0..themes::TOTAL).filter(|i| !themes::PRINCIPAUX.contains(i)).collect();
    for (titre_section, liste) in [("Principaux", themes::PRINCIPAUX.to_vec()), ("Autres thèmes", autres)] {
        ui.add_space(6.0);
        ui.label(RichText::new(titre_section).strong().size(15.0).color(if titre_section == "Principaux" { th.texte } else { th.faible }));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for i in liste {
                ui.vertical(|ui| {
                    let actif = app.reglages.theme_mode != "jarvis" && app.reglages.theme_propre == i;
                    if miniature(ui, th, i, actif).clicked() {
                        choix = Some(i);
                    }
                    ui.label(RichText::new(abreger(themes::nom_de(i), 20)).size(12.0));
                });
            }
        });
    }
    if let Some(i) = choix {
        app.reglages.theme_mode = "propre".into();
        app.reglages.theme_propre = i;
        app.sauver_reglages();
        app.appliquer_theme(ctx, i);
    }
}

fn page_raccourcis(ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "Raccourcis", "Au clavier.");
    carte(ui, th, |ui| {
        for (k, d) in [
            ("Entrée", "Envoyer (ou mettre en file d'attente si Jarvis travaille)"),
            ("Maj+Entrée", "Nouvelle ligne"),
            ("Ctrl+Entrée", "Interrompre et envoyer"),
            ("Échap", "Stop, ou fermer les réglages"),
            ("Maj+Tab", "Changer de mode d'autorisation"),
            ("/", "Commandes : /aide, /clear, /compact, /model, /reflexion, /mode, /plan, /bots"),
        ] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).monospace().strong().color(th.accent_txt));
                ui.label(d);
            });
        }
    });
}

fn page_a_propos(ui: &mut egui::Ui, th: &Theme) {
    titre_page(ui, th, "À propos", "Jarvis Studio, la fenêtre de discussion de Jarvis.");
    carte(ui, th, |ui| {
        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
        ui.label("100 % Rust (egui). Données dans %APPDATA%\\Jarvis\\studio. Clés chiffrées avec Windows (DPAPI).");
    });
}

// ---------------------------------------------------------------- assistant du premier lancement

pub fn assistant_premier_lancement(app: &mut App, ctx: &egui::Context) {
    if app.reglages.assistant_fait {
        return;
    }
    let th = app.theme;
    let defs: Vec<fournisseurs::Def> = fournisseurs::catalogue().into_iter().filter(|d| d.cle_requise && !d.local && !d.retire).collect();
    let mut fin = false;
    let ecran = ctx.content_rect();
    // fond assombri : bloque aussi les clics sur l'application derrière la carte
    egui::Area::new(egui::Id::new("assistant_fond")).order(egui::Order::Middle).fixed_pos(ecran.min).show(ctx, |ui| {
        ui.allocate_rect(ecran, egui::Sense::click_and_drag());
        ui.painter().rect_filled(ecran, 0.0, Color32::from_black_alpha(165));
    });
    let etape_affichee = match app.assistant_etape {
        0 => 1,
        1 | 2 => 2,
        5 => 3,
        _ => 4,
    };
    egui::Area::new(egui::Id::new("assistant_carte")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        egui::Frame::new()
            .fill(th.carte)
            .stroke(Stroke::new(1.0, th.bordure))
            .corner_radius(th.r(22))
            .shadow(th.ombre_douce(30))
            .inner_margin(egui::Margin::symmetric(40, 34))
            .show(ui, |ui| {
                ui.set_width(520.0_f32.min(ecran.width() - 120.0).max(320.0));
                // indicateur d'étape : points + « 1/3 »
                ui.horizontal(|ui| {
                    for k in 1..=4 {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(if k == etape_affichee { 26.0 } else { 9.0 }, 9.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 4.5, if k <= etape_affichee { th.accent } else { th.bordure });
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("{etape_affichee}/4")).size(13.0).color(th.faible));
                });
                ui.add_space(18.0);
                ui.label(RichText::new("Bienvenue dans Jarvis Studio").size(14.0).color(th.accent_txt).strong());
                ui.add_space(4.0);
                match app.assistant_etape {
                    0 => {
                        ui.label(RichText::new("Tu as une clé API ?").size(26.0).strong());
                        ui.add_space(6.0);
                        ui.label(RichText::new("Une clé donne accès aux grands modèles dans le cloud (NVIDIA est proposé en premier, avec des crédits gratuits). Sans clé, Studio reste utilisable avec un modèle local.").color(th.faible).size(14.0));
                        ui.add_space(6.0);
                        // les liens passent par l'ouverture ShellExecute maison (pas par le navigateur d'egui)
                        if ui.link("Obtenir une clé NVIDIA gratuite (build.nvidia.com)").on_hover_text("https://build.nvidia.com").clicked() {
                            crate::outils_pc::ouvrir_url("https://build.nvidia.com");
                        }
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if bouton_primaire(ui, &th, "Oui, j'en ai une").clicked() {
                                app.assistant_etape = 1;
                            }
                            if ui.add(egui::Button::new("Non, rester en local").corner_radius(th.r(10)).min_size(egui::vec2(0.0, 32.0))).clicked() {
                                app.reglages.provenance = "local".into();
                                app.assistant_etape = 2;
                                for id in ["ollama", "lmstudio", ID_BONSAI] {
                                    app.lancer_test(ctx, id);
                                }
                            }
                        });
                    }
                    1 => {
                        ui.label(RichText::new("Colle ta clé").size(26.0).strong());
                        ui.add_space(10.0);
                        app.etat_reglages.wizard_fournisseur = app.etat_reglages.wizard_fournisseur.min(defs.len().saturating_sub(1));
                        egui::ComboBox::from_id_salt("wiz_f").width(260.0).selected_text(defs[app.etat_reglages.wizard_fournisseur].nom).show_ui(ui, |ui| {
                            for (i, d) in defs.iter().enumerate() {
                                ui.selectable_value(&mut app.etat_reglages.wizard_fournisseur, i, d.nom);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            crate::presse::champ_cle(ui, &mut app.etat_reglages.wizard_cle, "wizard", "Clé API", f32::INFINITY, Some(egui::Margin::symmetric(10, 8)));
                        });
                        let id = defs[app.etat_reglages.wizard_fournisseur].id;
                        ui.add_space(6.0);
                        let rempli = !app.etat_reglages.wizard_cle.trim().is_empty();
                        if ui.add_enabled(rempli, egui::Button::new("Enregistrer et tester").corner_radius(th.r(10)).min_size(egui::vec2(0.0, 30.0))).clicked() {
                            let c = cles::nettoyer(&app.etat_reglages.wizard_cle);
                            app.etat_reglages.wizard_cle.clear();
                            app.coffre.definir(id, &c);
                            app.reglages.provenance = "auto".into();
                            app.lancer_test(ctx, id);
                        }
                        if let Some(t) = app.tests.lock().ok().and_then(|t| t.get(id).cloned()) {
                            match t {
                                TestEtat::Ok(m) => ui.label(RichText::new(m).color(th.succes)),
                                TestEtat::Ko(m) => ui.label(RichText::new(m).color(th.danger)),
                                TestEtat::EnCours => ui.label("Test en cours…"),
                            };
                        }
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if bouton_primaire(ui, &th, "Continuer").clicked() {
                                app.assistant_etape = 5;
                                app.pc_scanner(ctx);
                            }
                            if ui.button("Retour").clicked() {
                                app.assistant_etape = 0;
                            }
                        });
                    }
                    2 => {
                        ui.label(RichText::new("Mode local").size(26.0).strong());
                        ui.add_space(6.0);
                        ui.label(RichText::new("Fonctions limitées (contexte court, un seul bot à la fois, flux « Pour toi » 1 fois par heure) : « Disponible avec une clé API ». Tu pourras ajouter une clé plus tard dans les réglages.").color(th.faible).size(14.0));
                        ui.add_space(10.0);
                        for (id, nom) in [("ollama", "Ollama"), ("lmstudio", "LM Studio"), (ID_BONSAI, "Bonsai (local)")] {
                            ui.horizontal(|ui| {
                                let t = app.tests.lock().ok().and_then(|t| t.get(id).cloned());
                                let (c, m) = match t {
                                    Some(TestEtat::Ok(_)) => (th.succes, "détecté"),
                                    Some(TestEtat::EnCours) | None => (th.avert, "recherche…"),
                                    Some(TestEtat::Ko(_)) => (th.danger, "non détecté"),
                                };
                                voyant(ui, c);
                                ui.label(format!("{nom} : {m}"));
                            });
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("Pour Bonsai : installe-le depuis son site, lance-le (http://127.0.0.1:8080/v1), puis clique sur Détecter dans Réglages, IA locale. Rien n'est téléchargé automatiquement.").color(th.faible).size(12.5));
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if bouton_primaire(ui, &th, "Continuer").clicked() {
                                app.assistant_etape = 5;
                                app.pc_scanner(ctx);
                            }
                            if ui.button("Redétecter").clicked() {
                                for id in ["ollama", "lmstudio", ID_BONSAI] {
                                    app.lancer_test(ctx, id);
                                }
                            }
                            if ui.button("Retour").clicked() {
                                app.assistant_etape = 0;
                            }
                        });
                    }
                    5 => {
                        ui.label(RichText::new("Vérification de ton PC").size(26.0).strong());
                        ui.add_space(8.0);
                        match app.pc_materiel() {
                            None => {
                                crate::materiel_ui::animation_scan(ui, &th, ctx.input(|i| i.time));
                            }
                            Some(m) => {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Niveau :").size(15.0));
                                    ui.label(RichText::new(m.niveau().libelle()).strong().size(18.0).color(crate::materiel_ui::couleur_niveau(m.niveau())));
                                });
                                ui.label(RichText::new(format!("{} · {} Go de RAM · {} Go de VRAM", m.cpu, m.ram_go(), m.vram_go())).color(th.faible).size(13.0));
                                let cl = crate::catalogue_local::classer(&crate::catalogue_local::Machine::de(&m), &m.installes());
                                match crate::catalogue_local::meilleur_choix(&cl) {
                                    Some(b) => ui.label(format!("Meilleur modèle local pour toi : {}", b.entree.nom)),
                                    None => ui.label("Aucun modèle local ne convient vraiment : une clé NVIDIA gratuite est le plus simple."),
                                };
                                ui.add_space(14.0);
                                if bouton_primaire(ui, &th, "Continuer").clicked() {
                                    app.assistant_etape = 3;
                                }
                            }
                        }
                    }
                    _ => {
                        ui.label(RichText::new("Tout est prêt").size(26.0).strong());
                        ui.add_space(6.0);
                        ui.label(RichText::new("Le mode Agent peut chercher sur le web, lire des pages et travailler dans tes dossiers autorisés. Tu vois ce qu'il regarde en direct dans l'onglet Activité, et chaque action sensible demande ton accord.").color(th.faible).size(14.0));
                        ui.add_space(22.0);
                        if bouton_primaire(ui, &th, "Commencer").clicked() {
                            fin = true;
                            let cle_ok = app.fournisseurs().iter().any(|f| !f.local() && f.a_une_cle());
                            let local_ok = app.pc_materiel().is_some_and(|m| crate::catalogue_local::classer(&crate::catalogue_local::Machine::de(&m), &m.installes()).iter().any(|e| e.verdict == crate::catalogue_local::Verdict::Agent && e.installe.is_some()));
                            if !cle_ok && !local_ok {
                                app.tuto.ouvrir(None);
                            }
                        }
                    }
                }
            });
    });
    if fin {
        app.reglages.assistant_fait = true;
        app.sauver_reglages();
    }
}
