//! Thèmes de Studio : les 23 thèmes de Jarvis (copie fidèle de barre\src\island_draw.rs, PRESETS : mêmes couleurs,
//! même décor animé, mêmes angles droits ou « verre ») + 2 thèmes propres à Studio.
//!
//! Chaque thème est calculé à partir de 3 couleurs (fond haut, fond bas, accent). Toute la palette (panneaux, bulles,
//! texte, accent lisible, badges…) en est dérivée, et le contraste est corrigé pour rester lisible (>= 4,5 : 1).
//! L'interface n'utilise AUCUNE couleur en dur : tout vient d'ici.

use eframe::egui::{self, Color32, CornerRadius, Stroke};

/// Données brutes d'un thème de Jarvis.
pub struct Preset {
    pub nom: &'static str,
    pub c0: [u8; 3],
    pub c1: [u8; 3],
    pub accent: [u8; 3],
    pub clair: bool,
    /// 0 aucun, 1 neige (Noël), 2 braises (Halloween), 3 éclats de givre, 4 pétales, 5 bulles, 6 étoiles, 7 grille néon.
    pub deco: u8,
    pub opaque: bool,
    pub carre: bool,
    pub verre: bool,
}

const fn p(nom: &'static str, c0: [u8; 3], c1: [u8; 3], accent: [u8; 3], clair: bool, deco: u8, opaque: bool, carre: bool, verre: bool) -> Preset {
    Preset { nom, c0, c1, accent, clair, deco, opaque, carre, verre }
}

/// Même ordre que PRESETS de Jarvis (l'indice « preset » de sa config), puis 2 thèmes de Studio.
pub const PRESETS: [Preset; 25] = [
    p("Nuit", [10, 10, 12], [26, 26, 32], [52, 199, 89], false, 0, false, false, false),
    p("Verre", [22, 24, 34], [44, 48, 66], [120, 180, 255], false, 0, false, false, false),
    p("Aurore", [18, 12, 44], [8, 74, 84], [110, 240, 190], false, 0, false, false, false),
    p("Océan", [4, 24, 54], [0, 86, 130], [90, 200, 250], false, 0, false, false, false),
    p("Forêt", [10, 32, 18], [38, 72, 36], [150, 225, 100], false, 0, false, false, false),
    p("Coucher de soleil", [72, 16, 52], [172, 72, 30], [255, 175, 70], false, 0, false, false, false),
    p("Bonbon", [92, 30, 102], [40, 62, 142], [255, 130, 210], false, 0, false, false, false),
    p("Néon", [6, 4, 14], [24, 6, 38], [0, 255, 210], false, 0, false, false, false),
    p("Clair", [248, 248, 252], [226, 230, 244], [10, 132, 255], true, 0, false, false, false),
    p("Café", [40, 28, 20], [74, 52, 36], [235, 180, 120], false, 0, false, false, false),
    p("Neutre", [36, 36, 38], [54, 54, 58], [152, 152, 160], false, 0, false, false, false),
    p("Pomme clair", [246, 246, 248], [234, 234, 239], [0, 113, 227], true, 0, false, false, false),
    p("Pomme sombre", [28, 28, 30], [44, 44, 46], [10, 132, 255], false, 0, false, false, false),
    p("Noël", [110, 14, 24], [14, 74, 40], [255, 210, 90], false, 1, false, false, false),
    p("Halloween", [24, 10, 34], [84, 32, 6], [255, 140, 20], false, 2, false, false, false),
    p("Glace", [226, 242, 252], [188, 218, 242], [0, 138, 206], true, 3, false, false, false),
    p("Sakura", [255, 232, 241], [246, 200, 220], [214, 64, 124], true, 4, false, false, false),
    p("Plage", [0, 92, 124], [18, 150, 158], [255, 214, 110], false, 5, false, false, false),
    p("Galaxie", [8, 6, 30], [44, 16, 78], [186, 146, 255], false, 6, false, false, false),
    p("Rétro 80", [26, 6, 46], [96, 12, 84], [255, 64, 196], false, 7, false, true, false),
    p("Noir total", [0, 0, 0], [10, 10, 12], [120, 160, 255], false, 0, true, false, false),
    p("Cristal", [252, 252, 254], [234, 238, 246], [0, 122, 255], true, 0, false, false, true),
    p("Graphite", [28, 28, 31], [46, 46, 52], [10, 132, 255], false, 0, false, false, true),
    // propres à Studio
    p("Studio néon (bleu nuit)", [14, 15, 31], [34, 22, 78], [34, 211, 238], false, 0, false, false, false),
    p("Studio clair", [246, 247, 251], [228, 232, 248], [8, 125, 160], true, 0, false, false, false),
];

