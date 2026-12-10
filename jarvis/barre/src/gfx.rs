//! Dessin : couleurs, texte (polices Windows), formes, flou, icônes météo, envoi à l'écran.

use std::f32::consts::PI;
use std::ptr::null_mut;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke, StrokeDash, Transform,
};
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, HICON, ICONINFO, ULW_ALPHA, UpdateLayeredWindow,
};

use crate::backdrop::Backdrop;

// ---------- Couleurs ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

pub const WHITE: Rgba = Rgba(1.0, 1.0, 1.0, 1.0);

impl Rgba {
    pub fn rgb8(r: u8, g: u8, b: u8) -> Rgba {
        Rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }
    pub fn from(c: [u8; 3]) -> Rgba {
        Self::rgb8(c[0], c[1], c[2])
    }
    pub fn a(self, a: f32) -> Rgba {
        Rgba(self.0, self.1, self.2, self.3 * a)
    }
    pub fn mix(self, o: Rgba, t: f32) -> Rgba {
        Rgba(
            self.0 + (o.0 - self.0) * t,
            self.1 + (o.1 - self.1) * t,
            self.2 + (o.2 - self.2) * t,
            self.3 + (o.3 - self.3) * t,
        )
    }
    pub fn color(self) -> Color {
        let c = |v: f32| v.clamp(0.0, 1.0);
        Color::from_rgba(c(self.0), c(self.1), c(self.2), c(self.3)).unwrap_or(Color::BLACK)
    }
}

pub struct Theme {
    pub dark: bool,
    pub fg: Rgba,
    pub fg2: Rgba,
    pub fg3: Rgba,
    pub sep: Rgba,
    pub track: Rgba,
    pub tint: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub sun: Rgba,
    pub moon: Rgba,
    pub cloud: Rgba,
    pub rain: Rgba,
    pub snow: Rgba,
    pub gamma: f32,
    /// Thème « plat » (Noir, Blanc) : ni dégradé, ni lueur, ni halo, ni ombre.
    pub plat: bool,
}

impl Theme {
    pub fn new(dark: bool, accent: [u8; 3], opacity: f32) -> Theme {
        let accent = Rgba::from(accent);
        let o = opacity.clamp(0.0, 1.0);
        if dark {
            Theme {
                dark,
                fg: Rgba(1.0, 1.0, 1.0, 0.96),
                fg2: Rgba(1.0, 1.0, 1.0, 0.64),
                fg3: Rgba(1.0, 1.0, 1.0, 0.40),
                sep: Rgba(1.0, 1.0, 1.0, 0.12),
                track: Rgba(1.0, 1.0, 1.0, 0.16),
                tint: Rgba::rgb8(24, 24, 28).a(0.12 + 0.8 * o),
                border: Rgba(1.0, 1.0, 1.0, 0.18),
                accent,
                sun: Rgba::rgb8(255, 204, 0),
                moon: Rgba::rgb8(232, 232, 242),
                cloud: Rgba::rgb8(238, 239, 244),
                rain: Rgba::rgb8(100, 200, 255),
                snow: WHITE,
                gamma: 0.8,
                plat: false,
            }
        } else {
            let ink = Rgba(0.08, 0.08, 0.10, 1.0);
            Theme {
                dark,
                fg: ink.a(0.92),
                fg2: ink.a(0.60),
                fg3: ink.a(0.38),
                sep: Rgba(0.0, 0.0, 0.0, 0.09),
                track: Rgba(0.0, 0.0, 0.0, 0.10),
                tint: Rgba::rgb8(250, 250, 252).a(0.38 + 0.6 * o),
                border: Rgba(1.0, 1.0, 1.0, 0.6),
                accent,
                sun: Rgba::rgb8(255, 176, 0),
                moon: Rgba::rgb8(150, 150, 170),
                cloud: Rgba::rgb8(172, 176, 188),
                rain: Rgba::rgb8(10, 132, 255),
                snow: Rgba::rgb8(120, 170, 230),
                gamma: 1.0,
                plat: false,
            }
        }
    }
}

impl Theme {
    /// Thèmes plats « Noir » et « Blanc » : palette neutre façon Apple, aucun effet.
    pub fn plat(dark: bool, accent: [u8; 3]) -> Theme {
        let mut t = Theme::new(dark, accent, 1.0);
        let hx = |v: u32| Rgba::rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        t.plat = true;
        if dark {
            t.fg = hx(0xF5F5F7);
            t.fg2 = hx(0xA1A1A6);
            t.fg3 = hx(0x6E6E73);
            t.sep = hx(0x38383A);
            t.border = hx(0x38383A);
            t.track = hx(0x2C2C2E);
            t.tint = hx(0x232325);
            t.gamma = 1.0;
        } else {
            t.fg = hx(0x1D1D1F);
            t.fg2 = hx(0x6E6E73);
            t.fg3 = hx(0x86868B);
            t.sep = hx(0xD2D2D7);
            t.border = hx(0xD2D2D7);
            t.track = hx(0xF2F2F7);
            t.tint = hx(0xFFFFFF);
        }
        t
    }
}

