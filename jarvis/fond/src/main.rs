//! JarvisFond.exe : une vidéo en boucle comme fond d'écran animé, DERRIÈRE les icônes du bureau Windows.
//!
//! Processus séparé : lancé seulement quand le fond animé est activé, tué (`--stop`) quand il est coupé,
//! donc 0 RAM quand c'est éteint.
//!   JarvisFond.exe --video "<chemin>"     lit une vidéo locale en boucle
//!   JarvisFond.exe --youtube "<url>"      télécharge la vidéo seule avec yt-dlp (cache), puis la lit
//!   JarvisFond.exe --stop                 arrête l'instance en cours
//!
//! Rendu : Media Foundation (IMFMediaEngine, décodage matériel D3D11) en mode « frame server » : les images restent
//! sur le GPU (TransferVideoFrame vers la swap chain DXGI), aucune copie CPU. Un seul décodage ; chaque écran reçoit
//! la même vidéo en mode « cover » (recadrée, sans déformation).
//! Derrière les icônes : technique WorkerW (message 0x052C à Progman), ancienne structure ET Windows 11 24H2+.
#![windows_subsystem = "windows"]

mod youtube;

use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};

use windows::core::{BSTR, Interface, PCWSTR, w};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{QUNS_NOT_PRESENT, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;

const MUTEX_NOM: PCWSTR = w!("Local\\Jarvis-fond");
const STOP_NOM: PCWSTR = w!("Local\\Jarvis-fond-stop");

/// Codes de sortie (la barre peut s'en servir).
pub const SORTIE_OK: i32 = 0;
pub const SORTIE_USAGE: i32 = 1;
pub const SORTIE_VIDEO_INTROUVABLE: i32 = 2;
pub const SORTIE_YTDLP_ABSENT: i32 = 3;
pub const SORTIE_TELECHARGEMENT: i32 = 4;
pub const SORTIE_LECTURE: i32 = 5;

const WM_MOTEUR: u32 = WM_APP + 1; // évènement du moteur média (posté depuis ses threads)
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const ID_RENDU: usize = 1;
const ID_VERIF: usize = 2;
const PERIODE_RENDU_MS: u32 = 16;
const PERIODE_VERIF_MS: u32 = 1500;

static CODE_SORTIE: AtomicI32 = AtomicI32::new(0);

// ───────────────────────── journal ─────────────────────────

fn dossier_jarvis() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Jarvis")
}

pub fn log(msg: &str) {
    let dir = dossier_jarvis();
    let _ = std::fs::create_dir_all(&dir);
    let t = unsafe { GetLocalTime() };
    let ligne = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}\n",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, msg
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("fond.log")) {
        let _ = f.write_all(ligne.as_bytes());
    }
}

/// Journal court : si le fichier dépasse ~100 Ko au démarrage, on repart de zéro.
fn tronquer_journal() {
    let p = dossier_jarvis().join("fond.log");
    if std::fs::metadata(&p).map(|m| m.len() > 100 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
}

// ───────────────────────── état ─────────────────────────

struct Moniteur {
    h: isize,
    /// Rectangle dans la fenêtre du fond (pixels, origine = coin haut-gauche du bureau virtuel).
    r: RECT,
}

struct Etat {
    hwnd: HWND,
    engine: IMFMediaEngine,
    _mgr: IMFDXGIDeviceManager,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap: Option<IDXGISwapChain1>,
    dcomp: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    sw: u32,
    sh: u32,
    ox: i32,
    oy: i32,
    moniteurs: Vec<Moniteur>,
    vw: u32,
    vh: u32,
    charge: bool,
    en_pause: bool,
    verrouille: bool,
    ecran_eteint: bool,
    timer_rendu: bool,
}

thread_local! {
    static ETAT: RefCell<Option<Etat>> = const { RefCell::new(None) };
}

// ───────────────────────── notifications du moteur ─────────────────────────

#[windows::core::implement(IMFMediaEngineNotify)]
struct Notif {
    hwnd: isize,
}

impl IMFMediaEngineNotify_Impl for Notif_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> windows::core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            log(&format!("moteur média : erreur code={param1} hresult=0x{param2:08X}"));
            CODE_SORTIE.store(SORTIE_LECTURE, Ordering::SeqCst);
        }
        unsafe {
            let _ = PostMessageW(HWND(self.hwnd as *mut _), WM_MOTEUR, WPARAM(event as usize), LPARAM(0));
        }
        Ok(())
    }
}

