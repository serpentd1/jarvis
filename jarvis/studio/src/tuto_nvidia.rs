//! Tutoriel « Obtenir une clé NVIDIA gratuite » : cartes numérotées illustrées, bouton d'ouverture de build.nvidia.com,
//! champ pour coller la clé et bouton Tester, rubrique « Pourquoi ma clé est refusée ? ».
//! S'ouvre depuis la carte NVIDIA, à la fin de l'assistant de premier lancement, ou tout seul sur une erreur 401/403.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, Pos2, Rect, vec2};
use serde_json::json;

use crate::app::App;
use crate::cles;
use crate::reglages_pages::bouton_primaire;
use crate::themes::Theme;

pub const ADRESSE: &str = "https://build.nvidia.com";

#[derive(Clone, Debug, PartialEq)]
pub enum Resultat {
    EnCours,
    /// La clé est acceptée.
    Ok(String),
    /// 401 ou 403 : clé refusée.
    Refusee(u16),
    Autre(String),
}

#[derive(Default)]
pub struct EtatTuto {
    pub ouvert: bool,
    /// Le code HTTP qui a déclenché l'ouverture automatique (401 ou 403).
    pub raison: Option<u16>,
    pub cle: String,
    pub resultat: Arc<Mutex<Option<Resultat>>>,
    enregistree: bool,
    /// L'ouverture automatique n'a lieu qu'une fois par session.
    auto_fait: bool,
}

impl EtatTuto {
    pub fn ouvrir(&mut self, raison: Option<u16>) {
        self.ouvert = true;
        self.raison = raison;
    }
    /// Erreur 401 ou 403 de NVIDIA : ouvre le tutoriel, une seule fois par session.
    pub fn erreur_nvidia(&mut self, code: u16) {
        if !self.auto_fait {
            self.auto_fait = true;
            self.ouvrir(Some(code));
        }
    }
}

/// Le code HTTP 401/403 d'une ligne de journal « NVIDIA a échoué : HTTP 403 … ».
pub fn code_refus(ligne: &str) -> Option<u16> {
    let (avant, apres) = ligne.split_once(" a échoué : HTTP ")?;
    if !avant.to_lowercase().contains("nvidia") {
        return None;
    }
    let code: u16 = apres.chars().take(3).collect::<String>().parse().ok()?;
    (code == 401 || code == 403).then_some(code)
}

/// Un tout petit message (1 token) : seule une requête authentifiée prouve que la clé est bonne (la liste des modèles peut être publique).
fn tester_cle(cle: &str) -> Resultat {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build();
    let r = agent
        .post("https://integrate.api.nvidia.com/v1/chat/completions")
        .set("Authorization", &format!("Bearer {cle}"))
        .send_json(json!({"model": "meta/llama-3.1-8b-instruct", "messages": [{"role": "user", "content": "Bonjour"}], "max_tokens": 1}));
    match r {
        Ok(_) => Resultat::Ok("Clé acceptée par NVIDIA.".into()),
        Err(ureq::Error::Status(c @ (401 | 403), _)) => Resultat::Refusee(c),
        Err(ureq::Error::Status(429, _)) => Resultat::Ok("Clé reconnue, mais la limite d'utilisation est atteinte pour le moment.".into()),
        Err(ureq::Error::Status(404, _)) => Resultat::Ok("Clé reconnue (le modèle de test n'est plus proposé, sans importance).".into()),
        Err(ureq::Error::Status(c, _)) => Resultat::Autre(format!("NVIDIA a répondu HTTP {c}.")),
        Err(ureq::Error::Transport(t)) => Resultat::Autre(format!("Connexion impossible : {t}")),
    }
}

// ---------------------------------------------------------------- les dessins