pub fn paint<'a>(c: Rgba) -> Paint<'a> {
    let mut p = Paint::default();
    p.set_color(c.color());
    p.anti_alias = true;
    p
}

// ---------- Texte ----------

#[derive(Clone, Copy)]
pub enum Wt {
    Light = 0,
    Regular = 1,
    Semibold = 2,
}

pub const FONT_NAMES: [&str; 9] = ["Segoe UI", "Bahnschrift", "Comic Sans", "Consolas", "Georgia", "Trebuchet", "Verdana", "Segoe Print", "Arial"];

pub struct Fonts {
    f: Vec<FontVec>,
    /// Numéro unique de ce jeu de polices (clé du cache des lettres).
    id: u32,
}

/// Numéro du prochain jeu de polices chargé.
static FONTS_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn fonts_id() -> u32 {
    FONTS_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Une lettre déjà dessinée : décalage de son coin par rapport au point d'origine arrondi,
/// taille et couverture (0 à 255, gamma déjà appliqué).
struct Glyphe {
    dx: i32,
    dy: i32,
    w: i32,
    h: i32,
    cov: Vec<u8>,
}

/// Clé du cache : (polices, graisse, lettre, taille, décalage au quart de pixel, gamma).
type CleGlyphe = (u32, u8, u16, u32, u8, u32);

thread_local! {
    /// Lettres déjà dessinées : on ne recalcule plus leurs courbes à chaque image (le plus lent du dessin).
    static GLYPHES: std::cell::RefCell<std::collections::HashMap<CleGlyphe, Glyphe>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Au-delà, on vide le cache (environ 1 à 2 Mo au plus).
const GLYPHES_MAX: usize = 6000;

impl Fonts {
    pub fn load() -> Option<Fonts> {
        let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
        let pick = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| std::fs::read(dir.join(n)).ok().and_then(|b| FontVec::try_from_vec(b).ok()))
        };
        Some(Fonts {
            f: vec![
                pick(&["segoeuil.ttf", "segoeuisl.ttf", "segoeui.ttf", "arial.ttf"])?,
                pick(&["segoeui.ttf", "arial.ttf"])?,
                pick(&["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf", "arial.ttf"])?,
            ],
            id: fonts_id(),
        })
    }

    /// Police choisie pour la Dynamic Island (voir FONT_NAMES). Graisse manquante : Segoe UI.
    pub fn load_family(i: usize) -> Option<Fonts> {
        const FILES: [[&str; 3]; 9] = [
            ["segoeuil.ttf", "segoeui.ttf", "seguisb.ttf"],
            ["bahnschrift.ttf", "bahnschrift.ttf", "bahnschrift.ttf"],
            ["comic.ttf", "comic.ttf", "comicbd.ttf"],
            ["consola.ttf", "consola.ttf", "consolab.ttf"],
            ["georgia.ttf", "georgia.ttf", "georgiab.ttf"],
            ["trebuc.ttf", "trebuc.ttf", "trebucbd.ttf"],
            ["verdana.ttf", "verdana.ttf", "verdanab.ttf"],
            ["segoepr.ttf", "segoepr.ttf", "segoeprb.ttf"],
            ["arial.ttf", "arial.ttf", "arialbd.ttf"],
        ];
        let base = Fonts::load()?;
        let Some(files) = FILES.get(i).filter(|_| i > 0) else { return Some(base) };
        let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
        let mut f = base.f;
        for (k, name) in files.iter().enumerate() {
            if let Some(v) = std::fs::read(dir.join(name)).ok().and_then(|b| FontVec::try_from_vec(b).ok()) {
                f[k] = v;
            }
        }
        Some(Fonts { f, id: fonts_id() })
    }

    /// Police d'icônes de Windows 11 (Segoe Fluent Icons), sinon Segoe MDL2 Assets. None = absente.
    pub fn icons() -> Option<&'static Fonts> {
        static F: std::sync::OnceLock<Option<Fonts>> = std::sync::OnceLock::new();
        F.get_or_init(|| {
            let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
            let b = ["SegoeIcons.ttf", "segmdl2.ttf"].iter().find_map(|n| std::fs::read(dir.join(n)).ok())?;
            let mk = || FontVec::try_from_vec(b.clone()).ok();
            Some(Fonts { f: vec![mk()?, mk()?, mk()?], id: fonts_id() })
        })
        .as_ref()
    }

    fn scale(&self, w: Wt, size: f32) -> PxScale {
        let f = &self.f[w as usize];
        let upm = f.units_per_em().unwrap_or(2048.0);
        PxScale::from(size * f.height_unscaled() / upm)
    }

    /// Largeur du texte (taille = taille CSS en pixels).
    pub fn measure(&self, w: Wt, size: f32, s: &str, track: f32) -> f32 {
        let font = &self.f[w as usize];
        let sf = font.as_scaled(self.scale(w, size));
        let mut x = 0.0;
        let mut prev = None;
        let mut n = 0;
        for ch in s.chars() {
            let id = font.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, id);
            }
            x += sf.h_advance(id) + track;
            prev = Some(id);
            n += 1;
        }
        if n > 0 { x - track } else { 0.0 }
    }

    /// Dessine le texte ; (x, y) = début de la ligne de base. Renvoie la largeur.
    /// Chaque lettre est calculée une seule fois (au quart de pixel près), puis reprise du cache.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, pm: &mut Pixmap, w: Wt, size: f32, x: f32, y: f32, c: Rgba, s: &str, track: f32, gamma: f32) -> f32 {
        let font = &self.f[w as usize];
        let scale = self.scale(w, size);
        let sf = font.as_scaled(scale);
        let (pw, ph) = (pm.width() as i32, pm.height() as i32);
        let data = pm.data_mut();
        let (cr, cg, cb, ca) = (c.0 * 255.0, c.1 * 255.0, c.2 * 255.0, c.3);
        let mut cx = x;
        let mut prev = None;
        let mut n = 0;
        // origine verticale arrondie au quart de pixel (la même pour toute la ligne)
        let mut oy = y.floor();
        let mut fy = ((y - oy) * 4.0).round() as i32;
        if fy >= 4 {
            oy += 1.0;
            fy = 0;
        }
        GLYPHES.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() > GLYPHES_MAX {
                cache.clear();
            }
            for ch in s.chars() {
                let id = font.glyph_id(ch);
                if let Some(p) = prev {
                    cx += sf.kern(p, id);
                }
                let gx0 = cx;
                cx += sf.h_advance(id) + track;
                prev = Some(id);
                n += 1;
                let mut ox = gx0.floor();
                let mut fx = ((gx0 - ox) * 4.0).round() as i32;
                if fx >= 4 {
                    ox += 1.0;
                    fx = 0;
                }
                let key: CleGlyphe = (self.id, w as u8, id.0, scale.x.to_bits(), (fx * 4 + fy) as u8, gamma.to_bits());
                let g = cache.entry(key).or_insert_with(|| {
                    let gl = id.with_scale_and_position(scale, point(fx as f32 / 4.0, fy as f32 / 4.0));
                    let Some(og) = font.outline_glyph(gl) else { return Glyphe { dx: 0, dy: 0, w: 0, h: 0, cov: Vec::new() } };
                    let b = og.px_bounds();
                    let (gw, gh) = (b.width().ceil().max(0.0) as i32, b.height().ceil().max(0.0) as i32);
                    let mut cov = vec![0u8; (gw * gh).max(0) as usize];
                    og.draw(|gx, gy, v| {
                        let (gx, gy) = (gx as i32, gy as i32);
                        if gx < gw && gy < gh {
                            cov[(gy * gw + gx) as usize] = (v.clamp(0.0, 1.0).powf(gamma) * 255.0 + 0.5) as u8;
                        }
                    });
                    Glyphe { dx: b.min.x as i32, dy: b.min.y as i32, w: gw, h: gh, cov }
                });
                if g.w == 0 {
                    continue;
                }
                let (bx, by) = (ox as i32 + g.dx, oy as i32 + g.dy);
                // partie visible de la lettre
                let (x0, y0) = ((-bx).max(0), (-by).max(0));
                let (x1, y1) = ((pw - bx).min(g.w), (ph - by).min(g.h));
                for gy in y0..y1 {
                    let row = ((by + gy) * pw + bx) as usize * 4;
                    let crow = (gy * g.w) as usize;
                    for gx in x0..x1 {
                        let v = g.cov[crow + gx as usize];
                        if v == 0 {
                            continue;
                        }
                        let a = ca * v as f32 * (1.0 / 255.0);
                        if a <= 0.002 {
                            continue;
                        }
                        let i = row + gx as usize * 4;
                        let inv = 1.0 - a;
                        data[i] = (cr * a + data[i] as f32 * inv + 0.5).min(255.0) as u8;
                        data[i + 1] = (cg * a + data[i + 1] as f32 * inv + 0.5).min(255.0) as u8;
                        data[i + 2] = (cb * a + data[i + 2] as f32 * inv + 0.5).min(255.0) as u8;
                        data[i + 3] = (a * 255.0 + data[i + 3] as f32 * inv + 0.5).min(255.0) as u8;
                    }
                }
            }
        });
        if n > 0 { cx - track - x } else { 0.0 }
    }

    /// Coupe le texte avec « … » s'il dépasse `max`.
    pub fn ellipsize(&self, w: Wt, size: f32, s: &str, max: f32) -> String {
        if self.measure(w, size, s, 0.0) <= max {
            return s.to_string();
        }
        let mut out: String = s.to_string();
        while !out.is_empty() {
            out.pop();
            let cand = format!("{}…", out.trim_end());
            if self.measure(w, size, &cand, 0.0) <= max {
                return cand;
            }
        }
        "…".into()
    }
}

