//! Rendu Markdown simple pour egui : titres, gras, italique, code en ligne, listes, blocs de code avec bouton « Copier ».

use eframe::egui::{self, Color32, FontId, RichText, TextFormat, text::LayoutJob};

use crate::themes::Theme;

enum Bloc<'a> {
    Para(&'a str),
    Titre(usize, &'a str),
    Puce(usize, String, &'a str),
    Code(String),
    Citation(&'a str),
    Tableau(Vec<Vec<String>>),
    Separateur,
}

fn cellules(ligne: &str) -> Vec<String> {
    let t = ligne.trim().trim_start_matches('|').trim_end_matches('|');
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn est_separateur_tableau(cases: &[String]) -> bool {
    !cases.is_empty() && cases.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

fn analyser(texte: &str) -> Vec<Bloc<'_>> {
    let mut blocs = Vec::new();
    let mut dans_code = false;
    let mut code = String::new();
    let mut tableau: Vec<Vec<String>> = Vec::new();
    for ligne in texte.lines() {
        if !dans_code && ligne.trim_start().starts_with('|') {
            let c = cellules(ligne);
            if !est_separateur_tableau(&c) {
                tableau.push(c);
            }
            continue;
        } else if !tableau.is_empty() {
            blocs.push(Bloc::Tableau(std::mem::take(&mut tableau)));
        }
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
        } else if let Some(r) = t.strip_prefix('>') {
            blocs.push(Bloc::Citation(r.trim_start()));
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
    if !tableau.is_empty() {
        blocs.push(Bloc::Tableau(tableau));
    }
    blocs
}

fn numero(t: &str) -> Option<(&str, &str)> {
    let i = t.find(". ")?;
    (i > 0 && i <= 3 && t[..i].chars().all(|c| c.is_ascii_digit())).then(|| (&t[..i], &t[i + 2..]))
}

/// Gras (**), italique (*), code en ligne (`) dans un seul texte qui passe à la ligne tout seul.
fn ligne_riche(texte: &str, taille: f32, couleur: Color32, gras_tout: bool, th: &Theme) -> LayoutJob {
    let mut job = LayoutJob::default();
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
        if !code && c == '[' && let Some((txt, url, fin)) = lien(&chars, i) {
            vider(&mut job, &mut tampon, gras, ital, code);
            job.append(&txt, 0.0, TextFormat { font_id: corps(taille, th), color: th.accent_txt, underline: egui::Stroke::new(1.0, th.accent_txt), ..Default::default() });
            if txt != url {
                job.append(&format!(" ({url})"), 0.0, TextFormat { font_id: corps(taille - 1.5, th), color: th.faible, ..Default::default() });
            }
            i = fin;
        } else if c == '`' {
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

/// Lien « [texte](adresse) » commençant à `debut` : (texte, adresse, indice après la parenthèse).
fn lien(chars: &[char], debut: usize) -> Option<(String, String, usize)> {
    let fin_txt = (debut + 1..chars.len()).find(|&k| chars[k] == ']')?;
    if chars.get(fin_txt + 1) != Some(&'(') {
        return None;
    }
    let fin_url = (fin_txt + 2..chars.len()).find(|&k| chars[k] == ')')?;
    let txt: String = chars[debut + 1..fin_txt].iter().collect();
    let url: String = chars[fin_txt + 2..fin_url].iter().collect();
    (!txt.is_empty() && !url.contains(char::is_whitespace)).then_some((txt, url, fin_url + 1))
}

/// Texte qui passe TOUJOURS à la ligne dans la largeur disponible (un mot trop long est coupé, jamais débordant).
fn texte_ligne(ui: &mut egui::Ui, job: LayoutJob) {
    ui.add(egui::Label::new(job).wrap());
}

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
                texte_ligne(ui, ligne_riche(&t, 15.0, th.texte, false, th));
            }
            Bloc::Titre(niveau, t) => {
                let taille = match niveau {
                    1 => 21.0,
                    2 => 18.5,
                    _ => 16.5,
                };
                ui.add_space(4.0);
                texte_ligne(ui, ligne_riche(t, taille, if th.effets_lumineux { th.accent_txt } else { th.texte }, true, th));
            }
            Bloc::Puce(indent, marque, t) => {
                let mut t = t.to_string();
                if !cur.is_empty() && dernier {
                    t.push_str(cur);
                }
                let job = ligne_riche(&t, 15.0, th.texte, false, th);
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0 + indent as f32 * 14.0);
                    ui.label(RichText::new(marque).color(th.accent_txt));
                    // le texte occupe EXACTEMENT la largeur restante : il passe à la ligne au lieu de déborder
                    let reste = ui.available_width().max(40.0);
                    ui.allocate_ui_with_layout(egui::vec2(reste, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_max_width(reste);
                        texte_ligne(ui, job);
                    });
                });
            }
            Bloc::Citation(t) => {
                let mut t = t.to_string();
                if !cur.is_empty() && dernier {
                    t.push_str(cur);
                }
                let r = egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 0, top: 2, bottom: 2 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    texte_ligne(ui, ligne_riche(&t, 15.0, th.faible, false, th));
                });
                let rc = r.response.rect;
                ui.painter().line_segment([egui::pos2(rc.left() + 2.0, rc.top()), egui::pos2(rc.left() + 2.0, rc.bottom())], egui::Stroke::new(3.0, th.bordure));
            }
            Bloc::Tableau(lignes) => {
                egui::Frame::new().fill(th.code).stroke(egui::Stroke::new(1.0, th.bordure)).corner_radius(8.0).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // un tableau large défile horizontalement DANS son cadre
                    egui::ScrollArea::horizontal().id_salt(("tableau", idx)).auto_shrink([false, true]).show(ui, |ui| {
                        egui::Grid::new(("grille", idx)).striped(true).spacing(egui::vec2(16.0, 4.0)).show(ui, |ui| {
                            for (k, l) in lignes.iter().enumerate() {
                                for c in l {
                                    ui.add(egui::Label::new(ligne_riche(c, 14.0, th.texte, k == 0, th)).extend());
                                }
                                ui.end_row();
                            }
                        });
                    });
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
                        // le code ne passe pas à la ligne : la barre de défilement horizontale reste DANS le cadre
                        egui::ScrollArea::horizontal().id_salt(("code", idx, code.len().min(8))).auto_shrink([false, true]).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(aff).font(FontId::monospace(13.5)).color(th.texte)).extend());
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
