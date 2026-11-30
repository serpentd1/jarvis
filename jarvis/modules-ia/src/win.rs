//! Windows pour l'ecran (copie privee de core/controle.py + presse-papiers + OCR) : capture d'ecran, souris,
//! clavier, presse-papiers (texte et image), OCR `Windows.Media.Ocr` directement (plus de PowerShell).
//! Duplication voulue : ce crate ne depend pas des autres lots.

use std::sync::Once;
use std::time::Duration;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SetCursorPos, SetProcessDPIAware};

/// Une image en pixels BGRA (8 bits par canal), ligne du haut en premier.
#[derive(Clone)]
pub struct Image {
    pub largeur: usize,
    pub hauteur: usize,
    pub bgra: Vec<u8>,
}

impl Image {
    /// Reduit l'image (moyenne des pixels) pour que sa largeur ne depasse pas `largeur_max`.
    pub fn reduite(&self, largeur_max: usize) -> Image {
        if self.largeur <= largeur_max || largeur_max == 0 {
            return self.clone();
        }
        let h = ((self.hauteur as f64 * largeur_max as f64 / self.largeur as f64).round() as usize).max(1);
        self.redimensionnee(largeur_max, h)
    }

    pub fn redimensionnee(&self, w: usize, h: usize) -> Image {
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            let (y0, y1) = (y * self.hauteur / h, (((y + 1) * self.hauteur).div_ceil(h)).clamp(y * self.hauteur / h + 1, self.hauteur));
            for x in 0..w {
                let (x0, x1) = (x * self.largeur / w, (((x + 1) * self.largeur).div_ceil(w)).clamp(x * self.largeur / w + 1, self.largeur));
                let mut somme = [0u32; 4];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let i = (sy * self.largeur + sx) * 4;
                        for c in 0..4 {
                            somme[c] += self.bgra[i + c] as u32;
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                for c in 0..4 {
                    out[(y * w + x) * 4 + c] = (somme[c] / n) as u8;
                }
            }
        }
        Image { largeur: w, hauteur: h, bgra: out }
    }

    /// PNG (RGB) de l'image.
    pub fn png(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(self.largeur * self.hauteur * 3);
        for p in self.bgra.chunks_exact(4) {
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        let mut sortie = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut sortie, self.largeur as u32, self.hauteur as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut w) = enc.write_header() {
                let _ = w.write_image_data(&rgb);
            }
        }
        sortie
    }

    /// `en_base64(image)` du Python : le PNG en base64.
    pub fn png_base64(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(self.png())
    }
}

fn dpi() {
    static UNE: Once = Once::new();
    // coordonnees en vrais pixels, meme avec un zoom d'affichage a 125 % / 150 %
    UNE.call_once(|| unsafe {
        SetProcessDPIAware();
    });
}

// ── ecran ──────────────────────────────────────────────────────────────────────
pub fn taille_ecran() -> (i32, i32) {
    dpi();
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

fn infos_bitmap(w: i32, h: i32) -> BITMAPINFO {
    let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // lignes du haut en premier
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    bi
}

/// Capture de l'ecran principal, reduite (moins de travail pour l'IA).
pub fn capture(largeur_max: usize) -> Option<Image> {
    let (w, h) = taille_ecran();
    if w <= 0 || h <= 0 {
        return None;
    }
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let ecran = GetDC(std::ptr::null_mut());
        if ecran.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(ecran);
        let bmp = CreateCompatibleBitmap(ecran, w, h);
        let ancien = SelectObject(mem, bmp as _);
        let ok = BitBlt(mem, 0, 0, w, h, ecran, 0, 0, SRCCOPY | CAPTUREBLT) != 0;
        let bi = infos_bitmap(w, h);
        let lignes = GetDIBits(mem, bmp, 0, h as u32, bgra.as_mut_ptr() as _, &bi as *const _ as *mut _, DIB_RGB_COLORS);
        SelectObject(mem, ancien);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), ecran);
        if !ok || lignes == 0 {
            return None;
        }
    }
    for p in bgra.chunks_exact_mut(4) {
        p[3] = 255;
    }
    Some(Image { largeur: w as usize, hauteur: h as usize, bgra }.reduite(largeur_max))
}