// ---------- Formes ----------

thread_local! {
    /// Thème « Rétro » : tous les rectangles arrondis deviennent des rectangles à angles droits.
    static CARRE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Thème plat (Noir, Blanc) : dégradés en aplats, ni ombre ni lueur.
    static PLAT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Active ou coupe le rendu plat pendant le dessin de l'île.
pub fn set_plat(oui: bool) {
    PLAT.with(|c| c.set(oui));
}

pub fn est_plat() -> bool {
    PLAT.with(|c| c.get())
}

/// Angles droits partout (true) pendant le dessin de l'île, ou arrondis normaux (false).
pub fn carre(oui: bool) {
    CARRE.with(|c| c.set(oui));
}

/// Rectangle arrondi ; `cont` = coins « continus » façon iPhone (courbure progressive).
pub fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32, cont: bool) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let r = if CARRE.with(|c| c.get()) { 0.0 } else { r.max(0.0) };
    if r < 0.5 {
        pb.push_rect(Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    let lim = (w / 2.0).min(h / 2.0);
    let (a, c) = if cont {
        let a = (r * 1.528).min(lim);
        (a, a * 0.178)
    } else {
        let a = r.min(lim);
        (a, a * 0.4477)
    };
    let (x2, y2) = (x + w, y + h);
    pb.move_to(x + a, y);
    pb.line_to(x2 - a, y);
    pb.cubic_to(x2 - c, y, x2, y + c, x2, y + a);
    pb.line_to(x2, y2 - a);
    pb.cubic_to(x2, y2 - c, x2 - c, y2, x2 - a, y2);
    pb.line_to(x + a, y2);
    pb.cubic_to(x + c, y2, x, y2 - c, x, y2 - a);
    pb.line_to(x, y + a);
    pb.cubic_to(x, y + c, x + c, y, x + a, y);
    pb.close();
    pb.finish()
}

pub fn fill(pm: &mut Pixmap, p: &Path, c: Rgba) {
    pm.fill_path(p, &paint(c), FillRule::Winding, Transform::identity(), None);
}

pub fn stroke(pm: &mut Pixmap, p: &Path, c: Rgba, w: f32) {
    let st = Stroke { width: w, line_cap: LineCap::Round, ..Default::default() };
    pm.stroke_path(p, &paint(c), &st, Transform::identity(), None);
}

pub fn line(pm: &mut Pixmap, x1: f32, y1: f32, x2: f32, y2: f32, w: f32, c: Rgba) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(p) = pb.finish() {
        stroke(pm, &p, c, w);
    }
}

