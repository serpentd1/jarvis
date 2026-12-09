//! Boîtes de dialogue Windows « Ouvrir » et « Enregistrer sous » (comdlg32), appelées directement : aucune dépendance en plus.

use std::path::PathBuf;

use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW};

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `filtre` : « Fichiers JSON|*.json|Tous|*.* » (paires libellé|motif).
fn filtre_double_nul(filtre: &str) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in filtre.split('|') {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

fn dialogue(ouvrir: bool, titre: &str, filtre: &str, nom_defaut: &str, ext_defaut: &str) -> Option<PathBuf> {
    let mut tampon = [0u16; 1024];
    for (i, c) in nom_defaut.encode_utf16().take(1000).enumerate() {
        tampon[i] = c;
    }
    let filtre = filtre_double_nul(filtre);
    let titre = large(titre);
    let ext = large(ext_defaut);
    // SAFETY: structure initialisée à zéro puis remplie ; les pointeurs restent valides pendant l'appel (bloquant).
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = filtre.as_ptr();
        o.lpstrFile = tampon.as_mut_ptr();
        o.nMaxFile = tampon.len() as u32;
        o.lpstrTitle = titre.as_ptr();
        o.lpstrDefExt = ext.as_ptr();
        o.Flags = OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | if ouvrir { OFN_FILEMUSTEXIST } else { OFN_OVERWRITEPROMPT };
        let ok = if ouvrir { GetOpenFileNameW(&mut o) } else { GetSaveFileNameW(&mut o) };
        if ok == 0 {
            return None;
        }
    }
    let n = tampon.iter().position(|c| *c == 0).unwrap_or(tampon.len());
    Some(PathBuf::from(String::from_utf16_lossy(&tampon[..n])))
}

pub fn ouvrir(titre: &str, filtre: &str) -> Option<PathBuf> {
    dialogue(true, titre, filtre, "", "")
}

pub fn enregistrer(titre: &str, filtre: &str, nom_defaut: &str, ext: &str) -> Option<PathBuf> {
    dialogue(false, titre, filtre, nom_defaut, ext)
}
