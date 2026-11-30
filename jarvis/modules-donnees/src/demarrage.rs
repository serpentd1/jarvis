//! `core/demarrage.py` : « Démarrer avec Windows » : une entrée dans HKCU\Software\Microsoft\Windows\CurrentVersion\Run
//! qui lance Jarvis.exe à l'ouverture de session. Derrière le trait [`Demarrage`] : les tests ne touchent jamais au registre.

use jarvis_registre::Ctx;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW};

pub const CLE: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const NOM: &str = "Jarvis";

pub trait Demarrage: Send + Sync {
    fn est_active(&self) -> bool;
    fn activer(&self, ctx: &Ctx, oui: bool) -> bool;
}

/// Le vrai registre de Windows.
pub struct Registre;

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ouvrir(acces: u32) -> Option<HKEY> {
    let mut cle: HKEY = std::ptr::null_mut();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, large(CLE).as_ptr(), 0, acces, &mut cle) };
    (r == ERROR_SUCCESS).then_some(cle)
}

impl Demarrage for Registre {
    fn est_active(&self) -> bool {
        let Some(cle) = ouvrir(KEY_QUERY_VALUE) else { return false };
        let r = unsafe { RegQueryValueExW(cle, large(NOM).as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        unsafe { RegCloseKey(cle) };
        r == ERROR_SUCCESS
    }

    fn activer(&self, ctx: &Ctx, oui: bool) -> bool {
        let Some(cle) = ouvrir(KEY_SET_VALUE) else { return false };
        let ok = if oui {
            let exe = ctx.dossier_jarvis().join("Jarvis.exe");
            if !exe.is_file() {
                ctx.erreur(&format!("Jarvis.exe introuvable ({}) : démarrage automatique impossible", exe.display()));
                unsafe { RegCloseKey(cle) };
                return false;
            }
            // --demarrage : Jarvis.exe sait que c'est Windows qui le lance (« voix au démarrage du PC »)
            let valeur = large(&format!("\"{}\" --demarrage", exe.display()));
            unsafe { RegSetValueExW(cle, large(NOM).as_ptr(), 0, REG_SZ, valeur.as_ptr() as *const u8, (valeur.len() * 2) as u32) == ERROR_SUCCESS }
        } else {
            // une valeur absente n'est pas une erreur (FileNotFoundError ignoré en Python)
            unsafe { RegDeleteValueW(cle, large(NOM).as_ptr()) };
            true
        };
        unsafe { RegCloseKey(cle) };
        if ok {
            ctx.info(&format!("Démarrer avec Windows : {}", if oui { "oui" } else { "non" }));
        }
        ok
    }
}