/// Combien de thèmes viennent de Jarvis (les suivants sont propres à Studio).
pub const NB_JARVIS: usize = 23;
/// Le thème par défaut de Studio quand il n'a pas de thème Jarvis à suivre.
pub const DEFAUT_STUDIO: usize = NOIR;
/// « Neutre Claude » : clair, sombre, et « suivre le mode clair/sombre de Windows ».
pub const NEUTRE_CLAIR: usize = 25;
pub const NEUTRE_SOMBRE: usize = 26;
pub const NEUTRE_AUTO: usize = 27;
/// Les deux thèmes principaux : plats, neutres, sans dégradé ni lueur. « Noir » est le thème par défaut.
pub const NOIR: usize = 28;
pub const BLANC: usize = 29;
pub const TOTAL: usize = 30;
/// Thèmes mis en avant dans la galerie (section « Principaux »).
pub const PRINCIPAUX: [usize; 2] = [NOIR, BLANC];

#[derive(Clone, Copy)]
pub struct Theme {
    pub indice: usize,
    pub nom: &'static str,
    pub sombre: bool,
    pub carre: bool,
    pub verre: bool,
    pub opaque: bool,
    pub deco: u8,
    /// Rayon des coins (0 pour Rétro 80).
    pub rayon: u8,
    pub fond: Color32,
    pub fond2: Color32,
    /// Voile semi-transparent des panneaux (le dégradé du fond reste visible dessous).
    pub panneau: Color32,
    pub carte: Color32,
    pub carte_survol: Color32,
    pub bulle_user: Color32,
    pub texte_user: Color32,
    pub bulle_ia: Color32,
    pub texte: Color32,
    pub faible: Color32,
    pub accent: Color32,
    /// L'accent assez contrasté pour servir de texte, de lien ou de titre.
    pub accent_txt: Color32,
    pub texte_sur_accent: Color32,
    pub accent2: Color32,
    pub bordure: Color32,
    pub code: Color32,
    pub ombre: Color32,
    pub succes: Color32,
    pub avert: Color32,
    pub danger: Color32,
    pub libre_fond: Color32,
    pub libre_texte: Color32,
    pub secondaire: Color32,
    pub accent_survol: Color32,
    /// Néon, lueurs, pulsations : faux pour « Neutre Claude ».
    pub effets_lumineux: bool,
    pub degrades: bool,
    pub ombres_fortes: bool,
    /// Réponses de l assistant posées sur le fond, sans bulle.
    pub sans_bulle_ia: bool,
    /// Texte des réponses en police à empattements (Georgia).
    pub serif: bool,
    /// Largeur maximale de la colonne de lecture.
    pub colonne: f32,
    /// Thèmes « Noir » et « Blanc » : plats, sans aucun effet.
    pub plat: bool,
    /// Couleur du focus, de la sélection et des liens (bleu Apple pour Noir et Blanc, l'accent lisible sinon).
    pub focus: Color32,
}

// ------------------------------------------------------------ outils de couleur

