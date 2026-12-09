//! Rendu Markdown simple pour egui : titres, gras, italique, code en ligne, listes, blocs de code avec bouton « Copier ».

use eframe::egui::{self, Color32, FontId, RichText, TextFormat, text::LayoutJob};

use crate::themes::Theme;

enum Bloc<'a> {
    Para(&'a str),
    Titre(usize, &'a str),
    Puce(usize, String, &'a str),
    Code(String),
    Separateur,
}

fn analyser(texte: &str) -> Vec<Bloc<'_>> {
    let mut blocs = Vec::new();
    let mut dans_code = false;
    let mut code = String::new();
    for ligne in texte.lines() {
        if ligne.trim_start().starts_with("```") {
            if dans_code {
                blocs.push(Bloc::Code(std::mem::take(&mut code)));
                dans_code = false;
            } else {
                dans_code = true;
            }
            continue;
        }
        if dans_code {
            if !code.is_empty() {
                code.push('\n');
            }
            code.push_str(ligne);
            continue;
        }
        let t = ligne.trim_start();
        let indent = (ligne.len() - t.len()) / 2;
        if t.is_empty() {
            continue;
        } else if t == "---" || t == "***" {
            blocs.push(Bloc::Separateur);
        } else if let Some(r) = t.strip_prefix("### ") {
            blocs.push(Bloc::Titre(3, r));
        } else if let Some(r) = t.strip_prefix("## ") {
            blocs.push(Bloc::Titre(2, r));
        } else if let Some(r) = t.strip_prefix("# ") {
            blocs.push(Bloc::Titre(1, r));
        } else if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("• ")) {
            blocs.push(Bloc::Puce(indent, "•".into(), r));
        } else if let Some((n, r)) = numero(t) {
            blocs.push(Bloc::Puce(indent, format!("{n}."), r));
        } else {
            blocs.push(Bloc::Para(ligne));
        }
    }
    if dans_code {
        blocs.push(Bloc::Code(code)); // bloc encore ouvert pendant le streaming
    }
    blocs
}

fn numero(t: &str) -> Option<(&str, &str)> {
    let i = t.find(". ")?;
    (i > 0 && i <= 3 && t[..i].chars().all(|c| c.is_ascii_digit())).then(|| (&t[..i], &t[i + 2..]))
}

/// Gras (**), italique (*), code en ligne (`) dans un seul texte qui passe à la ligne tout seul.
fn ligne_riche(texte: &str, taille: f32, couleur: Color32, gras_tout: bool, th: &Theme, ui: &egui::Ui) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let (mut gras, mut ital, mut code) = (false, false, false);
    let mut tampon = String::new();
    let chars: Vec<char> = texte.chars().collect();
    let mut i = 0;
    let vider = |job: &mut LayoutJob, tampon: &mut String, gras: bool, ital: bool, code: bool| {
        if tampon.is_empty() {
            return;
        }
        let mut f = TextFormat {
            font_id: if code { FontId::monospace(taille - 1.0) } else { corps(taille, th) },
            color: if code { th.accent_txt } else if gras || gras_tout { th.texte } else { couleur },
            italics: ital,
            ..Default::default()
        };
        if code {
            f.background = th.code;
        }
        if gras || gras_tout {
            // pas de police grasse dédiée : on éclaircit légèrement et on souligne l'effet par la couleur
            f.color = th.texte;
        }
        job.append(tampon, 0.0, f);
        tampon.clear();
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            vider(&mut job, &mut tampon, gras, ital, code);
            code = !code;
            i += 1;
        } else if !code && c == '*' && chars.get(i + 1) == Some(&'*') {
            vider(&mut job, &mut tampon, gras, ital, code);
            gras = !gras;
            i += 2;
        } else if !code && c == '*' && chars.get(i + 1).is_some_and(|n| !n.is_whitespace()) || !code && c == '*' && ital {
            vider(&mut job, &mut tampon, gras, ital, code);
            ital = !ital;
            i += 1;
        } else {
            tampon.push(c);
            i += 1;
        }
    }
    vider(&mut job, &mut tampon, gras, ital, code);
    job
}

/// Affiche un texte Markdown. `curseur` : ajoute un curseur clignotant à la fin (réponse en cours).
/// La police du texte des réponses : Georgia (empattements) pour « Neutre Claude », sinon Segoe UI.
fn corps(taille: f32, th: &Theme) -> FontId {
    if th.serif { FontId::new(taille + 1.0, egui::FontFamily::Name("serif".into())) } else { FontId::proportional(taille) }
}

fn curseur_texte(actif: bool, th: &Theme, temps: f64) -> &'static str {
    if !actif {
        ""
    } else if th.effets_lumineux && (temps * 2.6).sin() < 0.0 {
        " "
    } else {
        "▍"
    }
}

pub fn afficher(ui: &mut egui::Ui, texte: &str, th: &Theme, curseur: bool, temps: f64) {
    let cur = curseur_texte(curseur, th, temps);
    let blocs = analyser(texte);
    let n = blocs.len();
    for (idx, b) in blocs.into_iter().enumerate() {
        let dernier = idx + 1 == n;
        match b {
            Bloc::Para(t) => {
                let mut t = t.to_string();
                if !cur.is_empty() && dernier {
                    t.push_str(cur);
                }
                ui.label(ligne_riche(&t, 15.0, th.texte, false, th, ui));
            }
            Bloc::Titre(niveau, t) => {
                let taille = match niveau {
                    1 => 21.0,
                    2 => 18.5,
                    _ => 16.5,
                };
                ui.add_space(4.0);
                ui.label(ligne_riche(t, taille, if th.effets_lumineux { th.accent_txt } else { th.texte }, true, th, ui));
            }
            Bloc::Puce(indent, marque, t) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0 + indent as f32 * 14.0);
                    ui.label(RichText::new(marque).color(th.accent_txt));
                    let mut t = t.to_string();
                    if !cur.is_empty() && dernier {
                        t.push_str(cur);
                    }
                    ui.label(ligne_riche(&t, 15.0, th.texte, false, th, ui));
                });
            }
            Bloc::Separateur => {
                ui.separator();
            }
            Bloc::Code(code) => {
                egui::Frame::new()
                    .fill(th.code)
                    .stroke(egui::Stroke::new(1.0, th.bordure))
                    .corner_radius(10.0)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("code").color(th.faible).small());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("📋 Copier").clicked() {
                                    ui.ctx().copy_text(code.clone());
                                }
                            });
                        });
                        let mut aff = code.clone();
                        if !cur.is_empty() && dernier {
                            aff.push_str(cur);
                        }
                        egui::ScrollArea::horizontal().id_salt(("code", idx, code.len().min(8))).show(ui, |ui| {
                            ui.label(RichText::new(aff).font(FontId::monospace(13.5)).color(th.texte));
                        });
                    });
            }
        }
        ui.add_space(3.0);
    }
    if n == 0 && curseur {
        ui.label(RichText::new(cur).color(th.accent_txt));
    }
}