fn dessin(ui: &mut egui::Ui, th: &Theme, n: usize) {
    let (r, _) = ui.allocate_exact_size(vec2(150.0, 96.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 10.0, th.panneau.gamma_multiply(1.0));
    p.rect_stroke(r, 10.0, Stroke::new(1.0, th.bordure), egui::StrokeKind::Inside);
    let vert = Color32::from_rgb(118, 185, 0); // vert NVIDIA
    let f = |x: f32, y: f32| Pos2::new(r.min.x + x, r.min.y + y);
    let rect = |x: f32, y: f32, l: f32, h: f32| Rect::from_min_size(f(x, y), vec2(l, h));
    match n {
        0 => {
            // fenêtre de navigateur avec la barre d'adresse
            p.rect_filled(rect(10.0, 10.0, 130.0, 76.0), 6.0, th.carte);
            p.rect_stroke(rect(10.0, 10.0, 130.0, 76.0), 6.0, Stroke::new(1.0, th.faible), egui::StrokeKind::Inside);
            for k in 0..3 {
                p.circle_filled(f(20.0 + k as f32 * 9.0, 19.0), 2.5, [th.danger, th.avert, th.succes][k]);
            }
            p.rect_filled(rect(18.0, 28.0, 114.0, 14.0), 7.0, th.fond);
            p.text(f(75.0, 35.0), Align2::CENTER_CENTER, "build.nvidia.com", FontId::proportional(9.5), th.texte);
            p.rect_filled(rect(18.0, 50.0, 34.0, 28.0), 4.0, vert.gamma_multiply(0.8));
            p.rect_filled(rect(58.0, 50.0, 34.0, 28.0), 4.0, th.bordure);
            p.rect_filled(rect(98.0, 50.0, 34.0, 28.0), 4.0, th.bordure);
        }
        1 => {
            // une page de modèle avec le bouton « Get API Key »
            p.text(f(75.0, 22.0), Align2::CENTER_CENTER, "Nemotron…", FontId::proportional(13.0), th.texte);
            p.rect_filled(rect(30.0, 38.0, 90.0, 26.0), 6.0, vert);
            p.text(f(75.0, 51.0), Align2::CENTER_CENTER, "Get API Key", FontId::proportional(12.0), Color32::BLACK);
            p.rect_filled(rect(40.0, 72.0, 70.0, 6.0), 3.0, th.bordure);
        }
        2 => {
            // formulaire : e-mail
            p.rect_filled(rect(25.0, 16.0, 100.0, 22.0), 5.0, th.fond);
            p.rect_stroke(rect(25.0, 16.0, 100.0, 22.0), 5.0, Stroke::new(1.0, th.faible), egui::StrokeKind::Inside);
            p.text(f(33.0, 27.0), Align2::LEFT_CENTER, "toi@exemple.fr", FontId::proportional(10.5), th.faible);
            p.rect_filled(rect(25.0, 48.0, 100.0, 22.0), 5.0, vert);
            p.text(f(75.0, 59.0), Align2::CENTER_CENTER, "Se connecter", FontId::proportional(11.0), Color32::BLACK);
            p.text(f(75.0, 83.0), Align2::CENTER_CENTER, "✉  vérifie ton e-mail", FontId::proportional(9.5), th.faible);
        }
        3 => {
            // la clé et le bouton « Copy Key »
            p.rect_filled(rect(14.0, 20.0, 122.0, 24.0), 5.0, th.fond);
            p.text(f(22.0, 32.0), Align2::LEFT_CENTER, "nvapi-••••••••••••", FontId::monospace(11.0), th.texte);
            p.rect_filled(rect(40.0, 54.0, 70.0, 24.0), 6.0, vert);
            p.text(f(75.0, 66.0), Align2::CENTER_CENTER, "Copy Key", FontId::proportional(12.0), Color32::BLACK);
        }
        _ => {
            // Jarvis Studio : le champ de clé et la coche verte
            p.rect_filled(rect(12.0, 14.0, 126.0, 22.0), 5.0, th.fond);
            p.rect_stroke(rect(12.0, 14.0, 126.0, 22.0), 5.0, Stroke::new(1.0, th.accent), egui::StrokeKind::Inside);
            p.text(f(20.0, 25.0), Align2::LEFT_CENTER, "•••••••••••••••", FontId::proportional(11.0), th.texte);
            p.rect_filled(rect(12.0, 46.0, 56.0, 22.0), 6.0, th.accent);
            p.text(f(40.0, 57.0), Align2::CENTER_CENTER, "Tester", FontId::proportional(11.0), th.texte_sur_accent);
            p.circle_filled(f(105.0, 57.0), 11.0, th.succes);
            p.text(f(105.0, 57.0), Align2::CENTER_CENTER, "✓", FontId::proportional(14.0), Color32::WHITE);
        }
    }
}

fn carte_etape(ui: &mut egui::Ui, th: &Theme, n: usize, titre: &str, texte: &str, contenu: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(th.carte).stroke(Stroke::new(1.0, th.bordure)).corner_radius(th.r(14)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 17.0, th.accent);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, (n + 1).to_string(), FontId::proportional(18.0), th.texte_sur_accent);
            dessin(ui, th, n);
            ui.vertical(|ui| {
                ui.label(RichText::new(titre).strong().size(15.0));
                ui.add(egui::Label::new(RichText::new(texte).color(th.faible).size(13.0)).wrap());
                contenu(ui);
            });
        });
    });
    ui.add_space(6.0);
}