fn c3(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn melange(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn lin(v: u8) -> f32 {
    let s = v as f32 / 255.0;
    if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

pub fn luminance(c: Color32) -> f32 {
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

pub fn contraste(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (h, l) = if la > lb { (la, lb) } else { (lb, la) };
    (h + 0.05) / (l + 0.05)
}

/// Compose une couleur semi-transparente sur un fond opaque.
pub fn composer(dessus: Color32, dessous: Color32) -> Color32 {
    let a = dessus.a() as f32 / 255.0;
    let m = |x: u8, y: u8| (x as f32 * a + y as f32 * (1.0 - a)).round() as u8;
    Color32::from_rgb(m(dessus.r(), dessous.r()), m(dessus.g(), dessous.g()), m(dessus.b(), dessous.b()))
}

/// Pousse `c` vers le blanc ou le noir jusqu'à ce que son contraste avec TOUTES les surfaces soit >= `min`.
fn ajuster(c: Color32, surfaces: &[Color32], vers_clair: bool, min: f32) -> Color32 {
    let cible = if vers_clair { Color32::WHITE } else { Color32::BLACK };
    let mut c = c;
    for _ in 0..40 {
        if surfaces.iter().all(|s| contraste(c, *s) >= min) {
            return c;
        }
        c = melange(c, cible, 0.06);
    }
    c
}

/// Rend un FOND plus sombre (ou plus clair) jusqu'à ce que `texte` y soit lisible.
fn adapter_fond(f: Color32, texte: Color32, vers_sombre: bool, min: f32) -> Color32 {
    let cible = if vers_sombre { Color32::BLACK } else { Color32::WHITE };
    let mut f = f;
    for _ in 0..40 {
        if contraste(texte, f) >= min {
            return f;
        }
        f = melange(f, cible, 0.06);
    }
    f
}

impl Theme {
    pub fn depuis(indice: usize) -> Theme {
        match indice {
            NEUTRE_CLAIR => Theme::neutre(false, NEUTRE_CLAIR),
            NEUTRE_SOMBRE => Theme::neutre(true, NEUTRE_SOMBRE),
            NOIR => Theme::plat(true, NOIR),
            BLANC => Theme::plat(false, BLANC),
            NEUTRE_AUTO => {
                let mut t = Theme::neutre(windows_sombre(), NEUTRE_AUTO);
                t.nom = "Neutre Claude (suivre Windows)";
                t
            }
            i => Theme::depuis_preset(i),
        }
    }

    fn depuis_preset(indice: usize) -> Theme {
        let i = indice.min(PRESETS.len() - 1);
        let pr = &PRESETS[i];
        let clair = pr.clair;
        let (blanc, noir) = (Color32::WHITE, Color32::BLACK);
        let c0 = c3(pr.c0);
        let c1 = c3(pr.c1);
        let acc = c3(pr.accent);

        let texte = if clair { melange(c3([22, 26, 38]), c0, 0.04) } else { melange(blanc, c0, 0.05) };
        // le dégradé du fond : les deux extrémités doivent garder le texte lisible
        let fond = adapter_fond(c0, texte, !clair, 7.0);
        let fond2 = adapter_fond(melange(c0, c1, 0.9), texte, !clair, 7.0);
        let milieu = melange(fond, fond2, 0.5);
        let opaque = pr.opaque;
        let fond2 = if opaque { fond } else { fond2 };

        let panneau = if clair { Color32::from_rgba_unmultiplied(255, 255, 255, 120) } else { Color32::from_rgba_unmultiplied(0, 0, 0, 100) };
        let pan_h = composer(panneau, fond);
        let pan_b = composer(panneau, fond2);

        let carte = if clair { melange(milieu, blanc, 0.62) } else { melange(milieu, blanc, 0.09) };
        let carte_survol = if clair { melange(milieu, blanc, 0.8) } else { melange(milieu, blanc, 0.16) };
        let bulle_ia = if clair { melange(milieu, blanc, 0.82) } else { melange(milieu, blanc, 0.06) };
        let code = if clair { melange(milieu, noir, 0.07) } else { melange(milieu, noir, 0.45) };
        let surfaces = [fond, fond2, pan_h, pan_b, carte, carte_survol, bulle_ia, code];

        let faible = ajuster(melange(texte, milieu, 0.42), &surfaces, !clair, 4.6);
        let accent_txt = ajuster(acc, &surfaces, !clair, 4.6);
        let bordure = melange(milieu, texte, if clair { 0.16 } else { 0.2 });
        let accent2 = ajuster(melange(acc, texte, 0.45), &surfaces, !clair, 4.6);

        // bulle de l'utilisateur : l'accent, assombri ou éclairci, avec un texte noir ou blanc
        let mut bulle_user = if clair { melange(acc, blanc, 0.78) } else { melange(acc, fond, 0.55) };
        let texte_user = if clair { noir } else { blanc };
        for _ in 0..40 {
            if contraste(texte_user, bulle_user) >= 7.0 {
                break;
            }
            bulle_user = melange(bulle_user, if clair { blanc } else { noir }, 0.06);
        }
        let texte_sur_accent = if contraste(noir, acc) >= contraste(blanc, acc) { noir } else { blanc };

        let (succes, avert, danger) = if clair {
            ([14, 120, 64], [150, 92, 0], [190, 24, 44])
        } else {
            ([84, 220, 140], [250, 192, 72], [255, 108, 120])
        };
        let ajuster_s = |c: [u8; 3]| ajuster(c3(c), &surfaces, !clair, 4.6);

        Theme {
            indice: i,
            nom: pr.nom,
            sombre: !clair,
            carre: pr.carre,
            verre: pr.verre,
            opaque,
            deco: pr.deco,
            rayon: if pr.carre { 0 } else { 14 },
            fond,
            fond2,
            panneau,
            carte,
            carte_survol,
            bulle_user,
            texte_user,
            bulle_ia,
            texte,
            faible,
            accent: acc,
            accent_txt,
            texte_sur_accent,
            accent2,
            bordure,
            code,
            ombre: Color32::from_rgba_unmultiplied(0, 0, 0, if clair { 38 } else { 110 }),
            succes: ajuster_s(succes),
            avert: ajuster_s(avert),
            danger: ajuster_s(danger),
            libre_fond: Color32::from_rgb(176, 22, 38),
            libre_texte: Color32::from_rgb(255, 255, 255),
            secondaire: ajuster(melange(texte, faible, 0.5), &surfaces, !clair, 4.6),
            accent_survol: melange(acc, texte, 0.2),
            effets_lumineux: true,
            degrades: !opaque,
            ombres_fortes: true,
            sans_bulle_ia: false,
            serif: false,
            colonne: 860.0,
            plat: false,
            focus: accent_txt,
        }
    }

    pub fn r(&self, n: u8) -> CornerRadius {
        if self.carre { CornerRadius::ZERO } else { CornerRadius::same(n) }
    }

    pub fn ombre_douce(&self, flou: u8) -> egui::Shadow {
        if !self.ombres_fortes {
            return egui::Shadow::NONE;
        }
        egui::Shadow { offset: [0, (flou / 3) as i8], blur: flou, spread: 0, color: self.ombre }
    }

    /// Applique le thème aux couleurs et aux styles d'egui (champs, boutons, barres de défilement, sélection, liens).
    pub fn appliquer(&self, ctx: &egui::Context) {
        let mut v = if self.sombre { egui::Visuals::dark() } else { egui::Visuals::light() };
        let milieu = melange(self.fond, self.fond2, 0.5);
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = if self.plat { self.carte } else { melange(milieu, if self.sombre { Color32::BLACK } else { Color32::WHITE }, 0.25) };
        v.window_stroke = Stroke::new(1.0, self.bordure);
        v.window_corner_radius = self.r(16);
        v.window_shadow = self.ombre_douce(30);
        v.popup_shadow = self.ombre_douce(20);
        v.extreme_bg_color = self.code;
        v.faint_bg_color = self.carte;
        v.hyperlink_color = self.accent_txt;
        v.warn_fg_color = self.avert;
        v.error_fg_color = self.danger;
        let sel = if self.plat { self.focus } else { self.accent };
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(sel.r(), sel.g(), sel.b(), 90);
        v.selection.stroke = Stroke::new(1.0, if self.plat { self.focus } else { self.accent_txt });
        v.override_text_color = None;
        let rad = self.r(10);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = rad;
        }
        v.widgets.noninteractive.bg_fill = self.carte;
        v.widgets.noninteractive.weak_bg_fill = self.carte;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.bordure);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.texte);
        v.widgets.inactive.bg_fill = self.carte;
        v.widgets.inactive.weak_bg_fill = self.carte;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.bordure);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.texte);
        v.widgets.hovered.bg_fill = self.carte_survol;
        v.widgets.hovered.weak_bg_fill = self.carte_survol;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, if self.plat { self.bordure } else { self.accent });
        v.widgets.hovered.fg_stroke = Stroke::new(1.5, self.texte);
        v.widgets.hovered.expansion = if self.plat { 0.0 } else { 1.0 };
        v.widgets.active.bg_fill = self.accent;
        v.widgets.active.weak_bg_fill = Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), 70);
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.5, self.texte);
        v.widgets.open.bg_fill = self.carte_survol;
        v.widgets.open.weak_bg_fill = self.carte_survol;
        v.widgets.open.fg_stroke = Stroke::new(1.0, self.texte);
        ctx.set_visuals(v);
        ctx.global_style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(14.0, 7.0);
            s.spacing.interact_size.y = 30.0;
            s.spacing.scroll.foreground_color = false;
            s.spacing.scroll.bar_width = 8.0;
            s.spacing.scroll.floating = true;
            s.spacing.scroll.handle_min_length = 36.0;
            s.visuals.widgets.inactive.bg_fill = self.accent2.gamma_multiply(0.55);
            s.visuals.widgets.hovered.bg_fill = self.accent_txt;
            s.visuals.widgets.active.bg_fill = self.accent;
            s.visuals.widgets.inactive.weak_bg_fill = self.carte;
            s.visuals.widgets.hovered.weak_bg_fill = self.carte_survol;
        });
    }

    /// Les mêmes couleurs de fond en dégradé vertical, à peindre derrière tout.
    pub fn peindre_fond(&self, p: &egui::Painter, r: egui::Rect) {
        if !self.degrades {
            p.rect_filled(r, 0.0, self.fond);
            return;
        }
        let mut m = egui::Mesh::default();
        let (h, b) = (self.fond, self.fond2);
        m.colored_vertex(r.left_top(), h);
        m.colored_vertex(r.right_top(), h);
        m.colored_vertex(r.right_bottom(), b);
        m.colored_vertex(r.left_bottom(), b);
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        p.add(egui::Shape::mesh(m));
    }

    /// Le décor animé du thème (neige, étoiles, pétales…), très discret, derrière le contenu.
    pub fn peindre_decor(&self, p: &egui::Painter, r: egui::Rect, t: f64) {
        if self.deco == 0 || r.width() < 10.0 {
            return;
        }
        let a = |c: Color32, al: f32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (al * 255.0) as u8);
        let (w, h) = (r.width(), r.height());
        let hash = |i: u32, k: u32| -> f32 { ((i.wrapping_mul(2654435761).wrapping_add(k.wrapping_mul(40503)) >> 8) & 0xFFFF) as f32 / 65535.0 };
        let p2 = p.with_clip_rect(r);
        match self.deco {
            1 | 3 | 4 | 2 => {
                let n = if self.deco == 1 { 60 } else { 34 };
                for i in 0..n {
                    let vit = 0.03 + hash(i, 1) * 0.05;
                    let rise = self.deco == 2;
                    let mut y = ((t as f32 * vit + hash(i, 2)) % 1.0 + 1.0) % 1.0;
                    if rise {
                        y = 1.0 - y;
                    }
                    let x = hash(i, 3) * w + ((t as f32 * 0.7 + i as f32).sin() * 14.0);
                    let pos = egui::pos2(r.left() + x, r.top() + y * h);
                    let taille = 1.5 + hash(i, 4) * 3.0;
                    match self.deco {
                        1 => { p2.circle_filled(pos, taille, a(self.texte, 0.28)); }
                        2 => { p2.circle_filled(pos, taille, a(self.accent, 0.28)); }
                        3 => {
                            let d = taille * 2.2;
                            p2.add(egui::Shape::convex_polygon(
                                vec![pos + egui::vec2(0.0, -d), pos + egui::vec2(d * 0.6, 0.0), pos + egui::vec2(0.0, d), pos + egui::vec2(-d * 0.6, 0.0)],
                                a(self.accent, 0.20),
                                Stroke::NONE,
                            ));
                        }
                        _ => { p2.add(egui::Shape::ellipse_filled(pos, egui::vec2(taille * 2.0, taille * 1.2), a(self.accent, 0.28))); }
                    };
                }
            }
            5 => {
                for i in 0..22 {
                    let y = 1.0 - ((t as f32 * (0.04 + hash(i, 1) * 0.05) + hash(i, 2)) % 1.0);
                    let x = hash(i, 3) * w + ((t as f32 + i as f32).sin() * 8.0);
                    p2.circle_stroke(egui::pos2(r.left() + x, r.top() + y * h), 3.0 + hash(i, 4) * 7.0, Stroke::new(1.0, a(self.accent, 0.3)));
                }
            }
            6 => {
                for i in 0..70 {
                    let tw = ((t as f32 * (0.6 + hash(i, 1)) + i as f32).sin() * 0.5 + 0.5) * 0.5;
                    p2.circle_filled(egui::pos2(r.left() + hash(i, 2) * w, r.top() + hash(i, 3) * h), 0.8 + hash(i, 4) * 1.4, a(self.texte, 0.1 + tw));
                }
                let f = (t as f32 * 0.12) % 1.0;
                let d = egui::pos2(r.left() + w * (0.15 + f * 0.8), r.top() + h * (0.05 + f * 0.4));
                p2.line_segment([d, d - egui::vec2(60.0, 30.0)], Stroke::new(1.5, a(self.accent, 0.5 * (1.0 - f))));
            }
            _ => {
                // 7 : grille néon en perspective
                let hor = r.top() + h * 0.72;
                for k in 0..9 {
                    let y = hor + (h * 0.28) * ((k as f32 + (t as f32 * 0.6) % 1.0) / 9.0).powi(2);
                    p2.line_segment([egui::pos2(r.left(), y), egui::pos2(r.right(), y)], Stroke::new(1.0, a(self.accent, 0.22)));
                }
                for k in -8..=8 {
                    let bas = r.center().x + k as f32 * w * 0.12;
                    let haut = r.center().x + k as f32 * w * 0.02;
                    p2.line_segment([egui::pos2(haut, hor), egui::pos2(bas, r.bottom())], Stroke::new(1.0, a(self.accent, 0.22)));
                }
            }
        }
    }
}