pub fn circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        fill(pm, &p, c);
    }
}

pub fn grad_fill(pm: &mut Pixmap, p: &Path, x0: f32, x1: f32, c0: Rgba, c1: Rgba) {
    if est_plat() {
        fill(pm, p, c1);
        return;
    }
    let sh = LinearGradient::new(
        Point::from_xy(x0, 0.0),
        Point::from_xy(x1.max(x0 + 0.5), 0.0),
        vec![GradientStop::new(0.0, c0.color()), GradientStop::new(1.0, c1.color())],
        SpreadMode::Pad,
        Transform::identity(),
    );
    let mut pt = paint(c0);
    if let Some(sh) = sh {
        pt.shader = sh;
    }
    pm.fill_path(p, &pt, FillRule::Winding, Transform::identity(), None);
}

// ---------- Flou ----------

fn blur_1d(src: &[u8], dst: &mut [u8], len: usize, lines: usize, step: usize, ls: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let half = div / 2;
    let last = len - 1;
    for l in 0..lines {
        let base = l * ls;
        let mut acc = [0u32; 4];
        for i in 0..=2 * r {
            let k = (i as isize - r as isize).clamp(0, last as isize) as usize;
            let o = base + k * step;
            for c in 0..4 {
                acc[c] += src[o + c] as u32;
            }
        }
        for i in 0..len {
            let o = base + i * step;
            for c in 0..4 {
                dst[o + c] = ((acc[c] + half) / div) as u8;
            }
            let add = base + (i + r + 1).min(last) * step;
            let sub = base + i.saturating_sub(r) * step;
            for c in 0..4 {
                acc[c] = acc[c] + src[add + c] as u32 - src[sub + c] as u32;
            }
        }
    }
}

/// Flou rapide (boîte répétée ≈ flou gaussien) sur un tampon RGBA.
pub fn box_blur(d: &mut [u8], w: usize, h: usize, r: usize, passes: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let mut tmp = vec![0u8; d.len()];
    for _ in 0..passes {
        blur_1d(d, &mut tmp, w, h, 4, w * 4, r);
        blur_1d(&tmp, d, h, w, w * 4, 4, r);
    }
}