/// La fenêtre du tutoriel. À appeler à chaque image.
pub fn fenetre(app: &mut App, ctx: &egui::Context) {
    if !app.tuto.ouvert {
        return;
    }
    let th = app.theme;
    let mut ouvert = true;
    let res = app.tuto.resultat.lock().ok().and_then(|r| r.clone());
    // clé acceptée : on l'enregistre (une fois) et on recharge la liste de NVIDIA
    if let Some(Resultat::Ok(_)) = &res {
        if !app.tuto.enregistree {
            app.tuto.enregistree = true;
            let c = cles::nettoyer(&app.tuto.cle);
            app.coffre.definir("nvidia", &c);
            app.tuto.cle.clear();
            app.reglages.provenance = "auto".into();
            app.sauver_reglages();
            app.nav_charger(ctx, "nvidia");
        }
    }
    egui::Window::new("Obtenir une clé NVIDIA gratuite").open(&mut ouvert).collapsible(false).order(egui::Order::Foreground).resizable(true).default_size([700.0, 680.0]).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Some(c) = app.tuto.raison {
                egui::Frame::new().fill(th.danger.gamma_multiply(0.15)).stroke(Stroke::new(1.0, th.danger)).corner_radius(th.r(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.label(RichText::new(format!("NVIDIA a refusé la clé (erreur {c}).")).strong().color(th.danger));
                    ui.label(RichText::new("Regarde la rubrique « Pourquoi ma clé est refusée ? » plus bas, ou génère une nouvelle clé avec les étapes ci-dessous.").size(12.5));
                });
                ui.add_space(6.0);
            }
            ui.label(RichText::new("Une clé NVIDIA, c'est gratuit et ça prend deux minutes.").size(15.0));
            ui.label(RichText::new("Crédits d'essai gratuits (le montant varie). Avec elle, Jarvis peut utiliser de très gros modèles hébergés par NVIDIA.").color(th.faible).size(13.0));
            ui.add_space(8.0);
            carte_etape(ui, &th, 0, "Ouvre build.nvidia.com", "Va sur build.nvidia.com et ouvre la page d'un modèle (par exemple un Nemotron).", |ui| {
                if bouton_primaire(ui, &th, "Ouvrir build.nvidia.com").clicked() {
                    crate::outils_pc::ouvrir_url(ADRESSE);
                }
            });
            carte_etape(ui, &th, 1, "Clique sur « Get API Key »", "Le bouton se trouve sur la page du modèle.", |_| {});
            carte_etape(ui, &th, 2, "Connecte-toi ou crée un compte", "Entre ton e-mail, puis connecte-toi ou crée un compte NVIDIA gratuit (pense à vérifier ton e-mail).", |_| {});
            carte_etape(ui, &th, 3, "Clique sur « Copy Key »", "La clé commence en général par nvapi-. Garde-la pour toi : elle donne accès à ton compte.", |_| {});
            carte_etape(ui, &th, 4, "Colle-la ici, puis teste", "Les espaces et guillemets autour de la clé sont retirés tout seuls.", |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut app.tuto.cle).password(true).hint_text("nvapi-…").desired_width(260.0).margin(egui::Margin::symmetric(8, 6)));
                    if r.changed() {
                        app.tuto.cle.retain(|c| !c.is_whitespace() && c != '"' && c != '\'');
                        app.tuto.enregistree = false;
                    }
                    let vide = app.tuto.cle.trim().is_empty();
                    let en_cours = res == Some(Resultat::EnCours);
                    if ui.add_enabled(!vide && !en_cours, egui::Button::new(RichText::new("Tester").strong()).corner_radius(th.r(8))).on_hover_text("Envoie un tout petit message (1 mot) pour vérifier la clé").clicked() {
                        let cle = cles::nettoyer(&app.tuto.cle);
                        let sortie = app.tuto.resultat.clone();
                        if let Ok(mut s) = sortie.lock() {
                            *s = Some(Resultat::EnCours);
                        }
                        let ctx2 = ctx.clone();
                        std::thread::spawn(move || {
                            let r = tester_cle(&cle);
                            if let Ok(mut s) = sortie.lock() {
                                *s = Some(r);
                            }
                            ctx2.request_repaint();
                        });
                    }
                });
                if !app.tuto.cle.is_empty() && !app.tuto.cle.starts_with("nvapi-") {
                    ui.label(RichText::new("Étonnant : une clé NVIDIA commence en général par nvapi-.").color(th.avert).size(12.0));
                }
                match &res {
                    Some(Resultat::EnCours) => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label("Test en cours…");
                        });
                    }
                    Some(Resultat::Ok(m)) => {
                        ui.label(RichText::new(format!("✓ {m} Elle est enregistrée (chiffrée sur ce PC).")).color(th.succes));
                    }
                    Some(Resultat::Refusee(c)) => {
                        ui.label(RichText::new(format!("✗ NVIDIA refuse cette clé (erreur {c}). Vois les causes possibles ci-dessous.")).color(th.danger));
                    }
                    Some(Resultat::Autre(m)) => {
                        ui.label(RichText::new(format!("✗ {m}")).color(th.danger));
                    }
                    None => {}
                }
            });
            ui.add_space(4.0);
            egui::CollapsingHeader::new(RichText::new("Pourquoi ma clé est refusée (403) ?").strong().size(15.0)).default_open(app.tuto.raison.is_some() || matches!(res, Some(Resultat::Refusee(_)))).show(ui, |ui| {
                for t in [
                    "La clé a été mal copiée ou contient des espaces (Studio les retire au collage).",
                    "Ton compte ou ton e-mail n'est pas encore vérifié.",
                    "Les crédits d'essai sont épuisés.",
                    "La clé a été révoquée ou a expiré : génère-en une nouvelle.",
                    "Ton organisation NVIDIA n'a pas accès aux « Public API Endpoints » : régénère la clé depuis ton organisation personnelle.",
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("•");
                        ui.add(egui::Label::new(t).wrap());
                    });
                }
            });
        });
    });
    if !ouvert {
        app.tuto.ouvert = false;
        app.tuto.raison = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_du_refus_nvidia() {
        assert_eq!(code_refus("NVIDIA a échoué : HTTP 403 (clé refusée) Forbidden"), Some(403));
        assert_eq!(code_refus("NVIDIA a échoué : HTTP 401 (clé refusée)"), Some(401));
        assert_eq!(code_refus("NVIDIA a échoué : HTTP 429 (trop de demandes)"), None);
        assert_eq!(code_refus("OpenAI a échoué : HTTP 401 (clé refusée)"), None);
    }

    #[test]
    fn ouverture_automatique_une_seule_fois() {
        let mut t = EtatTuto::default();
        t.erreur_nvidia(403);
        assert!(t.ouvert && t.raison == Some(403));
        t.ouvert = false;
        t.erreur_nvidia(403);
        assert!(!t.ouvert);
    }
}
