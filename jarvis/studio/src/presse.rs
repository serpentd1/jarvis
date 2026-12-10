//! Presse-papiers Windows (API Win32 directe) et champs de clé : Coller, voir/masquer, menu clic droit.
//! Ne dépend pas d'arboard : le bouton « Coller » marche même si le presse-papiers d'egui est indisponible.

use eframe::egui::{self, Response, Ui};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

const CF_UNICODETEXT: u32 = 13;

/// ouvre le presse-papiers (quelques essais : une autre appli peut le tenir un instant)
fn ouvrir(proprio: HWND) -> bool {
    for _ in 0..10 {
        if unsafe { OpenClipboard(proprio) } != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Fenêtre cachée qui sert de propriétaire au presse-papiers (SetClipboardData échoue sans propriétaire).
fn proprietaire() -> HWND {
    let classe: Vec<u16> = "STATIC\0".encode_utf16().collect();
    unsafe { CreateWindowExW(0, classe.as_ptr(), null(), 0, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null()) }
}

/// Le texte du presse-papiers Windows (None si vide, ou si ce n'est pas du texte).
pub fn lire() -> Option<String> {
    if !ouvrir(null_mut()) {
        return None;
    }
    let mut out = None;
    unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        if !h.is_null() {
            let p = GlobalLock(h as _) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while n < 1_000_000 && *p.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
    }
    out
}

/// Met un texte dans le presse-papiers ; `None` vide le presse-papiers. Renvoie false si Windows refuse.
pub fn ecrire(texte: Option<&str>) -> bool {
    let proprio = proprietaire();
    if !ouvrir(proprio) {
        if !proprio.is_null() {
            unsafe { DestroyWindow(proprio) };
        }
        return false;
    }
    let mut ok = true;
    unsafe {
        EmptyClipboard();
        if let Some(t) = texte {
            let w: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
            let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
            ok = false;
            if !h.is_null() {
                let p = GlobalLock(h) as *mut u16;
                if p.is_null() {
                    GlobalFree(h);
                } else {
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    GlobalUnlock(h);
                    if SetClipboardData(CF_UNICODETEXT, h as _).is_null() {
                        GlobalFree(h);
                    } else {
                        ok = true;
                    }
                }
            }
        }
        CloseClipboard();
        if !proprio.is_null() {
            DestroyWindow(proprio);
        }
    }
    ok
}

/// Nettoie un texte collé : espaces, retours à la ligne et guillemets au début et à la fin sont retirés.
pub fn nettoyer_collage(s: &str) -> String {
    let inutile = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '“' | '”' | '‘' | '’' | '«' | '»' | '\u{feff}' | '\u{200b}');
    s.trim_matches(inutile).to_string()
}

fn selectionner_tout(ctx: &egui::Context, id: egui::Id, n: usize) {
    use egui::text::{CCursor, CCursorRange};
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
    st.store(ctx, id);
}

/// Texte sélectionné dans le champ (ou tout le champ s'il n'y a pas de sélection).
fn selection(ctx: &egui::Context, id: egui::Id, texte: &str) -> String {
    let Some(st) = egui::TextEdit::load_state(ctx, id) else { return texte.to_string() };
    match st.cursor.char_range() {
        Some(r) if r.primary.index != r.secondary.index => {
            let (p, q): (usize, usize) = (r.primary.index.into(), r.secondary.index.into());
            let (a, b) = (p.min(q), p.max(q));
            texte.chars().skip(a).take(b - a).collect()
        }
        _ => texte.to_string(),
    }
}

/// Menu clic droit d'un champ de texte : Coller, Copier (sauf champ masqué), Tout sélectionner.
/// `nettoyer` : le texte collé remplace le contenu, nettoyé (champs de clé) ; sinon il est ajouté à la fin.
pub fn menu_texte(r: &Response, texte: &mut String, copiable: bool, nettoyer: bool) {
    let (ctx, id) = (r.ctx.clone(), r.id);
    r.context_menu(|ui| {
        if ui.button("📋 Coller").clicked() {
            if let Some(t) = lire() {
                if nettoyer {
                    *texte = nettoyer_collage(&t);
                } else {
                    texte.push_str(&t);
                }
            }
            ui.close();
        }
        if copiable && ui.add_enabled(!texte.is_empty(), egui::Button::new("Copier")).clicked() {
            ecrire(Some(&selection(&ctx, id, texte)));
            ui.close();
        }
        if ui.add_enabled(!texte.is_empty(), egui::Button::new("Tout sélectionner")).clicked() {
            selectionner_tout(&ctx, id, texte.chars().count());
            r.request_focus();
            ui.close();
        }
    });
}

/// Champ de clé : texte masqué, bouton 👁 (afficher/masquer), bouton 📋 Coller, menu clic droit.
/// Le texte collé (Ctrl+V, bouton ou menu) est nettoyé. Renvoie la réponse du champ de texte.
pub fn champ_cle(ui: &mut Ui, saisie: &mut String, id_salt: &str, hint: &str, largeur: f32, marge: Option<egui::Margin>) -> Response {
    let vis_id = ui.make_persistent_id(("cle_visible", id_salt));
    let mut visible = ui.data(|d| d.get_temp::<bool>(vis_id)).unwrap_or(false);
    let largeur = if largeur.is_finite() { largeur } else { (ui.available_width() - 96.0).max(120.0) };
    let mut champ = egui::TextEdit::singleline(saisie).password(!visible).hint_text(hint).desired_width(largeur);
    if let Some(m) = marge {
        champ = champ.margin(m);
    }
    let r = ui.add(champ);
    if r.changed() {
        let n = nettoyer_collage(saisie);
        if n != *saisie {
            *saisie = n;
        }
    }
    if ui.button(if visible { "🙈" } else { "👁" }).on_hover_text(if visible { "Masquer la clé" } else { "Afficher la clé" }).clicked() {
        visible = !visible;
    }
    ui.data_mut(|d| d.insert_temp(vis_id, visible));
    if ui.button("📋 Coller").on_hover_text("Colle la clé depuis le presse-papiers (nettoyée)").clicked() {
        if let Some(t) = lire() {
            *saisie = nettoyer_collage(&t);
        }
        r.request_focus();
    }
    menu_texte(&r, saisie, visible, true);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettoyage_du_collage() {
        assert_eq!(nettoyer_collage("nvapi-xxx\r\n"), "nvapi-xxx");
        assert_eq!(nettoyer_collage("\"nvapi-xxx\""), "nvapi-xxx");
        assert_eq!(nettoyer_collage("   nvapi-xxx \t "), "nvapi-xxx");
        assert_eq!(nettoyer_collage(" \r\n 'nvapi-xxx'\r\n"), "nvapi-xxx");
        assert_eq!(nettoyer_collage("“nvapi-xxx”"), "nvapi-xxx");
        assert_eq!(nettoyer_collage("nvapi-xxx"), "nvapi-xxx");
        assert_eq!(nettoyer_collage(""), "");
    }

    #[test]
    fn presse_papiers_win32() {
        let ancien = lire();
        assert!(ecrire(Some("faux-texte-jarvis-été-123\r\n")), "écriture refusée par Windows");
        let relu = lire();
        // on rétablit l'ancien contenu avant de vérifier
        match &ancien {
            Some(t) => {
                ecrire(Some(t));
            }
            None => {
                ecrire(None);
            }
        }
        assert_eq!(relu.as_deref(), Some("faux-texte-jarvis-été-123\r\n"));
        assert_eq!(lire(), ancien);
    }
}
