//! Arrêt d'urgence et bandeau « Jarvis pilote ».
//!
//! * Raccourci global Ctrl+Alt+Échap : demande l'arrêt de tout pilotage du clavier et de la souris (écrit
//!   `%APPDATA%\Jarvis\arret-urgence`, voir registre/src/pilotage.rs ; le pilotage s'arrête entre deux actions).
//! * Bandeau rouge « Jarvis pilote » (fenêtre toujours au premier plan, sans bordure, qui laisse passer les clics),
//!   affiché tant que le fichier `pilote` (battement de cœur du pilotage, Python ou Rust) est récent.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::pilotage;

const ID_RACCOURCI: i32 = 0x4A52;
const ID_MINUTEUR: usize = 1;
const LARGEUR: i32 = 560;
const HAUTEUR: i32 = 40;
static VISIBLE: AtomicBool = AtomicBool::new(false);
static ARRETE: AtomicBool = AtomicBool::new(false);

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Lance le fil du raccourci et du bandeau (une seule fois, au démarrage de la barre).
pub fn demarrer() {
    let _ = std::thread::Builder::new().name("pilote".into()).spawn(|| unsafe { boucle() });
}

unsafe fn boucle() {
    unsafe {
        let classe = large("JarvisPiloteBandeau");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(proc_),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: classe.as_ptr(),
        };
        RegisterClassW(&wc);
        let x = (GetSystemMetrics(SM_CXSCREEN) - LARGEUR) / 2;
        let y = GetSystemMetrics(SM_CYSCREEN) - HAUTEUR - 90; // en bas : le haut est à l'île
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            classe.as_ptr(),
            large("Jarvis pilote").as_ptr(),
            WS_POPUP,
            x,
            y,
            LARGEUR,
            HAUTEUR,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            crate::sys::log("pilote : fenêtre du bandeau impossible");
            return;
        }
        SetLayeredWindowAttributes(hwnd, 0, 235, LWA_ALPHA);
        if RegisterHotKey(hwnd, ID_RACCOURCI, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_ESCAPE as u32) == 0 {
            crate::sys::log(&format!("pilote : raccourci {} déjà pris par un autre programme", pilotage::RACCOURCI));
        }
        SetTimer(hwnd, ID_MINUTEUR, 250, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY if wp as i32 == ID_RACCOURCI => {
                pilotage::demander_arret();
                ARRETE.store(true, Ordering::Relaxed);
                crate::sys::log("pilote : arrêt d'urgence demandé (raccourci)");
                afficher(hwnd, true);
                InvalidateRect(hwnd, null(), 0);
                0
            }
            WM_TIMER => {
                let en_cours = pilotage::en_cours();
                if en_cours && !ARRETE.load(Ordering::Relaxed) {
                    afficher(hwnd, true);
                } else if ARRETE.load(Ordering::Relaxed) {
                    // le message « arrêt » reste un peu, puis le bandeau disparaît
                    if !en_cours {
                        ARRETE.store(false, Ordering::Relaxed);
                        afficher(hwnd, false);
                    }
                } else {
                    afficher(hwnd, false);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let arret = ARRETE.load(Ordering::Relaxed);
                let fond = CreateSolidBrush(if arret { 0x00_30_30_30 } else { 0x00_28_28_D0 }); // BGR : rouge vif
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                FillRect(dc, &r, fond);
                DeleteObject(fond as _);
                SetBkMode(dc, TRANSPARENT as _);
                SetTextColor(dc, 0x00_FF_FF_FF);
                let police = GetStockObject(DEFAULT_GUI_FONT);
                let ancienne = SelectObject(dc, police);
                let texte = if arret {
                    "Arrêt demandé : Jarvis arrête de piloter".to_string()
                } else {
                    format!("Jarvis pilote — {} ou dis « stop » pour arrêter", pilotage::RACCOURCI)
                };
                let mut t = large(&texte);
                DrawTextW(dc, t.as_mut_ptr(), -1, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                SelectObject(dc, ancienne);
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn afficher(hwnd: HWND, oui: bool) {
    unsafe {
        if VISIBLE.swap(oui, Ordering::Relaxed) == oui && !ARRETE.load(Ordering::Relaxed) {
            return;
        }
        if oui {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            InvalidateRect(hwnd, null(), 0);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    /// À lancer à la main (`cargo test -- --ignored bandeau`) : ouvre vraiment le bandeau un instant.
    #[test]
    #[ignore]
    fn bandeau_visible_pendant_le_pilotage() {
        use super::*;
        let d = std::env::temp_dir().join(format!("jarvis-bandeau-{}", std::process::id()));
        unsafe { std::env::set_var("JARVIS_PILOTAGE_DIR", &d) };
        demarrer();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let classe = large("JarvisPiloteBandeau");
        let visible = || unsafe {
            let h = FindWindowW(classe.as_ptr(), null());
            !h.is_null() && IsWindowVisible(h) != 0
        };
        assert!(!visible());
        pilotage::nouvelle_session();
        std::thread::sleep(std::time::Duration::from_millis(900));
        assert!(visible(), "le bandeau doit apparaître pendant le pilotage");
        std::thread::sleep(std::time::Duration::from_millis(5000));
        assert!(!visible(), "le bandeau doit disparaître après le pilotage");
        let _ = std::fs::remove_dir_all(&d);
    }
}