pub fn nom_de(indice: usize) -> &'static str {
    Theme::depuis(indice).nom
}

// ------------------------------------------------------------ la barre de titre Windows

/// Accorde la barre de titre Windows au thème (mode sombre, couleur de légende, couleur du texte).
pub fn barre_de_titre(th: &Theme) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let titre: Vec<u16> = "Jarvis Studio".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = FindWindowW(std::ptr::null(), titre.as_ptr());
        if h.is_null() {
            return;
        }
        let colorref = |c: Color32| (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16);
        let sombre: i32 = th.sombre as i32;
        DwmSetWindowAttribute(h, 20, &sombre as *const i32 as *const _, 4);
        let legende = colorref(melange(th.fond, if th.sombre { Color32::BLACK } else { Color32::WHITE }, 0.25));
        let texte = colorref(th.texte);
        let bord = colorref(th.bordure);
        DwmSetWindowAttribute(h, 35, &legende as *const u32 as *const _, 4);
        DwmSetWindowAttribute(h, 36, &texte as *const u32 as *const _, 4);
        DwmSetWindowAttribute(h, 34, &bord as *const u32 as *const _, 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le texte doit rester lisible (>= 4,5 : 1) sur toutes les surfaces de chacun des thèmes.
    #[test]
    fn contrastes_de_tous_les_themes() {
        let mut echecs = Vec::new();
        for i in 0..TOTAL {
            let t = Theme::depuis(i);
            let pan_h = composer(t.panneau, t.fond);
            let pan_b = composer(t.panneau, t.fond2);
            let surfaces = [("fond", t.fond), ("fond2", t.fond2), ("panneau haut", pan_h), ("panneau bas", pan_b), ("carte", t.carte), ("bulle IA", t.bulle_ia), ("code", t.code)];
            let mut verif = |nom: &str, a: Color32, b: Color32, min: f32| {
                let c = contraste(a, b);
                if c < min {
                    echecs.push(format!("{} : {nom} = {c:.2}", t.nom));
                }
            };
            for (n, s) in surfaces {
                verif(&format!("texte/{n}"), t.texte, s, 4.5);
                verif(&format!("faible/{n}"), t.faible, s, 4.5);
                verif(&format!("accent_txt/{n}"), t.accent_txt, s, 4.5);
                verif(&format!("succes/{n}"), t.succes, s, 4.5);
                verif(&format!("avert/{n}"), t.avert, s, 4.5);
                verif(&format!("danger/{n}"), t.danger, s, 4.5);
            }
            verif("texte_user/bulle_user", t.texte_user, t.bulle_user, 4.5);
            verif("texte_sur_accent/accent", t.texte_sur_accent, t.accent, 4.5);
            verif("libre", t.libre_texte, t.libre_fond, 4.5);
        }
        assert!(echecs.is_empty(), "contrastes insuffisants :\n{}", echecs.join("\n"));
    }
}

