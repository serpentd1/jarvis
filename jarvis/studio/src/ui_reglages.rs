//! L'écran Réglages : fournisseurs (une carte chacun), apparence, prompt système, autorisations, pont Jarvis.

use eframe::egui::{self, Color32, RichText, Stroke};

use crate::app::{App, TestEtat, Vue, voyant_public};
use crate::autorisations::{Demande, Niveau};
use crate::cles::masquer;
use crate::fournisseurs::{self, ID_PERSO};
use crate::stockage::PROMPT_DEFAUT;
use crate::themes::THEMES;

pub fn afficher(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let th = app.theme;
    // premier passage : on teste en arrière-plan les fournisseurs prêts (voyants vert/rouge)
    if !app.tests_auto_faits {
        app.tests_auto_faits = true;
        let prets: Vec<String> = app.fournisseurs().iter().filter(|f| f.configure()).map(|f| f.id().to_string()).collect();
        for id in prets {
            app.lancer_test(ctx, &id);
        }
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let largeur = ui.available_width().min(860.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(largeur);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("← Retour au chat").clicked() {
                        app.vue = Vue::Chat;
                    }
                    ui.label(RichText::new("Réglages").size(22.0).strong());
                });
                ui.add_space(10.0);

                // ---- Apparence
                titre(ui, "Apparence", &th);
                egui::ComboBox::from_label("Thème")
                    .selected_text(crate::themes::par_id(&app.reglages.theme).nom)
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for t in THEMES.iter() {
                            if ui.selectable_label(app.reglages.theme == t.id, t.nom).clicked() {
                                app.reglages.theme = t.id.to_string();
                                app.sauver_reglages();
                            }
                        }
                    });

                // ---- Prompt système
                titre(ui, "Prompt système", &th);
                if ui.add(egui::TextEdit::multiline(&mut app.reglages.prompt_systeme).desired_rows(5).desired_width(f32::INFINITY)).lost_focus() {
                    app.sauver_reglages();
                }
                if ui.small_button("Rétablir le prompt par défaut").clicked() {
                    app.reglages.prompt_systeme = PROMPT_DEFAUT.to_string();
                    app.sauver_reglages();
                }

                // ---- Pont Jarvis
                titre(ui, "Connexion à Jarvis", &th);
                let etat = app.pont.etat();
                ui.horizontal(|ui| {
                    voyant_public(ui, if etat.connecte { Color32::from_rgb(60, 210, 120) } else { Color32::from_rgb(235, 80, 90) });
                    if etat.connecte {
                        ui.label(format!("Jarvis est connecté (127.0.0.1:47801), état : {}.", etat.etat));
                    } else {
                        ui.label(format!("Jarvis n'est pas connecté : {}", etat.raison));
                    }
                    if ui.button("Reconnecter").clicked() {
                        let p = app.pont.clone();
                        let c = ctx.clone();
                        std::thread::spawn(move || {
                            p.rafraichir();
                            c.request_repaint();
                        });
                    }
                });

                // ---- Autorisations
                titre(ui, "Autorisations", &th);
                ui.label(RichText::new("Lire : libre.  Modifier : accord demandé (« Toujours » possible).  Dangereux : accord à chaque fois.").color(th.faible));
                let mut libre = app.autor.tout_autoriser;
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut libre, RichText::new("TOUT AUTORISER").strong().color(Color32::from_rgb(235, 80, 90))).changed() {
                        if libre {
                            app.confirmer_libre = true; // on ne l'active qu'après confirmation
                        } else {
                            app.autor.tout_autoriser = false;
                            app.sauver_reglages();
                        }
                    }
                    if ui.button("Afficher un bandeau d'accord (démo)").clicked() {
                        app.autor.en_attente.push_back(Demande {
                            outil: "démo_ecrire_fichier".into(),
                            niveau: Niveau::Modifier,
                            detail: "écrire notes.txt (exemple : rien ne sera fait)".into(),
                            reponse: None,
                        });
                    }
                    if !app.autor.toujours.is_empty() && ui.button("Oublier les « Toujours »").clicked() {
                        app.autor.toujours.clear();
                        app.sauver_reglages();
                    }
                });
                if app.confirmer_libre {
                    egui::Window::new("⚠ TOUT AUTORISER")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                        .show(ctx, |ui| {
                            ui.label(RichText::new("Tu le sais, c'est risqué. Jarvis obéira à tout.").size(17.0).strong().color(Color32::from_rgb(235, 80, 90)));
                            ui.label("Plus aucun accord ne sera demandé, même pour les actions dangereuses.");
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui.add(egui::Button::new(RichText::new("Je le sais, activer").color(Color32::WHITE)).fill(Color32::from_rgb(200, 30, 45))).clicked() {
                                    app.autor.tout_autoriser = true;
                                    app.confirmer_libre = false;
                                    app.sauver_reglages();
                                }
                                if ui.button("Annuler").clicked() {
                                    app.confirmer_libre = false;
                                }
                            });
                        });
                }

                // ---- Fournisseurs
                titre(ui, "Fournisseurs d'IA", &th);
                ui.label(RichText::new("Les clés sont chiffrées (DPAPI) et ne s'affichent jamais. Les clés déjà saisies dans Jarvis sont reprises automatiquement.").color(th.faible));
                ui.add_space(6.0);
                for d in fournisseurs::catalogue() {
                    carte(app, ui, ctx, &d);
                    ui.add_space(8.0);
                }
                ui.add_space(30.0);
            });
        });
    });
}