// ───────────────────────── derrière les icônes ─────────────────────────

struct CherchePere {
    trouve: HWND,
}

unsafe extern "system" fn enum_toplevel(h: HWND, lp: LPARAM) -> BOOL {
    unsafe {
        let c = &mut *(lp.0 as *mut CherchePere);
        if FindWindowExW(h, None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok_and(|d| !d.is_invalid()) {
            // Ancienne structure : la WorkerW qui suit cette fenêtre (sœur de premier niveau).
            if let Ok(wk) = FindWindowExW(None, h, w!("WorkerW"), PCWSTR::null()) {
                c.trouve = wk;
            }
            return FALSE;
        }
        TRUE
    }
}

/// Renvoie la fenêtre à laquelle accrocher le fond (+ description pour le journal).
fn trouver_parent() -> Option<(HWND, &'static str)> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
        // Demande à Progman de créer la WorkerW (wParam 0xD / lParam 1 : variante utilisée par les builds récents).
        // Un SEUL message 0x052C (0xD, 1), et seulement s'il n'y a pas déjà de couche fond d'écran : les envois répétés peuvent la défaire.
        if FindWindowExW(progman, None, w!("WorkerW"), PCWSTR::null()).is_err() {
            let mut res = 0usize;
            let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, Some(&mut res));
        }

        // Windows 11 24H2+ : la WorkerW est un ENFANT de Progman (derrière SHELLDLL_DefView).
        if let Ok(wk) = FindWindowExW(progman, None, w!("WorkerW"), PCWSTR::null()) {
            if !wk.is_invalid() {
                // 24H2 : on se met dans Progman, entre elle et SHELLDLL_DefView.
                let _ = wk;
                return Some((progman, "Progman, sous SHELLDLL_DefView, au-dessus de la WorkerW enfant (24H2+)"));
            }
        }
        // Ancienne structure : WorkerW de premier niveau, juste après celle qui contient SHELLDLL_DefView.
        let mut c = CherchePere { trouve: HWND::default() };
        let _ = EnumWindows(Some(enum_toplevel), LPARAM(&mut c as *mut _ as isize));
        if !c.trouve.is_invalid() {
            return Some((c.trouve, "WorkerW de premier niveau (ancienne structure)"));
        }
        Some((progman, "Progman (repli)"))
    }
}

// ───────────────────────── écrans ─────────────────────────

unsafe extern "system" fn enum_ecran(h: HMONITOR, _: HDC, r: *mut RECT, lp: LPARAM) -> BOOL {
    unsafe {
        let v = &mut *(lp.0 as *mut Vec<(isize, RECT)>);
        v.push((h.0 as isize, *r));
        TRUE
    }
}

fn lire_ecrans() -> (i32, i32, u32, u32, Vec<Moniteur>) {
    unsafe {
        let ox = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let oy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32;
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32;
        let mut v: Vec<(isize, RECT)> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(enum_ecran), LPARAM(&mut v as *mut _ as isize));
        let m = v
            .into_iter()
            .map(|(h, r)| Moniteur {
                h,
                r: RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy },
            })
            .collect();
        (ox, oy, w, h, m)
    }
}

// ───────────────────────── fenêtre ─────────────────────────

fn creer_fenetre(parent: HWND, ox: i32, oy: i32, w: u32, h: u32) -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("JarvisFondClasse"),
            hCursor: HCURSOR::default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        // Position dans le repère du parent (Progman/WorkerW couvrent le bureau virtuel).
        let mut p = POINT { x: ox, y: oy };
        let _ = ScreenToClient(parent, &mut p);
        // Méthode qui marche sur 24H2 : créer en WS_POPUP « layered », convertir en WS_CHILD, puis SetParent.
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            w!("JarvisFondClasse"),
            w!("JarvisFond"),
            WS_POPUP,
            0,
            0,
            w as i32,
            h as i32,
            None,
            None,
            hinst,
            None,
        )?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS).0 as isize);
        let _ = SetParent(hwnd, parent);
        let apres = placer_apres(hwnd, parent);
        let _ = SetWindowPos(hwnd, apres, p.x, p.y, w as i32, h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED);
        Ok(hwnd)
    }
}