// ------------------------------------------------------------ Neutre Claude (sobre, plat, chaleureux)

fn hx(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8 & 0xFF, v as u8)
}

/// Windows est-il en mode sombre pour les applications ? (HKCU\...\Themes\Personalize\AppsUseLightTheme)
pub fn windows_sombre() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let chemin: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize".encode_utf16().chain(Some(0)).collect();
    let nom: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain(Some(0)).collect();
    let mut val: u32 = 1;
    let mut taille: u32 = 4;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, chemin.as_ptr(), nom.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut val as *mut u32 as *mut _, &mut taille) };
    r == 0 && val == 0
}

impl Theme {
    fn neutre(sombre: bool, indice: usize) -> Theme {
        // palette fixe de la demande ; les couleurs de texte passent quand même par le contrôle de contraste
        let (fond, lateral, surface, survol, bord, texte, second, discret, accent, acc_surv, bulle, code) = if sombre {
            (0x262624, 0x1F1E1D, 0x30302E, 0x3A3A37, 0x3E3E38, 0xFAF9F5, 0xC2C0B6, 0x9C9A92, 0xD97757, 0xC6613F, 0x141413, 0x1F1E1D)
        } else {
            (0xFAF9F5, 0xF5F4ED, 0xFFFFFF, 0xF0EEE6, 0xE8E6DC, 0x141413, 0x3D3D3A, 0x73726C, 0xC96442, 0xD97757, 0xF0EEE6, 0xF5F4ED)
        };
        let (fond, lateral, surface, survol, bord, texte, second, discret, accent, acc_surv, bulle, code) =
            (hx(fond), hx(lateral), hx(surface), hx(survol), hx(bord), hx(texte), hx(second), hx(discret), hx(accent), hx(acc_surv), hx(bulle), hx(code));
        let surfaces = [fond, lateral, surface, survol, bulle, code];
        let vers_clair = sombre;
        let encre = hx(0x141413);
        let (nom, _) = if sombre { ("Neutre Claude (sombre)", 0) } else { ("Neutre Claude (clair)", 0) };
        Theme {
            indice,
            nom,
            sombre,
            carre: false,
            verre: false,
            opaque: true,
            deco: 0,
            rayon: 16,
            fond,
            fond2: fond,
            panneau: lateral,
            carte: surface,
            carte_survol: survol,
            bulle_user: bulle,
            texte_user: texte,
            bulle_ia: fond,
            texte,
            faible: ajuster(discret, &surfaces, vers_clair, 4.6),
            accent,
            accent_txt: ajuster(accent, &surfaces, vers_clair, 4.6),
            texte_sur_accent: if contraste(encre, accent) >= contraste(Color32::WHITE, accent) { encre } else { Color32::WHITE },
            accent2: ajuster(second, &surfaces, vers_clair, 4.6),
            bordure: bord,
            code,
            ombre: Color32::from_rgba_unmultiplied(0, 0, 0, if sombre { 60 } else { 18 }),
            succes: ajuster(if sombre { hx(0x7FC99A) } else { hx(0x2F7D4F) }, &surfaces, vers_clair, 4.6),
            avert: ajuster(if sombre { hx(0xE5B567) } else { hx(0x8A5A12) }, &surfaces, vers_clair, 4.6),
            danger: ajuster(if sombre { hx(0xE98B83) } else { hx(0xB4372B) }, &surfaces, vers_clair, 4.6),
            libre_fond: Color32::from_rgb(176, 22, 38),
            libre_texte: Color32::WHITE,
            secondaire: ajuster(second, &surfaces, vers_clair, 4.6),
            accent_survol: acc_surv,
            effets_lumineux: false,
            degrades: false,
            ombres_fortes: false,
            sans_bulle_ia: true,
            serif: true,
            colonne: 740.0,
            plat: false,
            focus: ajuster(accent, &surfaces, vers_clair, 4.6),
        }
    }
}