fn shadow(pm: &mut Pixmap, path: &Path, blur: f32, dy: f32, alpha: f32) {
    let (w, h) = (pm.width(), pm.height());
    let Some(mut sh) = Pixmap::new(w, h) else { return };
    let mut p = paint(Rgba(0.0, 0.0, 0.0, alpha));
    sh.fill_path(path, &p, FillRule::Winding, Transform::from_translate(0.0, dy), None);
    box_blur(sh.data_mut(), w as usize, h as usize, (blur / 2.0).round().max(1.0) as usize, 3);
    // l'ombre ne doit pas assombrir l'intérieur de la carte
    p.blend_mode = BlendMode::DestinationOut;
    p.set_color(Color::BLACK);
    sh.fill_path(path, &p, FillRule::Winding, Transform::identity(), None);
    pm.draw_pixmap(0, 0, sh.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

// ---------- Carte en verre ----------

pub struct CardStyle {
    pub radius: f32,
    pub cont: bool,
    pub shadow: f32,
    pub border: bool,
}

/// Fond d'un widget : ombre, fond d'écran flouté (si `bd`), teinte, bordure fine.
#[allow(clippy::too_many_arguments)]
pub fn card(pm: &mut Pixmap, m: f32, cw: f32, ch: f32, st: &CardStyle, t: &Theme, bd: Option<&Backdrop>, win: (i32, i32), s: f32) {
    let Some(path) = rrect(m, m, cw, ch, st.radius * s, st.cont) else { return };
    if st.shadow > 0.01 && !est_plat() {
        shadow(pm, &path, 18.0 * s, 6.0 * s, 0.45 * st.shadow);
    }
    if let Some(b) = bd {
        let tr = Transform::from_scale(b.scale, b.scale).post_translate(-(win.0 as f32), -(win.1 as f32));
        let mut p = Paint::default();
        p.anti_alias = true;
        p.shader = Pattern::new(b.pm.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0, tr);
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
    fill(pm, &path, t.tint);
    if st.border {
        if let Some(bp) = rrect(m + 0.5, m + 0.5, cw - 1.0, ch - 1.0, (st.radius * s - 0.5).max(0.0), st.cont) {
            let stl = Stroke { width: 1.0, ..Default::default() };
            pm.stroke_path(&bp, &paint(t.border), &stl, Transform::identity(), None);
        }
    }
}

/// Contour pointillé + taille, affichés en mode « Modifier la disposition ».
#[allow(clippy::too_many_arguments)]
pub fn edit_overlay(pm: &mut Pixmap, fonts: &Fonts, m: f32, cw: f32, ch: f32, st: &CardStyle, t: &Theme, s: f32, scale: f32) {
    let g = 3.0 * s;
    if let Some(p) = rrect(m - g, m - g, cw + 2.0 * g, ch + 2.0 * g, st.radius * s + g, st.cont) {
        let stl = Stroke { width: 2.0 * s, dash: StrokeDash::new(vec![7.0 * s, 5.0 * s], 0.0), ..Default::default() };
        pm.stroke_path(&p, &paint(t.accent), &stl, Transform::identity(), None);
    }
    let label = format!("Taille {} %  ·  molette", (scale * 100.0).round() as i32);
    let tw = fonts.measure(Wt::Semibold, 12.0 * s, &label, 0.0) + 20.0 * s;
    let (px, py) = (m + (cw - tw) / 2.0, m + ch - 34.0 * s);
    if let Some(p) = rrect(px, py, tw, 24.0 * s, 12.0 * s, false) {
        fill(pm, &p, t.accent);
    }
    fonts.draw(pm, Wt::Semibold, 12.0 * s, px + 10.0 * s, py + 16.5 * s, WHITE, &label, 0.0, 0.8);
}

// ---------- Icônes météo ----------

#[derive(Clone, Copy, PartialEq)]
enum Ic {
    Clear,
    PartCloud,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Sleet,
    Snow,
    Thunder,
}

fn icon_kind(code: i32) -> Ic {
    match code {
        0 => Ic::Clear,
        1 | 2 => Ic::PartCloud,
        3 => Ic::Cloud,
        45 | 48 => Ic::Fog,
        51 | 53 | 55 => Ic::Drizzle,
        56 | 57 | 66 | 67 => Ic::Sleet,
        61 | 63 | 65 | 80 | 81 | 82 => Ic::Rain,
        71 | 73 | 75 | 77 | 85 | 86 => Ic::Snow,
        95 | 96 | 99 => Ic::Thunder,
        _ => Ic::Cloud,
    }
}

fn sun(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    circle(pm, cx, cy, r * 0.5, c);
    for k in 0..8 {
        let a = k as f32 * PI / 4.0;
        let (s, co) = a.sin_cos();
        line(pm, cx + co * r * 0.72, cy + s * r * 0.72, cx + co * r * 0.97, cy + s * r * 0.97, r * 0.14, c);
    }
}

fn moon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    let d = (2.0 * r + 4.0).ceil();
    let Some(mut tmp) = Pixmap::new(d as u32, d as u32) else { return };
    let h = d / 2.0;
    circle(&mut tmp, h, h, r, c);
    if let Some(p) = PathBuilder::from_circle(h + r * 0.45, h - r * 0.32, r * 0.82) {
        let mut pt = paint(WHITE);
        pt.blend_mode = BlendMode::DestinationOut;
        tmp.fill_path(&p, &pt, FillRule::Winding, Transform::identity(), None);
    }
    pm.draw_pixmap((cx - h).round() as i32, (cy - h).round() as i32, tmp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

fn cloud(pm: &mut Pixmap, bx: f32, by: f32, bw: f32, c: Rgba) {
    circle(pm, bx + 0.28 * bw, by + 0.42 * bw, 0.19 * bw, c);
    circle(pm, bx + 0.52 * bw, by + 0.32 * bw, 0.26 * bw, c);
    circle(pm, bx + 0.75 * bw, by + 0.45 * bw, 0.17 * bw, c);
    if let Some(p) = rrect(bx + 0.09 * bw, by + 0.40 * bw, 0.83 * bw, 0.22 * bw, 0.11 * bw, false) {
        fill(pm, &p, c);
    }
}

fn flake(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, c: Rgba) {
    for k in 0..3 {
        let a = k as f32 * PI / 3.0 + PI / 2.0;
        let (s, co) = a.sin_cos();
        line(pm, cx - co * r, cy - s * r, cx + co * r, cy + s * r, r * 0.4, c);
    }
}

/// Icône météo (code WMO) dans le carré (x, y, sz).
pub fn weather_icon(pm: &mut Pixmap, code: i32, day: bool, x: f32, y: f32, sz: f32, t: &Theme) {
    let k = icon_kind(code);
    let at = |fx: f32, fy: f32| (x + fx * sz, y + fy * sz);
    match k {
        Ic::Clear => {
            if day {
                sun(pm, x + sz * 0.5, y + sz * 0.5, sz * 0.46, t.sun)
            } else {
                moon(pm, x + sz * 0.5, y + sz * 0.5, sz * 0.36, t.moon)
            }
        }
        Ic::PartCloud => {
            if day {
                sun(pm, x + sz * 0.38, y + sz * 0.36, sz * 0.32, t.sun)
            } else {
                moon(pm, x + sz * 0.38, y + sz * 0.34, sz * 0.24, t.moon)
            }
            cloud(pm, x + sz * 0.20, y + sz * 0.30, sz * 0.78, t.cloud);
        }
        Ic::Cloud => cloud(pm, x + sz * 0.06, y + sz * 0.16, sz * 0.88, t.cloud),
        Ic::Fog => {
            for (i, (a, b)) in [(0.14, 0.80), (0.24, 0.90), (0.10, 0.70), (0.30, 0.86)].iter().enumerate() {
                let yy = y + sz * (0.30 + i as f32 * 0.14);
                line(pm, x + sz * a, yy, x + sz * b, yy, sz * 0.075, t.cloud);
            }
        }
        _ => {
            cloud(pm, x + sz * 0.08, y + sz * 0.02, sz * 0.84, t.cloud);
            match k {
                Ic::Rain => {
                    for fx in [0.32, 0.50, 0.68] {
                        let (a, b) = (at(fx + 0.04, 0.64), at(fx - 0.04, 0.88));
                        line(pm, a.0, a.1, b.0, b.1, sz * 0.07, t.rain);
                    }
                }
                Ic::Drizzle => {
                    for (fx, fy) in [(0.32, 0.70), (0.50, 0.82), (0.68, 0.70)] {
                        let p = at(fx, fy);
                        circle(pm, p.0, p.1, sz * 0.045, t.rain);
                    }
                }
                Ic::Snow => {
                    for (fx, fy) in [(0.30, 0.70), (0.50, 0.84), (0.70, 0.70)] {
                        let p = at(fx, fy);
                        flake(pm, p.0, p.1, sz * 0.075, t.snow);
                    }
                }
                Ic::Sleet => {
                    let (a, b) = at(0.40, 0.64);
                    let (c, d) = at(0.33, 0.88);
                    line(pm, a, b, c, d, sz * 0.07, t.rain);
                    let p = at(0.64, 0.76);
                    flake(pm, p.0, p.1, sz * 0.075, t.snow);
                }
                Ic::Thunder => {
                    let pts = [(0.54, 0.50), (0.36, 0.76), (0.50, 0.76), (0.42, 0.98), (0.66, 0.68), (0.52, 0.68), (0.60, 0.50)];
                    let mut pb = PathBuilder::new();
                    for (i, (fx, fy)) in pts.iter().enumerate() {
                        let p = at(*fx, *fy);
                        if i == 0 { pb.move_to(p.0, p.1) } else { pb.line_to(p.0, p.1) }
                    }
                    pb.close();
                    if let Some(p) = pb.finish() {
                        fill(pm, &p, t.sun);
                    }
                }
                _ => {}
            }
        }
    }
}

// ---------- Logo / icône de l'application ----------

pub fn draw_logo(pm: &mut Pixmap, s: f32) {
    if let Some(p) = rrect(0.5, 0.5, s - 1.0, s - 1.0, s * 0.2, true) {
        let sh = LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(s * 0.4, s),
            vec![
                GradientStop::new(0.0, Rgba::rgb8(120, 222, 255).color()),
                GradientStop::new(1.0, Rgba::rgb8(36, 112, 232).color()),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        );
        let mut pt = Paint::default();
        pt.anti_alias = true;
        if let Some(sh) = sh {
            pt.shader = sh;
        }
        pm.fill_path(&p, &pt, FillRule::Winding, Transform::identity(), None);
    }
    let (c, r, w) = (s / 2.0, s * 0.31, (s * 0.075).max(1.4));
    for k in 0..3 {
        let a = k as f32 * PI / 3.0 + PI / 2.0;
        let (sn, co) = a.sin_cos();
        line(pm, c - co * r, c - sn * r, c + co * r, c + sn * r, w, WHITE);
        for end in [-1.0f32, 1.0] {
            let (ex, ey) = (c + end * co * r * 0.62, c + end * sn * r * 0.62);
            for b in [-1.0f32, 1.0] {
                let ba = a + b * PI / 4.0 + if end < 0.0 { PI } else { 0.0 };
                let (bs, bc) = ba.sin_cos();
                line(pm, ex, ey, ex + bc * r * 0.3, ey + bs * r * 0.3, w * 0.85, WHITE);
            }
        }
    }
}

// ---------- Envoi à Windows ----------

pub fn bmi32(w: i32, h: i32) -> BITMAPINFO {
    let mut b: BITMAPINFO = unsafe { std::mem::zeroed() };
    b.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    b.bmiHeader.biWidth = w;
    b.bmiHeader.biHeight = -h;
    b.bmiHeader.biPlanes = 1;
    b.bmiHeader.biBitCount = 32;
    b.bmiHeader.biCompression = BI_RGB;
    b
}

pub fn rgba_to_bgra(src: &[u8], dst: &mut [u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let v = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let w = (v & 0xFF00_FF00) | ((v & 0xFF) << 16) | ((v >> 16) & 0xFF);
        d.copy_from_slice(&w.to_le_bytes());
    }
}

/// Image Windows gardée d'une image à l'autre (avant : créée puis détruite à chaque image).
/// Plus grande que nécessaire (arrondie à 64 px) pour ne pas la refaire pendant que l'île grandit.
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

thread_local! {
    static SURFACE: std::cell::RefCell<Option<Surface>> = const { std::cell::RefCell::new(None) };
    /// Dernière image rendue, reprise pour la suivante si elle a la même taille (pas de nouvelle allocation).
    static RESERVE: std::cell::RefCell<Option<Pixmap>> = const { std::cell::RefCell::new(None) };
}

/// Une image vide de cette taille : celle de la réserve si elle convient, sinon une neuve.
/// Son contenu n'est pas effacé : l'appelant la remplit entièrement.
pub fn pixmap(w: u32, h: u32) -> Option<Pixmap> {
    let pris = RESERVE.with(|r| r.borrow_mut().take());
    match pris {
        Some(pm) if pm.width() == w && pm.height() == h => Some(pm),
        _ => Pixmap::new(w, h),
    }
}

/// Rend une image à la réserve (pour la prochaine image de même taille).
pub fn rendre(pm: Pixmap) {
    RESERVE.with(|r| *r.borrow_mut() = Some(pm));
}

thread_local! {
    /// Calques transparents déjà alloués (contenu de l'île, animation de page), repris d'une image à l'autre.
    static CALQUES: std::cell::RefCell<Vec<Pixmap>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Un calque transparent de cette taille (repris de la réserve s'il y en a un, effacé).
pub fn calque(w: u32, h: u32) -> Option<Pixmap> {
    let pris = CALQUES.with(|c| {
        let mut c = c.borrow_mut();
        let i = c.iter().position(|p| p.width() == w && p.height() == h)?;
        Some(c.swap_remove(i))
    });
    match pris {
        Some(mut pm) => {
            pm.data_mut().fill(0);
            Some(pm)
        }
        None => Pixmap::new(w, h),
    }
}

/// Pose un calque de même taille (alpha prémultiplié) sur l'image, avec l'opacité `alpha` (0 à 1).
/// Fait à la main : les pixels transparents du calque (presque tous) sont sautés tout de suite.
pub fn fondre(dst: &mut Pixmap, src: &Pixmap, alpha: f32) {
    if dst.width() != src.width() || dst.height() != src.height() {
        return;
    }
    let k = alpha.clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    let d = dst.data_mut();
    for (o, s) in d.chunks_exact_mut(4).zip(src.data().chunks_exact(4)) {
        if s[3] == 0 {
            continue;
        }
        let inv = 1.0 - s[3] as f32 / 255.0 * k;
        for c in 0..4 {
            o[c] = (s[c] as f32 * k + o[c] as f32 * inv + 0.5).min(255.0) as u8;
        }
    }
}

/// Rend un calque à la réserve (deux au plus).
pub fn rendre_calque(pm: Pixmap) {
    CALQUES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 2 {
            c.remove(0);
        }
        c.push(pm);
    });
}

/// Libère l'image Windows et la réserve (île cachée : on rend la mémoire).
pub fn liberer() {
    CALQUES.with(|c| c.borrow_mut().clear());
    SURFACE.with(|s| {
        if let Some(sf) = s.borrow_mut().take() {
            unsafe {
                SelectObject(sf.dc, sf.old);
                DeleteObject(sf.bmp);
                DeleteDC(sf.dc);
            }
        }
    });
    RESERVE.with(|r| *r.borrow_mut() = None);
}

/// Affiche l'image (alpha prémultiplié) dans une fenêtre « layered », à la position (x, y).
pub unsafe fn present(hwnd: HWND, pm: &Pixmap, x: i32, y: i32) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    if w <= 0 || h <= 0 {
        return;
    }
    let screen = GetDC(null_mut());
    SURFACE.with(|cell| {
        let mut cell = cell.borrow_mut();
        let trop_petite = cell.as_ref().is_none_or(|s| s.w < w || s.h < h);
        // trop petite, ou beaucoup trop grande (l'île s'est refermée) : on la refait à la bonne taille
        let trop_grande = cell.as_ref().is_some_and(|s| s.w * s.h > (w + 64) * (h + 64) * 4);
        if trop_petite || trop_grande {
            if let Some(sf) = cell.take() {
                SelectObject(sf.dc, sf.old);
                DeleteObject(sf.bmp);
                DeleteDC(sf.dc);
            }
            let (cw, ch) = ((w + 63) / 64 * 64, (h + 63) / 64 * 64);
            let bmi = bmi32(cw, ch);
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return;
            }
            let dc = CreateCompatibleDC(screen);
            let old = SelectObject(dc, bmp);
            *cell = Some(Surface { dc, bmp, old, bits: bits as *mut u8, w: cw, h: ch });
        }
        let Some(sf) = cell.as_ref() else { return };
        let src = pm.data();
        let ligne = (w * 4) as usize;
        let pas = (sf.w * 4) as usize;
        let dst = std::slice::from_raw_parts_mut(sf.bits, pas * sf.h as usize);
        for row in 0..h as usize {
            rgba_to_bgra(&src[row * ligne..(row + 1) * ligne], &mut dst[row * pas..row * pas + ligne]);
        }
        let size = SIZE { cx: w, cy: h };
        let srcp = POINT { x: 0, y: 0 };
        let dstp = POINT { x, y };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(hwnd, screen, &dstp, &size, sf.dc, &srcp, 0, &blend, ULW_ALPHA);
    });
    ReleaseDC(null_mut(), screen);
}

/// Icône Windows générée à partir du logo.
pub unsafe fn make_icon(size: i32) -> HICON {
    let Some(mut pm) = Pixmap::new(size as u32, size as u32) else { return null_mut() };
    draw_logo(&mut pm, size as f32);
    let bmi = bmi32(size, size);
    let mut bits: *mut core::ffi::c_void = null_mut();
    let hdc = GetDC(null_mut());
    let color = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    ReleaseDC(null_mut(), hdc);
    if color.is_null() || bits.is_null() {
        return null_mut();
    }
    let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
    for (d, s) in dst.chunks_exact_mut(4).zip(pm.data().chunks_exact(4)) {
        let a = s[3] as u32;
        let un = |v: u8| if a == 0 { 0 } else { ((v as u32 * 255 + a / 2) / a).min(255) as u8 };
        d[0] = un(s[2]);
        d[1] = un(s[1]);
        d[2] = un(s[0]);
        d[3] = s[3];
    }
    let row = ((size + 15) / 16 * 2) as usize;
    let zeros = vec![0u8; row * size as usize];
    let mask = CreateBitmap(size, size, 1, 1, zeros.as_ptr() as _);
    let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let icon = CreateIconIndirect(&ii);
    DeleteObject(mask);
    DeleteObject(color);
    icon
}