fn replacer_fenetre(e: &Etat, parent: HWND) {
    unsafe {
        let mut p = POINT { x: e.ox, y: e.oy };
        let _ = ScreenToClient(parent, &mut p);
        let apres = placer_apres(e.hwnd, parent);
        let _ = SetWindowPos(e.hwnd, apres, p.x, p.y, e.sw as i32, e.sh as i32, SWP_NOACTIVATE);
    }
}

// ───────────────────────── rendu GPU ─────────────────────────

fn creer_swap(e: &mut Etat) -> windows::core::Result<()> {
    unsafe {
        let fabrique: IDXGIFactory2 = CreateDXGIFactory1()?;
        let mut desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: e.sw,
            Height: e.sh,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: FALSE,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        // 24H2 : Progman est « sans bitmap de redirection » : on passe par DirectComposition (swap chain de composition).
        let comp = (|| -> windows::core::Result<(IDXGISwapChain1, (IDCompositionDevice, IDCompositionTarget, IDCompositionVisual))> {
            let dxgi: IDXGIDevice = e.device.cast()?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let sc = fabrique.CreateSwapChainForComposition(&e.device, &desc, None)?;
            let cible = dc.CreateTargetForHwnd(e.hwnd, true)?;
            let visuel = dc.CreateVisual()?;
            visuel.SetContent(&sc)?;
            cible.SetRoot(&visuel)?;
            dc.Commit()?;
            Ok((sc, (dc, cible, visuel)))
        })();
        match comp {
            Ok((sc, dcomp)) => {
                e.dcomp = Some(dcomp);
                e.swap = Some(sc);
                log("swap chain : DirectComposition");
            }
            Err(err) => {
                log(&format!("DirectComposition indisponible ({err}) : swap chain classique"));
                desc.BufferCount = 1;
                desc.SwapEffect = DXGI_SWAP_EFFECT_SEQUENTIAL;
                e.swap = Some(fabrique.CreateSwapChainForHwnd(&e.device, e.hwnd, &desc, None, None)?);
            }
        }
        noircir(e);
        Ok(())
    }
}

fn noircir(e: &Etat) {
    unsafe {
        let Some(sc) = &e.swap else { return };
        let Ok(tex) = sc.GetBuffer::<ID3D11Texture2D>(0) else { return };
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        if e.device.CreateRenderTargetView(&tex, None, Some(&mut rtv)).is_ok() {
            if let Some(rtv) = rtv {
                e.ctx.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]);
            }
        }
        let _ = sc.Present(0, DXGI_PRESENT(0));
    }
}

/// Mode « cover » : zone source normalisée de la vidéo qui remplit (dw x dh) sans déformation.
fn zone_cover(vw: u32, vh: u32, dw: u32, dh: u32) -> MFVideoNormalizedRect {
    let (vw, vh, dw, dh) = (vw as f32, vh as f32, dw as f32, dh as f32);
    let s = (dw / vw).max(dh / vh);
    let vis_w = (dw / s / vw).min(1.0); // part visible de la largeur
    let vis_h = (dh / s / vh).min(1.0);
    let l = (1.0 - vis_w) / 2.0;
    let t = (1.0 - vis_h) / 2.0;
    MFVideoNormalizedRect { left: l, top: t, right: l + vis_w, bottom: t + vis_h }
}

fn dessiner(e: &Etat) {
    unsafe {
        if e.vw == 0 || e.vh == 0 {
            return;
        }
        let Some(sc) = &e.swap else { return };
        // S_OK = nouvelle image prête ; S_FALSE = rien de neuf (on ne fait alors RIEN : pas de travail GPU).
        let mut pts: i64 = 0;
        let vt = Interface::vtable(&e.engine);
        let hr = (vt.OnVideoStreamTick)(Interface::as_raw(&e.engine), &mut pts);
        if hr != S_OK {
            return;
        }
        let Ok(tex) = sc.GetBuffer::<ID3D11Texture2D>(0) else { return };
        for m in &e.moniteurs {
            let dw = (m.r.right - m.r.left).max(1) as u32;
            let dh = (m.r.bottom - m.r.top).max(1) as u32;
            let src = zone_cover(e.vw, e.vh, dw, dh);
            if let Err(err) = e.engine.TransferVideoFrame(&tex, Some(&src), &m.r, None) {
                log_une_fois(&format!("TransferVideoFrame a échoué : {err}"));
            }
        }
        let hr = sc.Present(1, DXGI_PRESENT(0));
        if hr.is_err() || hr != S_OK {
            log_une_fois(&format!("Present : 0x{:08X}", hr.0));
        }
    }
}