// ------------------------------------------------------------ Noir et Blanc (neutres, totalement plats, façon Apple)

impl Theme {
    fn plat(sombre: bool, indice: usize) -> Theme {
        // (fond, latéral, carte, survol, bordure, texte, secondaire, discret, accent des boutons, texte du bouton, survol du bouton, lien, code)
        let (fond, lateral, carte, survol, bord, texte, second, discret, bouton, sur_bouton, bouton_surv, lien, code) = if sombre {
            (0x161617, 0x1C1C1E, 0x232325, 0x2C2C2E, 0x38383A, 0xF5F5F7, 0xA1A1A6, 0x6E6E73, 0xF5F5F7, 0x000000, 0xFFFFFF, 0x0A84FF, 0x1C1C1E)
        } else {
            (0xFFFFFF, 0xF5F5F7, 0xFFFFFF, 0xF2F2F7, 0xD2D2D7, 0x1D1D1F, 0x6E6E73, 0x86868B, 0x1D1D1F, 0xFFFFFF, 0x3A3A3C, 0x007AFF, 0xF5F5F7)
        };
        let (fond, lateral, carte, survol, bord, texte, second, discret, bouton, sur_bouton, bouton_surv, lien, code) = (
            hx(fond), hx(lateral), hx(carte), hx(survol), hx(bord), hx(texte), hx(second), hx(discret), hx(bouton), hx(sur_bouton), hx(bouton_surv), hx(lien), hx(code),
        );
        let bulle = if sombre { survol } else { hx(0xF2F2F7) };
        let surfaces = [fond, lateral, carte, survol, bulle, code];
        let vers_clair = sombre;
        let (ok, danger, avert) = if sombre { (0x30D158, 0xFF453A, 0xFF9F0A) } else { (0x34C759, 0xFF3B30, 0xFF9500) };
        let lien = ajuster(lien, &surfaces, vers_clair, 4.6);
        Theme {
            indice,
            nom: if sombre { "Noir" } else { "Blanc" },
            sombre,
            carre: false,
            verre: false,
            opaque: true,
            deco: 0,
            rayon: 12,
            fond,
            fond2: fond,
            panneau: lateral,
            carte,
            carte_survol: survol,
            bulle_user: bulle,
            texte_user: texte,
            bulle_ia: fond,
            texte,
            faible: ajuster(discret, &surfaces, vers_clair, 4.6),
            accent: bouton,
            accent_txt: lien,
            texte_sur_accent: sur_bouton,
            accent2: ajuster(second, &surfaces, vers_clair, 4.6),
            bordure: bord,
            code,
            ombre: Color32::TRANSPARENT,
            succes: ajuster(hx(ok), &surfaces, vers_clair, 4.6),
            avert: ajuster(hx(avert), &surfaces, vers_clair, 4.6),
            danger: ajuster(hx(danger), &surfaces, vers_clair, 4.6),
            libre_fond: Color32::from_rgb(176, 22, 38),
            libre_texte: Color32::WHITE,
            secondaire: ajuster(second, &surfaces, vers_clair, 4.6),
            accent_survol: bouton_surv,
            effets_lumineux: false,
            degrades: false,
            ombres_fortes: false,
            sans_bulle_ia: true,
            serif: false,
            colonne: 820.0,
            plat: true,
            focus: lien,
        }
    }
}
