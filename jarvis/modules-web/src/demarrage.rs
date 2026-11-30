//! « Démarrer avec Windows » : une entrée dans HKCU\Software\Microsoft\Windows\CurrentVersion\Run qui lance
//! Jarvis.exe à l'ouverture de session. (core/demarrage.py : mêmes clé, nom de valeur « Jarvis » et commande
//! `"<Jarvis.exe>" --demarrage`.)

use std::path::Path;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::*;

pub const CLE: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const NOM: &str = "Jarvis";

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// L'entrée de démarrage `nom` existe-t-elle ?
pub fn est_active_nom(nom: &str) -> bool {
    unsafe {
        let mut cle: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, large(CLE).as_ptr(), 0, KEY_QUERY_VALUE, &mut cle) != ERROR_SUCCESS {
            return false;
        }
        let r = RegQueryValueExW(cle, large(nom).as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        RegCloseKey(cle);
        r == ERROR_SUCCESS
    }
}

/// La commande enregistrée pour `nom` (None si absente).
pub fn commande_nom(nom: &str) -> Option<String> {
    unsafe {
        let mut cle: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, large(CLE).as_ptr(), 0, KEY_QUERY_VALUE, &mut cle) != ERROR_SUCCESS {
            return None;
        }
        let mut taille = 0u32;
        let n = large(nom);
        let mut r = RegQueryValueExW(cle, n.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), &mut taille);
        let mut texte = None;
        if r == ERROR_SUCCESS {
            let mut tampon = vec![0u16; taille as usize / 2 + 1];
            let mut taille2 = (tampon.len() * 2) as u32;
            r = RegQueryValueExW(cle, n.as_ptr(), std::ptr::null(), std::ptr::null_mut(), tampon.as_mut_ptr() as *mut u8, &mut taille2);
            if r == ERROR_SUCCESS {
                let longueur = (taille2 as usize / 2).min(tampon.len());
                texte = Some(String::from_utf16_lossy(&tampon[..longueur]).trim_end_matches('\0').to_string());
            }
        }
        RegCloseKey(cle);
        texte
    }
}

/// Active ou retire l'entrée `nom` qui lance `exe --demarrage`. False si l'exécutable manque (activation) ou si
/// le registre refuse.
pub fn activer_nom(nom: &str, exe: &Path, oui: bool) -> bool {
    unsafe {
        let mut cle: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, large(CLE).as_ptr(), 0, KEY_SET_VALUE, &mut cle) != ERROR_SUCCESS {
            jarvis_registre::journal::erreur("demarrage : registre inaccessible");
            return false;
        }
        let n = large(nom);
        let ok = if oui {
            if !exe.is_file() {
                jarvis_registre::journal::erreur(&format!("Jarvis.exe introuvable ({}) : démarrage automatique impossible", exe.display()));
                RegCloseKey(cle);
                return false;
            }
            let valeur = large(&format!("\"{}\" --demarrage", exe.display()));
            RegSetValueExW(cle, n.as_ptr(), 0, REG_SZ, valeur.as_ptr() as *const u8, (valeur.len() * 2) as u32) == ERROR_SUCCESS
        } else {
            let r = RegDeleteValueW(cle, n.as_ptr());
            r == ERROR_SUCCESS || r == 2 // 2 = ERROR_FILE_NOT_FOUND : déjà absent
        };
        RegCloseKey(cle);
        if ok {
            jarvis_registre::journal::info(&format!("Démarrer avec Windows : {}", if oui { "oui" } else { "non" }));
        }
        ok
    }
}

/// `demarrage.est_active()` (valeur « Jarvis »).
pub fn est_active() -> bool {
    est_active_nom(NOM)
}

/// `demarrage.activer(oui)` ; `dossier_jarvis` : le dossier de Jarvis.exe (`ctx.dossier_jarvis()`).
pub fn activer(dossier_jarvis: &Path, oui: bool) -> bool {
    activer_nom(NOM, &dossier_jarvis.join("Jarvis.exe"), oui)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valeur_de_test_seulement() {
        let nom = "JarvisTestPortageRust";
        let dossier = std::env::temp_dir().join("jarvis-demarrage-test");
        std::fs::create_dir_all(&dossier).unwrap();
        let exe = dossier.join("Jarvis.exe");
        let _ = activer_nom(nom, &exe, false);
        assert!(!est_active_nom(nom));
        assert!(!activer_nom(nom, &exe, true), "exe absent : refus");
        std::fs::write(&exe, b"x").unwrap();
        assert!(activer_nom(nom, &exe, true));
        assert!(est_active_nom(nom));
        assert_eq!(commande_nom(nom), Some(format!("\"{}\" --demarrage", exe.display())));
        assert!(activer_nom(nom, &exe, false));
        assert!(!est_active_nom(nom));
        assert!(activer_nom(nom, &exe, false), "déjà absent : pas une erreur");
        let _ = std::fs::remove_dir_all(&dossier);
    }
}