// ───────────────────────── pause / reprise ─────────────────────────

fn regler_timer_rendu(e: &mut Etat, actif: bool) {
    unsafe {
        if actif && !e.timer_rendu {
            SetTimer(e.hwnd, ID_RENDU, PERIODE_RENDU_MS, None);
            e.timer_rendu = true;
        } else if !actif && e.timer_rendu {
            let _ = KillTimer(e.hwnd, ID_RENDU);
            e.timer_rendu = false;
        }
    }
}

fn appliquer_pause(e: &mut Etat, pause: bool, raison: &str) {
    if pause == e.en_pause && (e.charge || pause) {
        return;
    }
    e.en_pause = pause;
    if !e.charge {
        return; // sera appliqué à la fin du chargement
    }
    unsafe {
        if pause {
            let _ = e.engine.Pause();
            regler_timer_rendu(e, false);
            log(&format!("pause ({raison})"));
        } else {
            let _ = e.engine.Play();
            regler_timer_rendu(e, true);
            log("reprise");
        }
    }
}

struct Couverture {
    ecrans: Vec<isize>,
    couverts: Vec<isize>,
}

unsafe extern "system" fn enum_fenetre(h: HWND, lp: LPARAM) -> BOOL {
    unsafe {
        let c = &mut *(lp.0 as *mut Couverture);
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || !IsZoomed(h).as_bool() {
            return TRUE;
        }
        if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return TRUE;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return TRUE;
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
        if !m.is_invalid() && !c.couverts.contains(&(m.0 as isize)) {
            c.couverts.push(m.0 as isize);
        }
        let _ = &c.ecrans;
        TRUE
    }
}

/// Raison de mettre en pause (ou None pour jouer). Appelé toutes les ~1,5 s.
fn raison_de_pause(e: &Etat) -> Option<&'static str> {
    // Variable de test : JARVIS_FOND_SANS_PAUSE=1 désactive les pauses automatiques (mesures, débogage).
    if std::env::var_os("JARVIS_FOND_SANS_PAUSE").is_some() {
        return None;
    }
    unsafe {
        if e.verrouille {
            return Some("session verrouillée");
        }
        if e.ecran_eteint {
            return Some("écran éteint");
        }
        // Application plein écran / jeu / présentation au premier plan.
        if let Ok(etat) = SHQueryUserNotificationState() {
            // NOT_PRESENT(1)=session verrouillée/économiseur, BUSY(2), D3D plein écran(3), PRÉSENTATION(4)
            if etat.0 >= QUNS_NOT_PRESENT.0 && etat.0 <= 4 {
                return Some("application plein écran");
            }
        }
        // Mode économie d'énergie (batterie).
        let mut ps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1 {
            return Some("économie d'énergie");
        }
        // Bureau entièrement caché : chaque écran a une fenêtre maximisée visible.
        let mut c = Couverture { ecrans: e.moniteurs.iter().map(|m| m.h).collect(), couverts: Vec::new() };
        let _ = EnumWindows(Some(enum_fenetre), LPARAM(&mut c as *mut _ as isize));
        if !c.ecrans.is_empty() && c.ecrans.iter().all(|m| c.couverts.contains(m)) {
            return Some("bureau caché par des fenêtres");
        }
        None
    }
}

fn verifier(e: &mut Etat) {
    match raison_de_pause(e) {
        Some(r) => appliquer_pause(e, true, r),
        None => appliquer_pause(e, false, ""),
    }
}