fn titre(ui: &mut egui::Ui, t: &str, th: &crate::themes::Theme) {
    ui.add_space(16.0);
    ui.label(RichText::new(t).size(17.0).strong().color(th.accent));
    ui.separator();
}

fn carte(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, d: &fournisseurs::Def) {
    let th = app.theme;
    let test = app.tests.lock().ok().and_then(|t| t.get(d.id).cloned());
    let source = app.coffre.source(d.id);
    let cadre = egui::Frame::new()
        .fill(th.carte)
        .stroke(Stroke::new(if d.mis_en_avant { 1.5 } else { 1.0 }, if d.mis_en_avant { th.accent } else { th.bordure }))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::same(12));
    cadre.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (couleur, bulle) = match &test {
                Some(TestEtat::Ok(m)) => (Color32::from_rgb(60, 210, 120), m.clone()),
                Some(TestEtat::Ko(m)) => (Color32::from_rgb(235, 80, 90), m.clone()),
                Some(TestEtat::EnCours) => (Color32::from_rgb(240, 190, 60), "test en cours…".to_string()),
                None => (th.faible, "pas encore testé".to_string()),
            };
            voyant_public(ui, couleur);
            let nom = if d.id == ID_PERSO { app.reglages.perso.nom.clone() } else { d.nom.to_string() };
            ui.label(RichText::new(nom).strong().size(16.0)).on_hover_text(bulle);
            if d.mis_en_avant {
                ui.label(RichText::new("★ recommandé").small().color(th.accent));
            }
            ui.label(RichText::new(if d.local { "local" } else { "cloud" }).small().color(th.faible));
            ui.label(RichText::new(d.description).small().color(th.faible));
        });
        // ligne de clé (sauf serveurs locaux, qui n'en ont pas besoin)
        if !d.local {
            ui.horizontal(|ui| {
                let champ = app.saisie_cle.entry(d.id.to_string()).or_default();
                let indice = match source {
                    Some(s) => format!("clé présente ({}), {}", s.libelle(), cle_masquee(app_cle(&app.coffre, d.id))),
                    None => "colle ta clé ici".to_string(),
                };
                ui.add(egui::TextEdit::singleline(champ).password(true).hint_text(indice).desired_width(ui.available_width() - 250.0));
                let vide = champ.trim().is_empty();
                if ui.add_enabled(!vide, egui::Button::new("Enregistrer")).clicked() {
                    let c = std::mem::take(champ);
                    app.coffre.definir(d.id, &c);
                    app.lancer_test(ctx, d.id);
                }
                if ui.button("Tester").clicked() {
                    app.lancer_test(ctx, d.id);
                }
                if matches!(source, Some(crate::cles::Source::Studio)) && ui.button("Effacer").clicked() {
                    app.coffre.definir(d.id, "");
                    if let Ok(mut t) = app.tests.lock() {
                        t.remove(d.id);
                    }
                }
            });
        } else {
            ui.horizontal(|ui| {
                if ui.button("Tester").clicked() {
                    app.lancer_test(ctx, d.id);
                }
            });
        }
        // adresse : serveurs locaux, passerelle personnalisée (et modifiable pour tous)
        if d.id == ID_PERSO {
            egui::Grid::new("grille_perso").num_columns(2).show(ui, |ui| {
                ui.label("Nom");
                let a = ui.text_edit_singleline(&mut app.reglages.perso.nom).lost_focus();
                ui.end_row();
                ui.label("URL (…/v1)");
                let b = ui.add(egui::TextEdit::singleline(&mut app.reglages.perso.url).hint_text("https://ma-passerelle.exemple/v1").desired_width(420.0)).lost_focus();
                ui.end_row();
                ui.label("Modèle");
                let c = ui.text_edit_singleline(&mut app.reglages.perso.modele).lost_focus();
                ui.end_row();
                if a || b || c {
                    app.sauver_reglages();
                }
            });
        } else if d.local {
            ui.horizontal(|ui| {
                ui.label("Adresse");
                let v = app.reglages.urls.entry(d.id.to_string()).or_insert_with(|| d.url.to_string());
                let r = ui.add(egui::TextEdit::singleline(v).desired_width(380.0));
                if r.lost_focus() {
                    if v.trim().is_empty() {
                        *v = d.url.to_string();
                    }
                    app.sauver_reglages();
                }
                if ui.small_button("Par défaut").clicked() {
                    app.reglages.urls.remove(d.id);
                    app.sauver_reglages();
                }
            });
            if d.id == fournisseurs::ID_BONSAI {
                ui.label(RichText::new("Lance par exemple : llama-server -m bonsai.gguf --port 8080").small().color(th.faible));
            }
        }
    });
}

fn app_cle(c: &crate::cles::Coffre, id: &str) -> String {
    c.cle(id).map(|(k, _)| k).unwrap_or_default()
}

fn cle_masquee(k: String) -> String {
    masquer(&k)
}