// ── souris ─────────────────────────────────────────────────────────────────────
fn souris(drapeau: u32, donnee: u32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: donnee, dwFlags: drapeau, time: 0, dwExtraInfo: 0 } } }
}

fn touche(vk: u16, scan: u16, drapeaux: u32) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: drapeaux, time: 0, dwExtraInfo: 0 } } }
}

fn envoyer(entrees: &[INPUT]) {
    unsafe {
        SendInput(entrees.len() as u32, entrees.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// Deplace la souris en douceur (on voit ou elle va).
pub fn deplacer(x: i32, y: i32, duree: f64) {
    dpi();
    let mut depart = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut depart) };
    let etapes = ((duree / 0.01) as i32).max(1);
    for i in 1..=etapes {
        unsafe { SetCursorPos(depart.x + (x - depart.x) * i / etapes, depart.y + (y - depart.y) * i / etapes) };
        std::thread::sleep(Duration::from_secs_f64(duree / etapes as f64));
    }
}

pub fn cliquer(x: i32, y: i32, droit: bool, double: bool) {
    deplacer(x, y, 0.25);
    let (bas, haut) = if droit { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
    for _ in 0..(if double { 2 } else { 1 }) {
        envoyer(&[souris(bas, 0), souris(haut, 0)]);
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// crans > 0 : vers le haut ; < 0 : vers le bas.
pub fn molette(crans: i32) {
    envoyer(&[souris(MOUSEEVENTF_WHEEL, (120 * crans) as u32)]);
}

// ── clavier ────────────────────────────────────────────────────────────────────
pub fn code_touche(nom: &str) -> Option<u16> {
    let nom = nom.trim().to_lowercase();
    let v = match nom.as_str() {
        "ctrl" | "control" | "controle" => 0x11,
        "alt" => 0x12,
        "maj" | "shift" | "majuscule" => 0x10,
        "win" | "windows" => 0x5B,
        "entree" | "enter" | "entrer" => 0x0D,
        "echap" | "echappe" | "escape" => 0x1B,
        "tab" | "tabulation" => 0x09,
        "espace" => 0x20,
        "retour" | "effacer" | "backspace" => 0x08,
        "suppr" | "supprimer" => 0x2E,
        "haut" => 0x26,
        "bas" => 0x28,
        "gauche" => 0x25,
        "droite" => 0x27,
        "debut" => 0x24,
        "fin" => 0x23,
        "page haut" => 0x21,
        "page bas" => 0x22,
        "imprime ecran" => 0x2C,
        _ => {
            let c: Vec<char> = nom.chars().collect();
            if c.len() >= 2 && c[0] == 'f' && nom[1..].chars().all(|x| x.is_ascii_digit()) {
                let n: u16 = nom[1..].parse().ok()?;
                return if (1..=12).contains(&n) { Some(0x70 + n - 1) } else { None };
            }
            if c.len() == 1 && c[0].is_alphanumeric() {
                return Some(c[0].to_uppercase().next()? as u32 as u16);
            }
            return None;
        }
    };
    Some(v)
}

/// Appuie ensemble sur des touches : ["ctrl", "c"], ["alt", "tab"], ["entree"]...
pub fn raccourci(touches: &[String]) -> bool {
    let codes: Option<Vec<u16>> = touches.iter().map(|t| code_touche(t)).collect();
    let Some(codes) = codes.filter(|c| !c.is_empty()) else { return false };
    let mut e: Vec<INPUT> = codes.iter().map(|c| touche(*c, 0, 0)).collect();
    e.extend(codes.iter().rev().map(|c| touche(*c, 0, KEYEVENTF_KEYUP)));
    envoyer(&e);
    true
}

/// Tape le texte dans la fenetre active, caractere par caractere (accents compris).
pub fn taper(texte: &str) {
    for c in texte.chars() {
        if c == '\n' {
            raccourci(&["entree".to_string()]);
            continue;
        }
        let mut tampon = [0u16; 2];
        for code in c.encode_utf16(&mut tampon) {
            envoyer(&[touche(0, *code, KEYEVENTF_UNICODE), touche(0, *code, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

// ── presse-papiers ─────────────────────────────────────────────────────────────
const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;

fn ouvrir_presse_papiers() -> bool {
    for _ in 0..5 {
        // une autre appli peut le tenir une fraction de seconde
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Le texte du presse-papiers (`lire_presse_papiers` de presse_papiers.py).
pub fn presse_papiers_texte() -> Option<String> {
    if !ouvrir_presse_papiers() {
        return None;
    }
    let r = unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            None
        } else {
            let p = GlobalLock(h) as *const u16;
            if p.is_null() {
                None
            } else {
                let max = GlobalSize(h) / 2;
                let mut n = 0;
                while n < max && *p.add(n) != 0 {
                    n += 1;
                }
                let t = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                GlobalUnlock(h);
                Some(t)
            }
        }
    };
    unsafe { CloseClipboard() };
    r
}

/// L'image du presse-papiers (capture de l'outil Capture de Windows), si c'en est une.
pub fn presse_papiers_image() -> Option<Image> {
    if unsafe { IsClipboardFormatAvailable(CF_DIB) } == 0 || !ouvrir_presse_papiers() {
        return None;
    }
    let brut: Option<Vec<u8>> = unsafe {
        let h = GetClipboardData(CF_DIB);
        if h.is_null() {
            None
        } else {
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                None
            } else {
                let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
                GlobalUnlock(h);
                Some(v)
            }
        }
    };
    unsafe { CloseClipboard() };
    image_de_dib(&brut?)
}

/// Decode un DIB du presse-papiers (24 ou 32 bits).
pub fn image_de_dib(d: &[u8]) -> Option<Image> {
    if d.len() < 40 {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
    let i32_at = |i: usize| i32::from_le_bytes(d[i..i + 4].try_into().unwrap());
    let taille_entete = u32_at(0) as usize;
    let (w, h_brut) = (i32_at(4), i32_at(8));
    let bpp = u16::from_le_bytes([d[14], d[15]]) as usize;
    let compression = u32_at(16);
    if w <= 0 || h_brut == 0 || !(bpp == 24 || bpp == 32) || !(compression == 0 || compression == 3) {
        return None;
    }
    let (w, h, bas_en_haut) = (w as usize, h_brut.unsigned_abs() as usize, h_brut > 0);
    let debut = taille_entete + if compression == 3 && taille_entete == 40 { 12 } else { 0 };
    let pas = (w * bpp).div_ceil(32) * 4;
    if d.len() < debut + pas * h {
        return None;
    }
    let mut bgra = vec![255u8; w * h * 4];
    for y in 0..h {
        let src = debut + pas * if bas_en_haut { h - 1 - y } else { y };
        for x in 0..w {
            let o = src + x * bpp / 8;
            let i = (y * w + x) * 4;
            bgra[i..i + 3].copy_from_slice(&d[o..o + 3]);
        }
    }
    Some(Image { largeur: w, hauteur: h, bgra })
}

/// Deux images sont-elles differentes ? (`ImageChops.difference(...).getbbox()` du Python)
pub fn differentes(a: &Image, b: &Image) -> bool {
    a.largeur != b.largeur || a.hauteur != b.hauteur || a.bgra.chunks_exact(4).zip(b.bgra.chunks_exact(4)).any(|(p, q)| p[..3] != q[..3])
}

// ── OCR : Windows.Media.Ocr (rien a installer, marche sans Internet) ───────────
/// Le texte d'une image, lu par l'OCR de Windows ("" si rien ou si l'OCR n'est pas disponible).
pub fn ocr(image: &Image) -> String {
    ocr_resultat(image).unwrap_or_default()
}

fn ocr_resultat(image: &Image) -> windows::core::Result<String> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED); // deja initialise sur ce fil : l'erreur est sans importance
    }
    let moteur = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let max = OcrEngine::MaxImageDimension()? as usize;
    let image = if image.largeur > max || image.hauteur > max {
        let r = (max as f64 / image.largeur.max(image.hauteur) as f64).min(1.0);
        image.redimensionnee(((image.largeur as f64 * r) as usize).max(1), ((image.hauteur as f64 * r) as usize).max(1))
    } else {
        image.clone()
    };
    let ecrivain = DataWriter::new()?;
    ecrivain.WriteBytes(&image.bgra)?;
    let tampon = ecrivain.DetachBuffer()?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&tampon, BitmapPixelFormat::Bgra8, image.largeur as i32, image.hauteur as i32, BitmapAlphaMode::Ignore)?;
    let resultat = moteur.RecognizeAsync(&bitmap)?.get()?;
    let mut lignes = Vec::new();
    for l in resultat.Lines()? {
        lignes.push(l.Text()?.to_string());
    }
    Ok(lignes.join("\n").trim().to_string())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Une image de test : du texte noir sur fond blanc, dessine avec GDI (aucune capture de l'ecran reel).
    pub fn image_de_texte(texte: &str) -> Image {
        let (w, h) = (900i32, 140i32);
        let mut bgra = vec![255u8; (w * h * 4) as usize];
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let bi = infos_bitmap(w, h);
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let ancien = SelectObject(dc, bmp as _);
            std::ptr::write_bytes(bits as *mut u8, 255, (w * h * 4) as usize);
            let police_nom: Vec<u16> = "Arial\0".encode_utf16().collect();
            let police = CreateFontW(64, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, police_nom.as_ptr());
            let ancienne = SelectObject(dc, police as _);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0);
            let t: Vec<u16> = texte.encode_utf16().collect();
            TextOutW(dc, 20, 30, t.as_ptr(), t.len() as i32);
            std::ptr::copy_nonoverlapping(bits as *const u8, bgra.as_mut_ptr(), (w * h * 4) as usize);
            SelectObject(dc, ancienne);
            DeleteObject(police as _);
            SelectObject(dc, ancien);
            DeleteObject(bmp as _);
            DeleteDC(dc);
        }
        for p in bgra.chunks_exact_mut(4) {
            p[3] = 255;
        }
        Image { largeur: w as usize, hauteur: h as usize, bgra }
    }

    #[test]
    fn ocr_lit_une_image_generee() {
        let img = image_de_texte("Bonjour Jarvis 2026");
        let t = ocr(&img);
        println!("OCR : {t:?}");
        assert!(t.to_lowercase().contains("jarvis"), "texte lu : {t:?}");
        // le PNG se decode bien
        let png = img.png();
        assert_eq!(&png[1..4], b"PNG");
        assert!(!img.png_base64().is_empty());
    }

    #[test]
    fn touches_et_reduction() {
        assert_eq!(code_touche("Ctrl"), Some(0x11));
        assert_eq!(code_touche("f5"), Some(0x74));
        assert_eq!(code_touche("c"), Some('C' as u16));
        assert_eq!(code_touche("f13"), None);
        assert_eq!(code_touche("n'importe quoi"), None);
        let img = Image { largeur: 100, hauteur: 50, bgra: vec![200; 100 * 50 * 4] };
        let r = img.reduite(40);
        assert_eq!((r.largeur, r.hauteur), (40, 20));
        assert!(r.bgra.iter().all(|v| *v == 200));
    }

    #[test]
    fn dib_32_bits() {
        let mut d = vec![0u8; 40];
        d[0] = 40;
        d[4] = 2; // largeur 2
        d[8] = 1; // hauteur 1
        d[12] = 1;
        d[14] = 32;
        d.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        let i = image_de_dib(&d).unwrap();
        assert_eq!((i.largeur, i.hauteur), (2, 1));
        assert_eq!(&i.bgra[..4], &[1, 2, 3, 255]);
    }
}