// ───────────────────────── fenêtre : messages ─────────────────────────

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCHITTEST => return LRESULT(-1), // HTTRANSPARENT
            WM_MOTEUR => {
                ETAT.with(|c| {
                    let Ok(mut g) = c.try_borrow_mut() else { return };
                    let Some(e) = g.as_mut() else { return };
                    let ev = wp.0 as u32;
                    if ev == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
                        let (mut w, mut h) = (0u32, 0u32);
                        let _ = e.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h));
                        e.vw = w;
                        e.vh = h;
                        e.charge = true;
                        log(&format!("vidéo chargée : {w}x{h}"));
                        // On joue toujours au début : la 1re image est dessinée même si une pause est due (sinon bureau noir) ;
                        // la vérification suivante (≤ 1,5 s) met en pause si besoin.
                        e.en_pause = false;
                        let _ = e.engine.Play();
                        regler_timer_rendu(e, true);
                    } else if ev == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
                        PostQuitMessage(SORTIE_LECTURE);
                    }
                });
                return LRESULT(0);
            }
            WM_TIMER => {
                ETAT.with(|c| {
                    let Ok(g) = c.try_borrow() else { return };
                    if let Some(e) = g.as_ref() {
                        if wp.0 == ID_RENDU && !e.en_pause {
                            dessiner(e);
                        }
                    }
                });
                if wp.0 == ID_VERIF {
                    ETAT.with(|c| {
                        if let Ok(mut g) = c.try_borrow_mut() {
                            if let Some(e) = g.as_mut() {
                                verifier(e);
                            }
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_WTSSESSION_CHANGE => {
                let verrou = match wp.0 as u32 {
                    7 => Some(true),  // WTS_SESSION_LOCK
                    8 => Some(false), // WTS_SESSION_UNLOCK
                    _ => None,
                };
                if let Some(v) = verrou {
                    ETAT.with(|c| {
                        if let Ok(mut g) = c.try_borrow_mut() {
                            if let Some(e) = g.as_mut() {
                                e.verrouille = v;
                                verifier(e);
                            }
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_POWERBROADCAST => {
                if wp.0 as u32 == PBT_POWERSETTINGCHANGE && lp.0 != 0 {
                    let s = &*(lp.0 as *const POWERBROADCAST_SETTING);
                    if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && s.DataLength >= 4 {
                        let etat = u32::from_le_bytes([s.Data[0], 0, 0, 0]);
                        ETAT.with(|c| {
                            if let Ok(mut g) = c.try_borrow_mut() {
                                if let Some(e) = g.as_mut() {
                                    e.ecran_eteint = etat == 0;
                                    verifier(e);
                                }
                            }
                        });
                    }
                }
                return LRESULT(1);
            }
            WM_DISPLAYCHANGE => {
                ETAT.with(|c| {
                    if let Ok(mut g) = c.try_borrow_mut() {
                        if let Some(e) = g.as_mut() {
                            reconfigurer_ecrans(e);
                        }
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn reconfigurer_ecrans(e: &mut Etat) {
    unsafe {
        let (ox, oy, w, h, m) = lire_ecrans();
        log(&format!("écrans modifiés : bureau virtuel {w}x{h}, {} écran(s)", m.len()));
        e.ox = ox;
        e.oy = oy;
        e.moniteurs = m;
        if let Ok(parent) = GetParent(e.hwnd) {
            e.sw = w;
            e.sh = h;
            replacer_fenetre(e, parent);
        }
        if let Some(sc) = &e.swap {
            if sc.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).is_err() {
                e.swap = None;
                let _ = creer_swap(e);
            }
        }
        noircir(e);
    }
}

// ───────────────────────── fin : redessiner le bureau ─────────────────────────

fn restaurer_bureau() {
    unsafe {
        // Recharge le fond d'écran Windows normal, puis force le redessin de tout le bureau.
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE);
        if let Ok(p) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            let _ = RedrawWindow(p, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
        }
        let _ = RedrawWindow(None, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    }
}

// ───────────────────────── instance unique ─────────────────────────

/// Prend le mutex ; si une autre instance tourne, la fait s'arrêter (événement) puis prend sa place.
fn prendre_instance() -> Option<HANDLE> {
    unsafe {
        let stop = CreateEventW(None, TRUE, FALSE, STOP_NOM).ok()?;
        for essai in 0..60 {
            let m = CreateMutexW(None, FALSE, MUTEX_NOM).ok()?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                let _ = ResetEvent(stop);
                let _ = CloseHandle(stop);
                return Some(m);
            }
            let _ = CloseHandle(m);
            if essai == 0 {
                log("une autre instance tourne : demande d'arrêt");
            }
            let _ = SetEvent(stop);
            Sleep(100);
        }
        let _ = CloseHandle(stop);
        None
    }
}

fn arreter_instance() {
    unsafe {
        if let Ok(stop) = OpenEventW(EVENT_MODIFY_STATE, FALSE, STOP_NOM) {
            let _ = SetEvent(stop);
            let _ = CloseHandle(stop);
            // Attend que l'instance ait disparu (mutex libéré), 5 s au maximum.
            for _ in 0..50 {
                match OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), FALSE, MUTEX_NOM) {
                    Ok(m) => {
                        let _ = CloseHandle(m);
                        Sleep(100);
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

/// Événement d'arrêt (créé/ouvert par l'instance qui joue).
pub fn evenement_arret() -> Option<HANDLE> {
    unsafe { CreateEventW(None, TRUE, FALSE, STOP_NOM).ok() }
}

pub fn arret_demande(ev: HANDLE) -> bool {
    unsafe { WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 }
}

// ───────────────────────── lecture ─────────────────────────

fn jouer(video: &std::path::Path, stop: HANDLE) -> i32 {
    unsafe {
        let chemin = match std::fs::canonicalize(video) {
            Ok(p) => p.to_string_lossy().trim_start_matches(r"\\?\").to_string(),
            Err(_) => {
                log(&format!("vidéo introuvable : {}", video.display()));
                return SORTIE_VIDEO_INTROUVABLE;
            }
        };
        log(&format!("lecture : {chemin}"));

        let init = (|| -> windows::core::Result<()> {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)
        })();
        if let Err(err) = init {
            log(&format!("Media Foundation indisponible : {err}"));
            return SORTIE_LECTURE;
        }

        let r = (|| -> windows::core::Result<i32> {
            // Fenêtre derrière les icônes.
            let (parent, desc) = trouver_parent().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let (ox, oy, w, h, ecrans) = lire_ecrans();
            log(&format!("parent : {desc} ; bureau virtuel {w}x{h}, {} écran(s)", ecrans.len()));
            let hwnd = creer_fenetre(parent, ox, oy, w, h)?;
            let _ = SetWindowPos(hwnd, placer_apres(hwnd, parent), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            wk_sous_nous(hwnd, parent);
            {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let st = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let mut a = 0u8;
                let mut fl = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                let _ = GetLayeredWindowAttributes(hwnd, None, Some(&mut a), Some(&mut fl));
                log(&format!("fenêtre : style=0x{st:X} exstyle=0x{ex:X} alpha={a} flags={} visible={}", fl.0, IsWindowVisible(hwnd).as_bool()));
            }

            // Périphérique D3D11 partagé avec le décodeur matériel.
            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device = device.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let ctx = ctx.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            if let Ok(mt) = device.cast::<ID3D10Multithread>() {
                let _ = mt.SetMultithreadProtected(TRUE);
            }
            let mut jeton = 0u32;
            let mut mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut jeton, &mut mgr)?;
            let mgr = mgr.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            mgr.ResetDevice(&device, jeton)?;

            // Moteur média en mode frame server (pas de HWND de lecture : on récupère les images sur GPU).
            let notif: IMFMediaEngineNotify = Notif { hwnd: hwnd.0 as isize }.into();
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notif)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &mgr)?;
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let fabrique: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = fabrique.CreateInstance(0, &attrs)?;
            engine.SetLoop(TRUE)?;
            engine.SetMuted(TRUE)?;
            engine.SetVolume(0.0)?;

            let mut etat = Etat {
                hwnd,
                engine: engine.clone(),
                _mgr: mgr,
                device,
                ctx,
                swap: None,
                dcomp: None,
                sw: w,
                sh: h,
                ox,
                oy,
                moniteurs: ecrans,
                vw: 0,
                vh: 0,
                charge: false,
                en_pause: false,
                verrouille: false,
                ecran_eteint: false,
                timer_rendu: false,
            };
            creer_swap(&mut etat)?;
            ETAT.with(|c| *c.borrow_mut() = Some(etat));

            // Évènements système : session verrouillée, écran éteint, redémarrage de l'explorateur.
            let _ = WTSRegisterSessionNotification(hwnd, 0);
            let _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
            SetTimer(hwnd, ID_VERIF, PERIODE_VERIF_MS, None);

            engine.SetSource(&BSTR::from(chemin.as_str()))?;

            // Boucle de messages : attend aussi l'événement d'arrêt (aucune boucle active).
            let mut msg = MSG::default();
            'boucle: loop {
                let r = MsgWaitForMultipleObjects(Some(&[stop]), FALSE, INFINITE, QS_ALLINPUT);
                if r == WAIT_OBJECT_0 {
                    log("arrêt demandé");
                    break;
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break 'boucle;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            // Nettoyage : moteur, GPU, fenêtre.
            let _ = KillTimer(hwnd, ID_VERIF);
            let _ = KillTimer(hwnd, ID_RENDU);
            let _ = engine.Shutdown();
            ETAT.with(|c| *c.borrow_mut() = None);
            let _ = DestroyWindow(hwnd);
            Ok(CODE_SORTIE.load(Ordering::SeqCst))
        })();

        let _ = MFShutdown();
        restaurer_bureau();
        match r {
            Ok(code) => code,
            Err(err) => {
                log(&format!("échec : {err}"));
                SORTIE_LECTURE
            }
        }
    }
}

// ───────────────────────── main ─────────────────────────

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    tronquer_journal();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("--stop") => {
            log("--stop");
            arreter_instance();
            SORTIE_OK
        }
        Some(mode @ ("--video" | "--youtube")) if args.len() >= 2 => {
            let cible = args[1].clone();
            log(&format!("démarrage {mode} {cible}"));
            demarrer(mode == "--youtube", &cible)
        }
        _ => {
            log("usage : JarvisFond.exe --video <chemin> | --youtube <url> | --stop");
            SORTIE_USAGE
        }
    };
    std::process::exit(code);
}

fn demarrer(youtube: bool, cible: &str) -> i32 {
    // Prend la place d'une éventuelle instance précédente.
    let Some(_mutex) = prendre_instance() else {
        log("impossible de prendre la place de l'ancienne instance");
        return SORTIE_LECTURE;
    };
    let Some(stop) = evenement_arret() else {
        log("événement d'arrêt indisponible");
        return SORTIE_LECTURE;
    };
    let video = if youtube {
        match youtube::telecharger(cible, stop) {
            Ok(Some(p)) => p,
            Ok(None) => return SORTIE_OK, // arrêt demandé pendant le téléchargement
            Err((code, msg)) => {
                log(&msg);
                return code;
            }
        }
    } else {
        PathBuf::from(cible)
    };
    let code = jouer(&video, stop);
    if code == SORTIE_OK {
        log("fermeture normale");
    }
    code
}

/// Journalise un message d'erreur une seule fois par exécution (évite d'inonder le journal à chaque image).
fn log_une_fois(msg: &str) {
    use std::sync::atomic::AtomicBool;
    static DEJA: AtomicBool = AtomicBool::new(false);
    if !DEJA.swap(true, Ordering::SeqCst) {
        log(msg);
    }
}

/// Position dans l'ordre Z : sous SHELLDLL_DefView (les icônes restent dessus) quand le parent est Progman,
/// tout en bas sinon.
fn placer_apres(hwnd: HWND, parent: HWND) -> HWND {
    unsafe {
        if let Ok(dv) = FindWindowExW(parent, None, w!("SHELLDLL_DefView"), PCWSTR::null()) {
            if !dv.is_invalid() && dv != hwnd {
                return dv;
            }
        }
        HWND_BOTTOM
    }
}

/// 24H2 : ordre Z voulu = [icônes (DefView), notre fenêtre, WorkerW du fond d'écran Windows].
fn wk_sous_nous(hwnd: HWND, parent: HWND) {
    unsafe {
        if let Ok(wk) = FindWindowExW(parent, None, w!("WorkerW"), PCWSTR::null()) {
            if !wk.is_invalid() {
                let _ = SetWindowPos(wk, hwnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}
