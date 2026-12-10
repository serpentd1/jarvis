//! Jarvis : assistant vocal et île dynamique au-dessus de l'écran.
//! Win32 natif + dessin logiciel (tiny-skia) : pas de navigateur, très peu de RAM et de CPU.

#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn, clippy::missing_safety_doc)]

mod accounts;
mod api;
mod backdrop;
mod brain;
mod cerveau;
mod config;
mod data;
mod extra;
mod fond;
mod gfx;
mod ia;
mod ile_settings;
mod imprimante;
mod reglages;
mod reglage_voix;
mod reprise;
mod island;
mod island_cards;
mod island_big;
mod island_draw;
mod jarvis_data;
#[path = "../../registre/src/jeton.rs"]
mod jeton; // le même fichier que le registre : jeton des API locales (X-Jarvis-Jeton)
#[path = "../../registre/src/pilotage.rs"]
mod pilotage; // idem : arrêt d'urgence et bandeau « Jarvis pilote »
mod pilote;
#[path = "../../registre/src/securite.rs"]
mod securite; // idem : contenu non fiable, outils sensibles
#[path = "../../registre/src/json_sur.rs"]
mod json_sur; // idem : lecture/écriture sûres des JSON (.corrompu, .bak, écriture atomique)
mod jarvis_link;
mod preview;
mod pai;
mod profils;
mod pouvoirs;
mod pronote;
mod settings;
mod studio;
mod studio_api;
mod agent_ile;
mod sys;
mod telephone;
mod widgets;

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use chrono::{Local, NaiveDate, NaiveTime, Timelike};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use backdrop::Backdrop;
use config::{Config, Place};
use data::{Data, Job, Msg};
use extra::{DCmd, MCmd};
use pronote::PJob;
use gfx::{Fonts, Theme};
use settings::F;
use sys::wide;
use widgets::{Action, Hit, Kind, Look};

const MAIN_CLASS: &str = "JarvisBarreMain";
const WIDGET_CLASS: &str = "JarvisBarreWidget";
const ILE_CLASS: &str = "JarvisBarreIle";

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_SHOW: u32 = WM_APP + 3;
const WM_APP_QUIT: u32 = WM_APP + 4;
/// Demande à Jarvis de passer en mode Dynamic Island (`givre.exe --ile`).
const WM_APP_ILE: u32 = WM_APP + 5;
/// Ouvrir le menu (bouton « ••• » de l'île).
const WM_APP_MENU: u32 = WM_APP + 6;
/// Une image de l'île : envoyé par le fil des images à chaque rafraîchissement de l'écran (sys::images).
const WM_APP_FRAME: u32 = WM_APP + 7;

const T_CLOCK: usize = 1;
const T_VIS: usize = 2;
const T_WEATHER: usize = 3;
const T_HOLI: usize = 4;
const T_SAVE: usize = 5;
const T_RETRY: usize = 6;
const T_SAFE: usize = 7;
const T_SYNC: usize = 8;
const T_PRONOTE: usize = 9;
const T_ILE_CLOCK: usize = 10;
const T_ILE_ANIM: usize = 11;
const T_ILE_LEAVE: usize = 12;
const T_RING: usize = 13;
const T_ILE_FX: usize = 14;
const T_ILE_OPEN: usize = 15;
const T_ILE_SLOW: usize = 16;
const T_ILE_WATCH: usize = 17;
const T_JDATA: usize = 18;
const T_BIG_WATCH: usize = 19;
/// Jarvis parle : l'île se redessine souvent pour montrer sa phrase mot par mot.
const T_JARVIS_SAY: usize = 20;

static MAIN: AtomicIsize = AtomicIsize::new(0);

struct Slot {
    kind: Kind,
    hwnd: HWND,
    hits: Vec<Hit>,
    m: i32,
}

pub struct App {
    main: HWND,
    cfg: Config,
    fonts: Fonts,
    backdrop: Option<Backdrop>,
    data: Data,
    slots: Vec<Slot>,
    shown: bool,
    edit: bool,
    icon: HICON,
    month_off: i32,
    dpi: f32,
    jobs: Sender<Job>,
    rx: Receiver<Msg>,
    last_day: Option<NaiveDate>,
    last_block: Option<String>,
    /// Lien (+ recherche Outlook) ouvert quand on clique sur la dernière notification.
    notif_link: Option<(String, String)>,
    status: String,
    taskbar_created: u32,
    drag: Option<Drag>,
    media_tx: Sender<MCmd>,
    discord_tx: Sender<DCmd>,
    winnotif_tx: Sender<()>,
    winnotif_on: Arc<std::sync::atomic::AtomicBool>,
    printer_ip: Arc<Mutex<String>>,
    /// Fil de l'imprimante 3D (ordres, caméra), « chercher sur le Wi-Fi », suivi de la fin d'impression.
    printer: imprimante::Lien,
    printer_cherche: Arc<std::sync::atomic::AtomicBool>,
    printer_suivi: imprimante::Suivi,
    pn_tx: Sender<PJob>,
    sel_day: Option<NaiveDate>,
    /// Dynamic Island (mode « barre en haut de l'écran »).
    ile: Option<island::Island>,
    ile_fonts: Option<(usize, Fonts)>,
    ile_last_act: Option<Action>,
    ile_last_mode: island::Mode,
    fx_cur: Option<u32>,
    /// Animation de taille ou de sortie en cours (avancée à chaque image).
    anim_on: bool,
    /// Les effets de l'île veulent des images calées sur le rafraîchissement de l'écran : au plus une toutes
    /// les N ms (0 = à chaque rafraîchissement). None = pas d'effet, ou une simple minuterie lente.
    fx_vsync: Option<u32>,
    /// Un redessin est attendu à la prochaine image (souris, saisie…) : plusieurs demandes = un seul dessin.
    redraw: bool,
    /// Images en cours (pour repartir d'un temps propre quand elles reprennent).
    images_on: bool,
    last_frame: std::time::Instant,
    /// Dernier dessin de l'île (pour espacer régulièrement les animations continues).
    last_render: std::time::Instant,
    /// Temps moyen d'une image de l'île (dessin + affichage), en ms.
    cout_image: f32,
    /// Rafraîchissements de l'écran qu'il faut au moins entre deux images (selon `cout_image`).
    pas_tenable: f32,
    /// En train de traiter une image du fil des images (les dessins demandés ailleurs attendent la suivante).
    dans_image: bool,
    /// Dernier pas de la carte de la mémoire (placement par forces, 60 pas par seconde).
    mem_pas: std::time::Instant,
    clocks: island::Clocks,
    chat: island::Chat,
    jarvis: island::Jarvis,
    notifs: Vec<island::INotif>,
    ring: Option<island::Ring>,
    discord_unread: Option<u32>,
    pending: HashMap<u64, (Origin, usize, bool)>,
    api_port: Arc<AtomicU32>,
    notif_next: u64,
    out: data::Out,
    jarvis_cmds: u32,
    jarvis_day: Option<NaiveDate>,
    clips: Vec<String>,
    clip_skip: Option<String>,
    /// Sections de Jarvis (grande île et onglets).
    jd: jarvis_data::JData,
    mem: jarvis_data::MemGraph,
    ui: island_big::BigUi,
    /// Corps des mails déjà téléchargés (cache), requêtes /mail en attente, question sur un mail.
    mail_bodies: HashMap<String, String>,
    mail_waiters: Vec<(String, usize, Sender<(u16, String)>)>,
    mail_ai: island::MailAi,
    mail_ask_wait: Option<(String, usize, String, u64)>,
    /// Question « tu confirmes ? » d'un pouvoir sur le PC, en attente du « oui » dans le chat.
    pc_confirm: Option<u64>,
}

/// Glisser un widget : position du curseur et du widget au moment du clic.
struct Drag {
    hwnd: HWND,
    sx: i32,
    sy: i32,
    px: i32,
    py: i32,
    moved: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Accès à l'état (None si déjà utilisé : évite toute panique quand Windows rappelle en cascade).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| {
        let mut g = c.try_borrow_mut().ok()?;
        g.as_mut().map(f)
    })
}

fn snap(v: i32, g: i32) -> i32 {
    if g <= 1 { v } else { ((v as f32 / g as f32).round() as i32) * g }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32)
}

/// Disposition par défaut : deux colonnes en haut à droite de l'écran.
pub fn default_places(cfg: &Config, dpi: f32) -> Vec<(Kind, Place)> {
    let wa = sys::work_area();
    let s = dpi * cfg.scale;
    let cw = (widgets::W * s).round() as i32;
    let gap = (16.0 * dpi) as i32;
    let edge = (28.0 * dpi) as i32;
    let x1 = wa.right - edge - cw;
    let x2 = x1 - gap - cw;
    let x3 = x2 - gap - cw;
    let x4 = x3 - gap - cw;
    let h = |k: Kind| (widgets::size(k, cfg, true).1 * s).round() as i32 + gap;
    let y0 = wa.top + edge;
    let p = |x, y| Place { x, y, scale: 1.0 };
    vec![
        (Kind::Clock, p(x1, y0)),
        (Kind::Weather, p(x1, y0 + h(Kind::Clock))),
        (Kind::Printer, p(x1, y0 + h(Kind::Clock) + h(Kind::Weather))),
        (Kind::Calendar, p(x2, y0)),
        (Kind::Countdown, p(x2, y0 + h(Kind::Calendar))),
        (Kind::Music, p(x2, y0 + h(Kind::Calendar) + h(Kind::Countdown))),
        (Kind::Mail, p(x3, y0)),
        (Kind::Discord, p(x3, y0 + h(Kind::Mail))),
        (Kind::Grades, p(x3, y0 + h(Kind::Mail) + h(Kind::Discord))),
        (Kind::NextClass, p(x4, y0)),
        (Kind::Homework, p(x4, y0 + h(Kind::NextClass))),
        (Kind::School, p(x4, y0 + h(Kind::NextClass) + h(Kind::Homework))),
    ]
}

impl App {
    fn theme(&self) -> Theme {
        let dark = match self.cfg.theme {
            0 => true,
            1 => false,
            _ => !sys::apps_light_theme(),
        };
        let acc = if self.cfg.accent_auto {
            self.backdrop.as_ref().map(|b| b.accent).unwrap_or(self.cfg.accent)
        } else {
            self.cfg.accent
        };
        Theme::new(dark, acc, self.cfg.opacity)
    }

    fn place(&self, k: Kind) -> Place {
        self.cfg.places.get(k.key()).copied().unwrap_or(Place { x: 100, y: 100, scale: 1.0 })
    }

    fn ensure_places(&mut self) {
        let (sw, sh) = sys::screen_size();
        for (k, p) in default_places(&self.cfg, self.dpi) {
            let ok = self
                .cfg
                .places
                .get(k.key())
                .map(|q| q.x > -200 && q.y > -200 && q.x < sw - 40 && q.y < sh - 40)
                .unwrap_or(false);
            if !ok {
                self.cfg.places.insert(k.key().to_string(), p);
            }
        }
    }

    fn ensure_backdrop(&mut self) {
        let ile = self.cfg.ile.on && (self.cfg.ile.blur || self.cfg.ile.g_flou == 1);
        if !(self.cfg.blur || self.cfg.accent_auto || ile) {
            self.backdrop = None;
            return;
        }
        match &mut self.backdrop {
            Some(b) => b.set_blur(if self.cfg.ile.on { self.cfg.ile.blur_amount } else { self.cfg.blur_amount }),
            None => {
                let (sw, sh) = sys::screen_size();
                let amount = if self.cfg.ile.on { self.cfg.ile.blur_amount } else { self.cfg.blur_amount };
                self.backdrop = Some(Backdrop::load(sw, sh, amount));
            }
        }
    }

    fn render(&mut self, i: usize) {
        let theme = self.theme();
        let kind = self.slots[i].kind;
        let place = self.place(kind);
        let look = Look {
            cfg: &self.cfg,
            fonts: &self.fonts,
            theme: &theme,
            backdrop: self.backdrop.as_ref(),
            dpi: self.dpi,
            edit: self.edit,
            sel: self.sel_day,
        };
        let now = Local::now().naive_local();
        if let Some((pm, m, hits)) = widgets::render(kind, &look, &self.data, place, self.month_off, now) {
            unsafe { gfx::present(self.slots[i].hwnd, &pm, place.x - m, place.y - m) };
            self.slots[i].hits = hits;
            self.slots[i].m = m;
        }
    }

    fn render_all(&mut self) {
        for i in 0..self.slots.len() {
            self.render(i);
        }
    }

    fn render_kind(&mut self, k: Kind) {
        if let Some(i) = self.slots.iter().position(|s| s.kind == k) {
            self.render(i);
        }
    }

    /// Crée / détruit les fenêtres selon les widgets activés.
    /// Un petit son de la barre, au volume réglé, plus bas le soir (après 21 h et avant 7 h).
    fn bruit(&self, s: sys::Son) {
        if !self.cfg.ile.sons {
            return;
        }
        let h = Local::now().hour();
        let soir = if h >= 21 || h < 7 { 0.45 } else { 1.0 };
        sys::son(s, self.cfg.ile.sons_volume * soir);
    }

    /// Souris sur l'île : on redessine seulement quand le bouton survolé change (lueur).
    /// Renvoie `true` quand l'élément survolé a changé (c'est le seul cas où un redessin est utile).
    fn ile_survol(&mut self, x: i32, y: i32) -> bool {
        let effets = self.cfg.ile.effets || self.cfg.ile.g_survol;
        let Some(st) = &mut self.ile else { return false };
        let (fx, fy) = (x as f32, y as f32);
        let avant = st.survol;
        st.souris = Some((fx, fy));
        st.survol = st.hits.iter().rposition(|h| fx >= h.x && fx < h.x + h.w && fy >= h.y && fy < h.y + h.h);
        let bouge = st.survol != avant;
        let change = effets && bouge;
        // souris sur la barre du haut de l'île : le bouton IA apparaît (réglage « au survol »)
        let (_, top) = island_draw::margins(&self.cfg.ile);
        let k = st.echelle;
        let haut = fy >= top * k && fy < (top + 42.0) * k;
        let haut_change = haut != st.haut;
        st.haut = haut;
        if change || (haut_change && self.cfg.ile.ia_bouton == 0) {
            self.ile_redessin();
        }
        bouge
    }

    /// Niveau de l'IA (bouton IA de l'île, Paramètres ou voix) : 0 complète, 1 semi (le modèle léger,
    /// moins d'outils), 2 coupée (plus aucune question à une IA).
    fn ia_niveau(&mut self, n: usize) {
        let n = n.min(2);
        let avant = self.cfg.ile.ia_niveau;
        if self.cfg.ia_mode != 2 {
            self.cfg.ia_mode_fort = self.cfg.ia_mode;
        }
        self.cfg.ile.ia_niveau = n;
        match n {
            1 => self.cfg.ia_mode = 2,
            0 if self.cfg.ia_mode == 2 => self.cfg.ia_mode = if self.cfg.ia_mode_fort == 2 { 0 } else { self.cfg.ia_mode_fort },
            _ => {}
        }
        ia::regler_coupee(n == 2);
        if n == 2 && avant != 2 {
            // plus aucune requête vers une IA : on libère ce que la barre garde, puis Jarvis.exe, Python, LM Studio, Ollama s'arrêtent
            cerveau::oublier();
            ia::liberer_caches();
            self.jd = jarvis_data::JData::default();
            self.chat.error.clear();
            jarvis_link::couper_ia(self.cfg.ile.jarvis_path.clone(), self.cfg.stop_lmstudio);
        } else if n != 2 && avant == 2 {
            jarvis_link::rallumer_ia(self.cfg.ile.jarvis_path.clone());
        }
        self.status = match n {
            0 => "IA complète : la grosse IA, avec tous ses outils.".into(),
            1 => "IA semi : la petite IA, plus légère, avec moins d'outils.".into(),
            _ => "IA coupée : seule la barre reste en mémoire (Jarvis, Python, LM Studio et Ollama sont arrêtés).".into(),
        };
        self.bruit(sys::Son::Clic);
        self.ia_change(false);
        self.ile_render();
    }

    /// Mode de l'IA ou profil du PC changé dans la grande application. `voix` : le profil a changé, la
    /// transcription de la voix suit (écrite par Jarvis dans config.toml, prise au prochain démarrage).
    fn ia_change(&mut self, voix: bool) {
        let p = profil_en_service(&self.cfg);
        ia::regler_mode(self.cfg.ia_mode, p.id);
        config::save(&self.cfg);
        if voix {
            let (modele, appareil, precision) = profils::voix(p, &profils::materiel_connu().unwrap_or_default());
            for (cle, valeur) in [("appareil", appareil), ("precision", precision), ("modele", modele)] {
                self.jact("parametres", serde_json::json!({"section": "transcription", "cle": cle, "valeur": valeur}));
            }
        }
    }

    /// PAI modifié (Paramètres ou voix) : on le recopie pour le fil de Pronote et on recalcule les cours.
    fn pai_change(&mut self) {
        pai::regler(&self.cfg.pronote.pai);
        pai::appliquer(&self.cfg.pronote.pai, &mut self.data.pronote, Local::now().date_naive());
        config::save(&self.cfg);
        self.status = "Emploi du temps enregistré".into();
    }

    fn sync_slots(&mut self) {
        let mut i = 0;
        while i < self.slots.len() {
            if !self.slots[i].kind.enabled(&self.cfg) {
                let s = self.slots.remove(i);
                unsafe { DestroyWindow(s.hwnd) };
            } else {
                i += 1;
            }
        }
        for k in Kind::ALL {
            if k.enabled(&self.cfg) && !self.slots.iter().any(|s| s.kind == k) {
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        wide(WIDGET_CLASS).as_ptr(),
                        wide("Jarvis").as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    )
                };
                if hwnd.is_null() {
                    continue;
                }
                self.slots.push(Slot { kind: k, hwnd, hits: Vec::new(), m: 0 });
                if self.shown {
                    let i = self.slots.len() - 1;
                    self.render(i);
                    unsafe {
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        sys::pin_to_desktop(hwnd);
                    }
                }
            }
        }
    }

    /// Remet les widgets à leur place : juste au-dessus du bureau (sous les fenêtres normales),
    /// ou devant tout en mode édition pour pouvoir les déplacer.
    fn place_all(&self) {
        for s in &self.slots {
            unsafe {
                if self.edit {
                    sys::raise(s.hwnd)
                } else {
                    sys::pin_to_desktop(s.hwnd)
                }
            };
        }
    }

    fn set_shown(&mut self, show: bool) {
        if show == self.shown {
            return;
        }
        self.shown = show;
        unsafe {
            if show {
                self.last_day = None;
                self.render_all();
                for s in &self.slots {
                    ShowWindow(s.hwnd, SW_SHOWNOACTIVATE);
                }
                self.place_all();
                self.tick();
            } else {
                for s in &self.slots {
                    ShowWindow(s.hwnd, SW_HIDE);
                }
                KillTimer(self.main, T_CLOCK);
                sys::trim_memory();
            }
        }
    }

    /// Les widgets restent sur le bureau, sous les fenêtres normales. Pour économiser la mémoire et
    /// le processeur, ils sont cachés (plus aucun dessin) seulement quand UNE fenêtre recouvre tout
    /// le bureau, et réaffichés dès qu'un bout du bureau redevient visible.
    fn check_visibility(&mut self) {
        if self.cfg.ile.on {
            // l'île se cache en plein écran ; les widgets du bureau (ex-Givre) restent si « widgets » est coché
            self.ile_fullscreen_check();
        }
        if !self.cfg.widgets {
            self.set_shown(false);
            return;
        }
        let block = if self.cfg.hide_when_windows && !self.edit { sys::covering_window() } else { None };
        if block != self.last_block {
            match &block {
                Some(b) => sys::log(&format!("widgets en pause (bureau recouvert par : {b})")),
                None => sys::log("widgets affichés (bureau visible)"),
            }
            self.last_block = block.clone();
        }
        let was = self.shown;
        self.set_shown(block.is_none());
        if self.shown && was {
            self.place_all();
        }
    }

    /// Mise à jour de l'heure, calée sur le changement de minute (ou de seconde).
    fn tick(&mut self) {
        if !self.shown {
            return;
        }
        let now = Local::now();
        let today = now.date_naive();
        if self.last_day != Some(today) {
            self.last_day = Some(today);
            self.render_all();
        } else {
            self.render_kind(Kind::Clock);
            self.render_kind(Kind::NextClass);
        }
        let ms = now.timestamp_subsec_millis().min(999);
        let wait = if self.cfg.clock.seconds && self.cfg.clock.on { 1000 - ms } else { (60 - now.second()) * 1000 - ms };
        unsafe { SetTimer(self.main, T_CLOCK, wait + 20, None) };
    }

    fn refresh_weather(&self) {
        let _ = self.jobs.send(Job::Weather(self.cfg.weather.lat, self.cfg.weather.lon));
    }

    fn refresh_holidays(&self) {
        let _ = self.jobs.send(Job::Holidays(self.cfg.countdown.academie.clone()));
    }

    fn sync(&self) {
        if !self.cfg.mail.on {
            return; // mails et agenda désactivés (page Comptes)
        }
        let _ = self.jobs.send(Job::Sync(accounts::SyncCfg {
            ms_client: accounts::ms_client_id(&self.cfg.mail.ms_client),
            ai: self.cfg.mail.ai,
        }));
    }

    fn pn_sync(&self) {
        if self.cfg.pronote.on {
            // Pronote désactivé : on ne l'interroge plus (ni notes ni devoirs en notification)
            let _ = self.pn_tx.send(PJob::Sync(self.cfg.pronote.google));
        }
    }

    /// Lit la capture du QR code Pronote dans le presse-papiers.
    fn paste_qr(&mut self) {
        self.status = match sys::clipboard_image() {
            None => "Aucune image dans le presse-papiers : fais Win+Maj+S sur le QR code Pronote, puis clique « Coller ».".into(),
            Some((w, h, px)) => match pronote::read_qr(w, h, &px) {
                Ok(q) => {
                    self.cfg.pn_qr = q;
                    "QR code Pronote lu. Tape ton code à 4 chiffres, puis « Se connecter ».".into()
                }
                Err(e) => e,
            },
        };
    }

    fn pn_login(&mut self) {
        let pin = self.cfg.pn_pin.trim().to_string();
        if self.cfg.pn_qr.is_empty() {
            self.status = "Colle d'abord la capture du QR code (bouton « Coller »).".into();
        } else if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
            self.status = "Le code doit faire 4 chiffres.".into();
        } else {
            let _ = self.pn_tx.send(PJob::Login(self.cfg.pn_qr.clone(), pin));
            self.status = "Connexion à Pronote…".into();
        }
        self.cfg.pn_pin.clear();
    }

    fn refresh_accounts(&self) {
        let _ = self.jobs.send(Job::Accounts);
    }

    fn update_printer_ip(&self) {
        let on = self.cfg.printer.on;
        *self.printer_ip.lock().unwrap() = if on { self.cfg.printer.ip.trim().to_string() } else { String::new() };
        self.printer_cherche.store(on && self.cfg.printer.cherche, Ordering::Relaxed);
    }

    /// Fin, arrêt ou pause d'une impression : sonnerie dans l'île et Jarvis le dit (réglages de la page Imprimante).
    fn printer_fin(&mut self, fin: imprimante::Fin) {
        let nom = imprimante::nom_fichier(&self.printer_suivi.fichier);
        let quoi = if nom.is_empty() { String::new() } else { format!(" « {nom} »") };
        let (titre, phrase) = match fin {
            imprimante::Fin::Terminee => ("Impression terminée", format!("Ton impression{quoi} est terminée !")),
            imprimante::Fin::Arretee => ("Impression arrêtée", format!("L'impression{quoi} s'est arrêtée.")),
            imprimante::Fin::Pause => ("Impression en pause", format!("L'impression{quoi} est en pause : va voir l'imprimante.")),
        };
        sys::log(&format!("imprimante : {titre}"));
        if self.cfg.printer.alarme {
            self.ile_ring(titre.to_string());
        } else {
            self.notify(island::Src::Jarvis, titre, &phrase, None);
        }
        if self.cfg.printer.voix {
            std::thread::spawn(move || {
                let _ = jarvis_link::post("/dire", serde_json::json!({"texte": phrase}), 3);
            });
        }
    }

    /// Coupe la voix (le Python de Jarvis : « Hey Jarvis », Whisper, la voix) ou la rallume. La barre reste.
    fn voix_basculer(&mut self) {
        if ia::coupee() {
            self.ui.msg = "J'allume l'IA (une dizaine de secondes)…".into();
            let n = if self.cfg.ia_mode == 2 { 1 } else { 0 };
            self.ia_niveau(n);
            self.bruit(sys::Son::Allume);
        } else {
            self.ui.msg = "Je coupe l'IA : il ne reste que la barre en mémoire.".into();
            self.ia_niveau(2);
            self.bruit(sys::Son::Eteint);
        }
    }

    /// L'imprimante 3D dans /etat (pour l'IA et l'assistant vocal).
    fn printer_json(&self) -> serde_json::Value {
        let p = &self.data.printer;
        if !self.cfg.printer.on {
            return serde_json::json!({"active": false});
        }
        serde_json::json!({
            "active": true,
            "connectee": p.online,
            "nom": p.name,
            "etat": imprimante::status_label(p.status),
            "en_cours": p.online && imprimante::is_active(p.status),
            "fichier": imprimante::nom_fichier(&p.file),
            "progression": p.progress,
            "reste_min": p.left_min,
            "couche": p.layer,
            "couches": p.total,
            "buse": p.nozzle,
            "plateau": p.bed,
            "lumiere": p.light,
        })
    }

    /// Résultat de « chercher l'imprimante sur le Wi-Fi ».
    fn printer_found(&mut self, ip: String, nom: String) {
        if ip.is_empty() {
            self.ui.printer_msg = "Aucune imprimante trouvée sur ce Wi-Fi. Est-elle allumée ?".into();
            return;
        }
        let nom = if nom.trim().is_empty() { "Imprimante 3D".to_string() } else { nom };
        self.ui.printer_msg = format!("{nom} : {ip}");
        if self.cfg.printer.ip.trim() != ip {
            let premiere = self.cfg.printer.ip.trim().is_empty();
            self.cfg.printer.ip = ip.clone();
            config::save(&self.cfg);
            self.update_printer_ip();
            if premiere {
                self.notify(island::Src::Jarvis, "Imprimante 3D connectée", &format!("{nom} ({ip}) : Jarvis suit tes impressions."), None);
            }
        }
    }

    /// Ouvre le slicer (Elegoo Slicer, OrcaSlicer, Cura, PrusaSlicer…) : celui des réglages, sinon le premier trouvé.
    fn printer_slicer(&mut self) {
        match trouver_slicer(&self.cfg.printer.app) {
            Some(p) => {
                sys::open_path(&p);
                self.ui.printer_msg = format!("J'ouvre {}", p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
            }
            None => self.ui.printer_msg = "Je ne trouve pas de slicer installé (Elegoo Slicer, OrcaSlicer, Cura…).".into(),
        }
    }

    /// Pause / reprise / arrêt / lumière / état (page Imprimante et voix). Renvoie la phrase à dire.
    fn printer_ordre(&mut self, quoi: &str) -> Result<String, String> {
        let p = self.data.printer.clone();
        if !self.cfg.printer.on {
            return Err("L'imprimante 3D est éteinte dans Jarvis (page Imprimante).".into());
        }
        if !p.online {
            return Err(if self.cfg.printer.ip.trim().is_empty() {
                let _ = self.printer.tx.send(imprimante::PCmd::Chercher);
                "Je ne trouve pas ton imprimante sur le Wi-Fi : je la cherche.".into()
            } else {
                "Ton imprimante ne répond pas. Elle est allumée ?".into()
            });
        }
        let actif = imprimante::is_active(p.status);
        let q = quoi.to_lowercase();
        let envoyer = |c: imprimante::PCmd, tx: &Sender<imprimante::PCmd>| {
            let _ = tx.send(c);
        };
        if q.contains("pause") {
            if !actif {
                return Err("Il n'y a pas d'impression en cours.".into());
            }
            envoyer(imprimante::PCmd::Pause, &self.printer.tx);
            Ok("Je mets l'impression en pause.".into())
        } else if q.contains("repren") || q.contains("continu") || q.contains("relanc") {
            if !imprimante::en_pause(p.status) {
                return Err("L'impression n'est pas en pause.".into());
            }
            envoyer(imprimante::PCmd::Reprendre, &self.printer.tx);
            Ok("L'impression reprend.".into())
        } else if q.contains("arret") || q.contains("arrêt") || q.contains("stop") || q.contains("annul") {
            if !actif {
                return Err("Il n'y a pas d'impression en cours.".into());
            }
            envoyer(imprimante::PCmd::Arreter, &self.printer.tx);
            Ok("J'arrête l'impression.".into())
        } else if q.contains("lumi") || q.contains("lampe") {
            let on = if q.contains("etein") || q.contains("étein") || q.contains("coupe") { false } else if q.contains("allum") { true } else { !p.light };
            envoyer(imprimante::PCmd::Lumiere(on), &self.printer.tx);
            Ok(if on { "J'allume la lumière de l'imprimante.".into() } else { "J'éteins la lumière de l'imprimante.".into() })
        } else {
            let nom = imprimante::nom_fichier(&p.file);
            Ok(if actif {
                let fin = (Local::now() + chrono::Duration::minutes(p.left_min)).format("%H h %M").to_string();
                let etat = if imprimante::en_pause(p.status) { "en pause" } else { "en cours" };
                format!("Impression {etat}{} : {} %, il reste {}, fin vers {fin}. Buse à {} °C, plateau à {} °C.",
                    if nom.is_empty() { String::new() } else { format!(" de {nom}") }, p.progress, imprimante::duree(p.left_min), p.nozzle, p.bed)
            } else if p.status == 9 {
                format!("L'impression{} est terminée.", if nom.is_empty() { String::new() } else { format!(" de {nom}") })
            } else {
                format!("Ton imprimante est prête ({}), rien n'est en cours.", imprimante::status_label(p.status).to_lowercase())
            })
        }
    }

    fn on_net(&mut self) {
        let mut dirty: Vec<Kind> = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Weather(Ok(w)) => {
                    self.data.weather = Some(w);
                    dirty.extend([Kind::Weather, Kind::Clock]);
                }
                Msg::Weather(Err(e)) => {
                    sys::log(&format!("météo : {e}"));
                    unsafe { SetTimer(self.main, T_RETRY, 5 * 60_000, None) };
                }
                Msg::Holidays(Ok(h)) => {
                    self.data.holidays = h;
                    dirty.extend([Kind::Calendar, Kind::Countdown]);
                }
                Msg::Holidays(Err(e)) => {
                    sys::log(&format!("vacances : {e}"));
                    self.status = e;
                    unsafe { SetTimer(self.main, T_RETRY, 5 * 60_000, None) };
                }
                Msg::Geo(Ok((name, lat, lon))) => {
                    self.cfg.weather.city = name;
                    self.cfg.weather.lat = lat;
                    self.cfg.weather.lon = lon;
                    self.data.weather = None;
                    self.status = String::new();
                    self.refresh_weather();
                    self.save_soon();
                    dirty.push(Kind::Weather);
                }
                Msg::Geo(Err(e)) => self.status = e,
                Msg::Events(ev) => {
                    self.data.events = ev;
                    dirty.push(Kind::Calendar);
                }
                Msg::Mail(mb) => {
                    self.data.mail = mb;
                    dirty.push(Kind::Mail);
                }
                Msg::Accounts(a) => self.data.accounts = a,
                Msg::Changed => {
                    self.refresh_accounts();
                    self.sync();
                }
                Msg::Status(s) => {
                    self.status = s;
                    // une clé d'API ou une IA trouvée change la page IA : on la rafraîchit
                    self.refresh_accounts();
                    self.refresh_settings();
                }
                Msg::Notify(t, b, l, f) => {
                    if self.cfg.mail.notify {
                        self.notify(island::Src::Mail, &t, &b, Some((l, f)));
                    }
                }
                Msg::Media(m) => {
                    self.data.media = m;
                    dirty.push(Kind::Music);
                }
                Msg::Discord(mut n) => {
                    n.title = sys::clean(&n.title);
                    n.body = sys::clean(&n.body);
                    // messages privés seulement, sauf option « messages des serveurs »
                    if !self.cfg.ile.discord_servers && sys::discord_is_server(&n.title) {
                        continue;
                    }
                    // même message reçu par la connexion Discord et par les notifications Windows
                    if self.data.discord.iter().any(|o| o.title == n.title && o.body == n.body) {
                        continue;
                    }
                    let fresh = Local::now().naive_local() - n.time < chrono::Duration::minutes(2);
                    if self.cfg.ile.on && fresh {
                        let (ti, bo) = (n.title.clone(), n.body.clone());
                        self.notify(island::Src::Discord, &ti, &bo, None);
                    } else if self.cfg.discord.notify && fresh && self.cfg.discord.important(&n.title, &n.body) {
                        self.notif_link = None;
                        unsafe { tray(self.main, self.icon, NIM_MODIFY, Some((n.title.as_str(), n.body.as_str()))) };
                    }
                    self.data.discord.push(n);
                    self.data.discord.sort_by_key(|n| n.time);
                    if self.data.discord.len() > 40 {
                        self.data.discord.remove(0);
                    }
                    dirty.push(Kind::Discord);
                }
                Msg::WinNotifState(s) => {
                    self.data.winnotif_state = s;
                    dirty.push(Kind::Discord);
                }
                Msg::DiscordState(s) => {
                    self.data.discord_state = s;
                    dirty.push(Kind::Discord);
                }
                Msg::Printer(p) => {
                    let en_cours = |p: &data::Printer| p.online && imprimante::is_active(p.status);
                    let avant = en_cours(&self.data.printer);
                    let fin = self.printer_suivi.update(&p);
                    let apres = en_cours(&p);
                    self.data.printer = p;
                    if avant != apres {
                        self.ile_anim();
                    }
                    if let Some(f) = fin {
                        self.printer_fin(f);
                    }
                    dirty.push(Kind::Printer);
                }
                Msg::PrinterFound(ip, nom) => self.printer_found(ip, nom),
                Msg::PrinterCam(pm) => {
                    if self.printer.cam.load(Ordering::Relaxed) {
                        self.ui.printer_cam = pm;
                    }
                }
                Msg::School(s) => {
                    if s.connected {
                        self.cfg.pn_qr.clear();
                    }
                    self.check_good_grades(&s);
                    let mut s = s;
                    pai::appliquer(&self.cfg.pronote.pai, &mut s, Local::now().date_naive());
                    self.data.pronote = s;
                    dirty.extend([Kind::NextClass, Kind::Homework, Kind::Grades, Kind::School, Kind::Calendar]);
                }
                Msg::Answer(id, r) => self.ai_answer(id, r),
                Msg::Api(req, tx) => self.api(req, tx),
                Msg::JarvisLink(st) => self.jarvis_link(st),
                Msg::PcResult(text, q) => {
                    self.pc_confirm = q;
                    if let Some(e) = self.chat.log.last_mut() {
                        e.1 = if e.1.is_empty() { text } else { format!("{}\n{text}", e.1) };
                    }
                    self.chat.asking = !self.pending.is_empty();
                    self.ile_render();
                }
                Msg::MailBody(id, r) => self.mail_body(id, r),
                Msg::IaNiveau(n) => self.ia_niveau(n as usize),
                Msg::AgentMaj => {
                    if agent_ile::actif() {
                        self.ile_wake();
                    }
                    self.ile_anim();
                    self.ile_fullscreen_check();
                    self.ile_set_watch();
                    self.ile_render();
                }
                Msg::Phone(p) => self.on_phone(p),
                Msg::JData(name, r) => self.on_jdata(name, r),
                Msg::PNotify(k, t, b) => {
                    let p = &self.cfg.pronote;
                    let hidden_grade = k == 0 && self.cfg.ile.on && !self.cfg.ile.show_grades;
                    if !hidden_grade && [p.n_grade, p.n_hw, p.n_cancel].get(k as usize).copied().unwrap_or(false) {
                        let base = &self.data.pronote.base;
                        let link = (!base.is_empty()).then(|| (format!("{base}/eleve.html"), String::new()));
                        self.notify(island::Src::Pronote, &t, &b, link);
                    }
                }
            }
        }
        if self.shown {
            dirty.sort_by_key(|k| *k as u8);
            dirty.dedup();
            for k in dirty {
                self.render_kind(k);
            }
        }
        self.ile_render();
        self.refresh_settings();
    }

    fn create_event(&mut self) {
        let d = &self.cfg.draft;
        let title = d.title.trim().to_string();
        let ds = d.date.trim();
        let date = NaiveDate::parse_from_str(ds, "%d/%m/%Y").or_else(|_| NaiveDate::parse_from_str(ds, "%Y-%m-%d"));
        let mut ts = d.time.trim().replace(['h', 'H'], ":");
        if ts.ends_with(':') {
            ts.push_str("00");
        }
        let time = if ts.is_empty() { Ok(None) } else { NaiveTime::parse_from_str(&ts, "%H:%M").map(Some) };
        let dur = d.dur.trim().parse::<i64>().unwrap_or(60);
        match (title.is_empty(), date, time) {
            (true, _, _) => self.status = "Donne un titre à l'événement.".into(),
            (_, Err(_), _) => self.status = "Date invalide (JJ/MM/AAAA).".into(),
            (_, _, Err(_)) => self.status = "Heure invalide (HH:MM).".into(),
            (false, Ok(date), Ok(time)) => {
                let _ = self.jobs.send(Job::CreateEvent(title, date, time, dur));
                self.status = "Création de l'événement…".into();
                self.cfg.draft.title.clear();
            }
        }
    }

    /// Ancienne page de « Paramètres… » : ouvre la grande appli › Paramètres sur la même page.
    fn open_settings_at(&mut self, page: usize) {
        self.open_reglages(reglages::page_de_parametres(page));
    }

    /// Ouvre la grande appli sur une page des Paramètres (n° dans reglages::PAGES).
    fn open_reglages(&mut self, page: usize) {
        self.ui.reg_page = page.min(reglages::PAGES.len() - 1);
        if let Some(st) = &mut self.ile {
            st.scroll = 0;
        }
        self.big_open("parametres");
    }

    fn save_soon(&self) {
        unsafe { SetTimer(self.main, T_SAVE, 800, None) };
    }

    // ---------- Paramètres ----------

    /// Un réglage a changé : on redessine la grande appli si elle montre les Paramètres.
    fn refresh_settings(&mut self) {
        if self.ile.as_ref().is_some_and(|s| s.view == island::View::JSettings) {
            self.ile_render();
        }
    }

    /// État des comptes, de Pronote et de l'IA, pour les pages Comptes, IA… des Paramètres.
    fn settings_info(&self) -> settings::Info {
        let p = &self.data.pronote;
        let pn = settings::PnInfo {
            connected: p.connected,
            who: if p.class.is_empty() { p.name.clone() } else { format!("{} ({})", p.name, p.class) },
            state: if !p.error.is_empty() {
                format!("Problème : {}", p.error)
            } else if let Some(u) = p.updated {
                format!("Dernière mise à jour : {}", u.format("%d/%m à %H:%M"))
            } else {
                "Chargement…".into()
            },
            qr: !self.cfg.pn_qr.is_empty(),
        };
        settings::Info {
            pn,
            mem: sys::mem_text(),
            acc: self.data.accounts.clone(),
            discord: self.data.discord_state.clone(),
            winnotif: self.data.winnotif_state.clone(),
            ia: crate::ia::vue(),
        }
    }

    fn open_settings(&mut self) {
        self.open_reglages(0);
    }

    /// Bouton d'une ligne de settings.rs dans la grande appli › Paramètres.
    fn reg_par(&mut self, code: u16) {
        use settings::K;
        let (page, idx, b) = reglages::decode_par(code);
        let info = self.settings_info();
        let Some((k, Some(f), _)) = settings::spec(page, &info).into_iter().nth(idx) else { return };
        match k {
            K::Toggle => {
                let v = settings::get_b(&self.cfg, f);
                settings::set_b(&mut self.cfg, f, !v);
                self.apply(f);
            }
            K::Slider(min, max, _, _) => {
                let pas = (max - min) / 20.0;
                let v = settings::get_f(&self.cfg, f) + if b == 0 { -pas } else { pas };
                settings::set_f(&mut self.cfg, f, v.clamp(min, max));
                self.apply(f);
            }
            K::Seg(opts) => {
                if b < opts.len() {
                    settings::set_i(&mut self.cfg, f, b);
                    self.apply(f);
                }
            }
            K::Swatch => {
                if let Some(col) = settings::ACCENTS.get(b) {
                    self.cfg.accent = *col;
                    self.cfg.accent_auto = false;
                    self.apply(F::Accent);
                }
            }
            K::Text(_) => {
                let v = if matches!(f, F::IaCle | F::DcSecret | F::PnPin) { String::new() } else { settings::get_t(&self.cfg, f) };
                self.start_typing(island::InputFor::Param(f), v);
            }
            K::Button(_) => self.apply(f),
            K::Ia => {
                if let F::IaOn(i) = f {
                    self.apply(match b {
                        1 => F::IaTop(i),
                        2 => F::IaDel(i),
                        _ => F::IaOn(i),
                    });
                }
            }
            _ => {}
        }
        self.ile_render();
    }

    /// Change un réglage de la grande appli › Paramètres demandé à la voix (clé de `reglages::entrees`),
    /// par les mêmes fonctions que les boutons de la fenêtre.
    fn reglage_voix_changer(&mut self, cle: &str, valeur: &serde_json::Value) -> Result<(), String> {
        use settings::K;
        let morceaux: Vec<&str> = cle.split(':').collect();
        match morceaux.as_slice() {
            ["ile", i] => {
                let list = ile_settings::opts();
                let o = list.get(i.parse::<usize>().map_err(|e| e.to_string())?).ok_or("réglage inconnu")?;
                let old = self.cfg.ile.clone();
                match &o.k {
                    ile_settings::K::B(f) => {
                        let want = valeur.as_bool().ok_or("il faut oui ou non")?;
                        if *f(&mut self.cfg.ile) != want {
                            ile_settings::change(o, &mut self.cfg.ile, 1);
                        }
                    }
                    ile_settings::K::N(f, min, max, _, _) => {
                        let v = valeur.as_f64().ok_or("il faut un nombre")? as f32;
                        *f(&mut self.cfg.ile) = v.clamp(*min, *max);
                    }
                    ile_settings::K::C(f, list) => {
                        let j = valeur.as_str().and_then(|s| s.parse::<usize>().ok()).filter(|j| *j < list.len()).ok_or("choix inconnu")?;
                        *f(&mut self.cfg.ile) = j;
                    }
                }
                self.ile_cfg_changed(&old);
            }
            ["par", sp, idx] => {
                let (sp, idx) = (sp.parse::<usize>().map_err(|e| e.to_string())?, idx.parse::<usize>().map_err(|e| e.to_string())?);
                let info = self.settings_info();
                let Some((k, Some(f), _)) = settings::spec(sp, &info).into_iter().nth(idx) else { return Err("réglage inconnu".into()) };
                match k {
                    K::Toggle => {
                        let want = valeur.as_bool().ok_or("il faut oui ou non")?;
                        if settings::get_b(&self.cfg, f) != want {
                            settings::set_b(&mut self.cfg, f, want);
                            self.apply(f);
                        }
                    }
                    K::Slider(min, max, _, _) => {
                        let v = valeur.as_f64().ok_or("il faut un nombre")? as f32;
                        settings::set_f(&mut self.cfg, f, v.clamp(min, max));
                        self.apply(f);
                    }
                    K::Seg(opts) => {
                        let j = valeur.as_str().and_then(|s| s.parse::<usize>().ok()).filter(|j| *j < opts.len()).ok_or("choix inconnu")?;
                        settings::set_i(&mut self.cfg, f, j);
                        self.apply(f);
                    }
                    _ => return Err("ce réglage ne se change pas à la voix".into()),
                }
            }
            _ => return Err("ce réglage ne se change pas à la voix".into()),
        }
        self.save_soon();
        self.ile_render();
        Ok(())
    }

    /// Applique un réglage modifié (aperçu en direct sur les widgets).
    fn apply(&mut self, f: F) {
        match f {
            F::Blur | F::BlurAmt | F::AccentAuto => self.ensure_backdrop(),
            F::Theme => sys::set_menu_theme(self.theme().dark),
            F::ClockOn | F::WeatherOn | F::CalOn | F::CountOn => self.sync_slots(),
            F::City => {
                self.status = format!("Recherche de « {} »…", self.cfg.weather.city);
                let _ = self.jobs.send(Job::Geocode(self.cfg.weather.city.clone()));
            }
            F::Acad => {
                self.data.holidays.clear();
                self.status.clear();
                self.refresh_holidays();
            }
            F::Autostart => sys::set_autostart(self.cfg.autostart, jarvis_link::find_exe(&self.cfg.ile.jarvis_path)),
            F::HideWin => self.check_visibility(),
            F::Edit => {
                self.edit = !self.edit;
                self.check_visibility();
            }
            F::Reset => {
                self.cfg.places.clear();
                self.ensure_places();
            }
            F::Folder => sys::open_path(&config::dir()),
            F::MailOn | F::MusicOn => self.sync_slots(),
            F::PrinterOn => {
                self.sync_slots();
                self.update_printer_ip();
            }
            F::PrinterIp => self.update_printer_ip(),
            F::AiOn | F::MsClient => {
                self.refresh_accounts();
                self.sync();
            }
            F::IaOn(i) => {
                crate::ia::basculer(i as usize);
                self.refresh_accounts();
            }
            F::IaTop(i) => {
                crate::ia::mettre_en_premier(i as usize);
                self.refresh_accounts();
            }
            F::IaDel(i) => {
                crate::ia::retirer(i as usize);
                self.refresh_accounts();
            }
            F::IaUrl | F::IaModele => {} // enregistré avec le texte (settings.rs)
            F::IaChercher => {
                self.status = "Recherche des IA sur ce PC…".into();
                let out = self.out.clone();
                std::thread::spawn(move || out.send(Msg::Status(crate::ia::chercher_locaux())));
            }
            F::IaLmStudio => sys::open_url("https://lmstudio.ai/download"),
            F::IaGemini => sys::open_url("https://aistudio.google.com/apikey"),
            F::IaGroq => sys::open_url("https://console.groq.com/keys"),
            F::GAdd => {
                let _ = self.jobs.send(Job::GoogleAdd);
            }
            F::GDel(i) => {
                let _ = self.jobs.send(Job::GoogleDel(i as usize));
            }
            F::MsAdd => {
                let _ = self.jobs.send(Job::MsAdd(accounts::ms_client_id(&self.cfg.mail.ms_client)));
            }
            F::MsDel => {
                let _ = self.jobs.send(Job::MsDel);
            }
            F::DcAdd => {
                let (id, secret) = (self.cfg.discord.id.trim().to_string(), self.cfg.discord.secret.trim().to_string());
                if id.is_empty() || secret.is_empty() {
                    self.status = "Discord : entre l'ID d'application et le secret client.".into();
                } else {
                    let _ = self.discord_tx.send(DCmd::Connect(id, secret));
                    self.status = "Discord : accepte la demande qui s'affiche dans Discord.".into();
                }
            }
            F::DcWin | F::DiscordOn => {
                self.sync_slots();
                self.winnotif_on.store(self.cfg.discord.on && self.cfg.discord.win_notifs, std::sync::atomic::Ordering::Relaxed);
                let _ = self.winnotif_tx.send(());
            }
            F::EvCreate => self.create_event(),
            F::PnNext | F::PnHw | F::PnGrades | F::PnInfo => self.sync_slots(),
            F::PnPaste => self.paste_qr(),
            F::PnLogin => self.pn_login(),
            F::PnSync => {
                self.status = "Actualisation de Pronote…".into();
                self.pn_sync();
            }
            F::PnGoogle => {
                if self.cfg.pronote.google {
                    self.status = "Copie vers Google Agenda « Pronote (Jarvis) »…".into();
                    self.pn_sync();
                }
            }
            F::PnDel => {
                let _ = self.pn_tx.send(PJob::Logout);
            }
            F::Quit => unsafe {
                PostMessageW(self.main, WM_APP_QUIT, 0, 0);
            },
            _ => {}
        }
        if self.shown {
            self.render_all();
        }
        self.save_soon();
    }

    // ---------- Souris sur les widgets ----------

    fn slot_of(&self, hwnd: HWND) -> Option<usize> {
        self.slots.iter().position(|s| s.hwnd == hwnd)
    }

    fn click(&mut self, hwnd: HWND, x: i32, y: i32) {
        let Some(i) = self.slot_of(hwnd) else { return };
        let (fx, fy) = (x as f32, y as f32);
        let act = self.slots[i]
            .hits
            .iter()
            .find(|h| fx >= h.x && fx < h.x + h.w && fy >= h.y && fy < h.y + h.h)
            .map(|h| h.act);
        match act {
            Some(Action::PrevMonth) => self.month_off -= 1,
            Some(Action::NextMonth) => self.month_off += 1,
            Some(Action::Today) => {
                self.month_off = 0;
                self.sel_day = None;
            }
            Some(Action::Refresh) => self.refresh_weather(),
            Some(Action::Day(d)) => {
                // 1er clic : affiche la journée en bas ; 2e clic sur le même jour : nouvel événement
                if self.sel_day == Some(d) {
                    self.cfg.draft.date = d.format("%d/%m/%Y").to_string();
                    self.open_settings_at(2);
                    return;
                }
                self.sel_day = Some(d);
            }
            Some(Action::Homework(n)) => {
                if let Some(h) = self.data.pronote.homework.get_mut(n as usize) {
                    h.done = !h.done;
                    let _ = self.pn_tx.send(PJob::Done(h.id.clone(), h.done));
                }
                self.accord_si_jour_fini(n as usize);
                self.render_kind(Kind::Calendar);
            }
            Some(Action::OpenPronote) => {
                let b = self.data.pronote.base.clone();
                if !b.is_empty() {
                    sys::open_url(&format!("{b}/eleve.html"));
                }
                return;
            }
            Some(Action::Prev) => {
                let _ = self.media_tx.send(MCmd::Prev);
                return;
            }
            Some(Action::Toggle) => {
                let _ = self.media_tx.send(MCmd::Toggle);
                return;
            }
            Some(Action::Next) => {
                let _ = self.media_tx.send(MCmd::Next);
                return;
            }
            Some(Action::OpenPrinter) => {
                sys::open_path(std::path::Path::new(&self.cfg.printer.app));
                return;
            }
            Some(Action::Accounts) => {
                self.open_settings_at(3);
                return;
            }
            Some(Action::OpenMail(n)) => {
                if let Some(m) = self.data.mail.mails.get(n as usize) {
                    let (l, f) = (m.link.clone(), m.find.clone());
                    self.open_mail(&l, &f);
                }
                return;
            }
            Some(Action::OpenInbox) => {
                sys::open_url("https://mail.google.com/mail/u/0/#inbox");
                return;
            }
            Some(Action::Ile(_) | Action::IleN(..)) | None => return,
        }
        self.render(i);
    }

    /// Ouvre un mail. Mail Hotmail transféré : Gmail (le mail exact) + Outlook.com avec le sujet copié,
    /// car Outlook.com ne sait pas lancer une recherche depuis une adresse web.
    fn open_mail(&mut self, link: &str, find: &str) {
        if !link.is_empty() {
            sys::open_url(link);
        }
        if !find.is_empty() {
            sys::copy_text(find);
            sys::open_url(accounts::OUTLOOK);
            self.notif_link = None;
            let t = "Sujet copié pour Outlook";
            let b = "Dans Outlook, clique sur Rechercher, fais Ctrl+V puis Entrée.";
            unsafe { tray(self.main, self.icon, NIM_MODIFY, Some((t, b))) };
        }
    }

    fn wheel(&mut self, hwnd: HWND, d: i16, ctrl: bool) {
        let Some(i) = self.slot_of(hwnd) else { return };
        let k = self.slots[i].kind;
        if (self.edit || ctrl) && !self.cfg.locked {
            let mut p = self.place(k);
            p.scale = (p.scale + 0.05 * d.signum() as f32).clamp(0.6, 2.0);
            self.cfg.places.insert(k.key().into(), p);
            self.save_soon();
        } else if k == Kind::Calendar {
            self.month_off -= d.signum() as i32;
        } else {
            return;
        }
        self.render(i);
    }

    /// Bouton gauche enfoncé : on retient le point de départ (clic simple ou glisser).
    fn press(&mut self, hwnd: HWND) -> bool {
        let Some(i) = self.slot_of(hwnd) else { return false };
        let p = self.place(self.slots[i].kind);
        let mut c = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut c) };
        self.drag = Some(Drag { hwnd, sx: c.x, sy: c.y, px: p.x, py: p.y, moved: false });
        true
    }

    /// Souris déplacée bouton enfoncé : le widget suit (aimanté à la grille).
    fn drag_to(&mut self) {
        if self.cfg.locked {
            return;
        }
        let Some(d) = &mut self.drag else { return };
        let mut c = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut c) };
        let (dx, dy) = (c.x - d.sx, c.y - d.sy);
        if !d.moved && dx * dx + dy * dy < 25 {
            return;
        }
        d.moved = true;
        let g = (self.cfg.grid * self.dpi).round() as i32;
        let (nx, ny, hwnd) = (snap(d.px + dx, g), snap(d.py + dy, g), d.hwnd);
        let Some(i) = self.slot_of(hwnd) else { return };
        let k = self.slots[i].kind;
        let mut p = self.place(k);
        if p.x == nx && p.y == ny {
            return;
        }
        p.x = nx;
        p.y = ny;
        self.cfg.places.insert(k.key().into(), p);
        self.render(i);
    }

    /// Bouton relâché : fin du glisser, ou clic simple si la souris n'a pas bougé.
    fn release(&mut self, hwnd: HWND, x: i32, y: i32) {
        match self.drag.take() {
            Some(d) if d.moved => self.save_soon(),
            _ => self.click(hwnd, x, y),
        }
    }

    fn dragging(&self) -> bool {
        self.drag.as_ref().map(|d| d.moved).unwrap_or(false)
    }

    // ---------- Dynamic Island ----------

    /// Active / désactive le mode Dynamic Island (les widgets du bureau sont cachés pendant ce temps).
    fn ile_set(&mut self, on: bool) {
        if self.cfg.ile.on != on {
            self.cfg.ile.on = on;
            self.save_soon();
        }
        unsafe {
            if on {
                if self.ile.is_none() {
                    let hwnd = CreateWindowExW(
                        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                        wide(ILE_CLASS).as_ptr(),
                        wide("Jarvis Island").as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        1,
                        1,
                        null_mut(),
                        null_mut(),
                        GetModuleHandleW(null()),
                        null(),
                    );
                    if hwnd.is_null() {
                        sys::log("île : impossible de créer la fenêtre");
                        return;
                    }
                    self.ile = Some(island::Island::new(hwnd));
                    windows_sys::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
                    sys::log("mode Dynamic Island activé");
                }
                if !self.cfg.widgets {
                    self.set_shown(false);
                }
                self.ensure_backdrop();
                self.ile_render();
                if let Some(st) = &self.ile {
                    ShowWindow(st.hwnd, SW_SHOWNOACTIVATE);
                }
                self.ile_fullscreen_check();
                SetTimer(self.main, T_SYNC, (self.cfg.ile.mail_refresh.max(1.0) * 60_000.0) as u32, None);
                SetTimer(self.main, T_ILE_SLOW, 10_000, None);
                SetTimer(self.main, T_ILE_WATCH, 1000, None);
                self.ile_slow();
            } else {
                if let Some(st) = self.ile.take() {
                    DestroyWindow(st.hwnd);
                    sys::log("mode Dynamic Island désactivé");
                }
                for t in [T_ILE_ANIM, T_ILE_LEAVE, T_ILE_OPEN, T_ILE_SLOW, T_ILE_WATCH] {
                    KillTimer(self.main, t);
                }
                SetTimer(self.main, T_SYNC, 5 * 60_000, None);
                self.check_visibility();
            }
        }
        self.update_fx(None);
    }

    /// Montre l'île (si elle s'était cachée toute seule) et relance le compte à rebours.
    fn ile_wake(&mut self) {
        let Some(st) = &mut self.ile else { return };
        st.seen = std::time::Instant::now();
        st.edge_since = None;
        let was_gone = st.gone;
        st.gone = false;
        if was_gone && !st.hidden {
            unsafe {
                ShowWindow(st.hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(st.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        // cachée par une fenêtre agrandie / plein écran : les exceptions la font revenir
        self.ile_fullscreen_check();
        self.ile_set_watch();
        if was_gone {
            self.ile_anim();
            self.ile_render();
        }
    }

    /// Suivi de la souris : 20 fois par seconde quand l'île est cachée, sinon chaque seconde.
    fn ile_set_watch(&self) {
        let hidden = self.ile.as_ref().is_some_and(|s| s.gone || s.hidden);
        unsafe { SetTimer(self.main, T_ILE_WATCH, if hidden { 50 } else { 1000 }, None) };
    }

    /// Toutes les secondes (île visible) ou 20 fois par seconde (île cachée, simple suivi de la souris) :
    /// cache l'île après N s sans survol, la fait revenir quand la souris reste collée en haut.
    fn ile_watch(&mut self) {
        let busy = self.ring.is_some() || self.jarvis.active() || agent_ile::actif();
        let c = &self.cfg.ile;
        let Some(st) = &mut self.ile else { return };
        let now = std::time::Instant::now();
        if c.always_open || !c.auto_hide || c.auto_hide_secs <= 0.0 || st.typing || st.want || st.tracking || st.toast.is_some() || busy {
            st.seen = now;
        }
        if st.gone || st.hidden {
            let mut p = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut p) };
            let (x0, x1) = st.zone;
            let mut r: RECT = unsafe { std::mem::zeroed() };
            let sur_languette = c.languette && unsafe { IsWindowVisible(st.hwnd) != 0 && GetWindowRect(st.hwnd, &mut r) != 0 } && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
            if (p.y <= 1 && p.x >= x0 - 20 && p.x <= x1 + 20) || sur_languette {
                let since = *st.edge_since.get_or_insert(now);
                if since.elapsed().as_secs_f32() >= c.reveal_secs.max(0.05) {
                    if st.hidden {
                        st.peek = true;
                    }
                    self.ile_wake();
                }
            } else {
                st.edge_since = None;
            }
        } else if c.auto_hide && !c.always_open && c.auto_hide_secs > 0.0 && st.seen.elapsed().as_secs_f32() >= c.auto_hide_secs {
            st.gone = true;
            st.peek = false;
            st.edge_since = None;
            unsafe { SetTimer(self.main, T_ILE_WATCH, 50, None) };
            self.ile_anim();
        }
    }

    /// Le service d'IA qui répond en ce moment (affiché dans l'île).
    fn ile_model(&self) -> String {
        crate::ia::actif().unwrap_or_else(|| "aucune IA".into())
    }

    /// Ajoute une clé d'API : la vérification passe sur le réseau, donc dans un thread. Le résultat part dans la barre de statut.
    fn ia_cle(&mut self, cle: String) {
        let adresse = crate::ia::adresse_saisie();
        self.status = "Vérification de la clé…".into();
        let out = self.out.clone();
        std::thread::spawn(move || {
            let message = crate::ia::ajouter_cle(&cle, &adresse).unwrap_or_else(|e| e);
            out.send(Msg::Status(message));
        });
    }

    /// Construit le contexte de dessin et appelle `f`.
    fn ile_with<T>(&self, f: impl FnOnce(&island_draw::R) -> T) -> Option<T> {
        let st = self.ile.as_ref()?;
        let mut c = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut c) };
        let (sw, _) = sys::screen_size();
        let info = (st.view == island::View::JSettings && (reglages::besoin_info(self.ui.reg_page) || !self.ui.reg_search.is_empty())).then(|| self.settings_info());
        let r = island_draw::R {
            cfg: &self.cfg,
            fonts: self.ile_fonts.as_ref().map(|x| &x.1).unwrap_or(&self.fonts),
            dpi: self.dpi,
            backdrop: self.backdrop.as_ref(),
            d: &self.data,
            st,
            clocks: &self.clocks,
            chat: &self.chat,
            ring: self.ring.as_ref(),
            jarvis: &self.jarvis,
            notifs: &self.notifs,
            discord_unread: self.discord_unread,
            now: Local::now().naive_local(),
            sw,
            mouse: (c.x, c.y),
            model: self.ile_model(),
            jarvis_cmds: self.jarvis_cmds,
            clips: &self.clips,
            mail_ai: &self.mail_ai,
            jd: &self.jd,
            mem: &self.mem,
            ui: &self.ui,
            sh: sys::screen_size().1,
            status: &self.status,
            info: info.as_ref(),
        };
        Some(f(&r))
    }

    fn ile_render(&mut self) {
        // des images tournent déjà (animation) : ce dessin est fait à la prochaine, calée sur l'écran, au lieu
        // d'une image en plus au milieu (deux images dans le même rafraîchissement : la première ne sert à rien)
        if self.images_on && !self.dans_image {
            self.redraw = true;
            return;
        }
        let debut = std::time::Instant::now();
        self.last_render = debut;
        if self.ile.as_ref().is_none_or(|s| s.hidden || (s.gone && s.slide >= 1.0)) {
            if self.languette_ok() {
                self.languette_render();
            }
            self.update_fx(None);
            return;
        }
        let font = self.cfg.ile.font;
        if self.ile_fonts.as_ref().is_none_or(|f| f.0 != font) {
            self.ile_fonts = Fonts::load_family(font).map(|f| (font, f));
        }
        let res = self.ile_with(|r| {
            let cam = matches!(island_draw::target(r).0, island::Mode::Main | island::Mode::View) && r.st.view == island::View::Printer;
            (island_draw::render(r), island_draw::fx_interval(r), cam, island_draw::scale(r))
        });
        let Some((img, fx, cam, echelle)) = res else { return };
        if let Some(st) = &mut self.ile {
            st.echelle = echelle;
        }
        if self.printer.cam.swap(cam, Ordering::Relaxed) && !cam {
            self.ui.printer_cam = None;
        }
        if let (Some((pm, x, y, hits)), Some(st)) = (img, &mut self.ile) {
            unsafe { gfx::present(st.hwnd, &pm, x, y) };
            sys::compter_image();
            let ms = debut.elapsed().as_secs_f32() * 1000.0;
            self.cout_image = if self.cout_image <= 0.0 { ms } else { self.cout_image * 0.8 + ms * 0.2 };
            st.hits = hits;
            st.win = (x, y);
            if !st.gone {
                st.zone = (x, x + pm.width() as i32);
            }
            gfx::rendre(pm);
        }
        self.update_fx(fx);
    }

    /// Minuterie des animations : démarrée seulement quand il y a quelque chose qui bouge.
    fn update_fx(&mut self, fx: Option<u32>) {
        let visible = self.ile.as_ref().is_some_and(|s| !s.hidden && !(s.gone && s.slide >= 1.0));
        let want = if visible { fx } else if self.clocks.busy() || self.ring.is_some() { Some(500) } else { None };
        // 100 ms ou moins : images calées sur le rafraîchissement de l'écran (fil des images), espacées d'au
        // moins `ms`. Une minuterie Windows (avant : 33, 40 ou 80 ms) tombe entre deux rafraîchissements :
        // les images arrivent irrégulièrement (33 puis 50 ms…) et l'animation saccade.
        self.fx_vsync = want.filter(|ms| *ms <= 100);
        let want = if self.fx_vsync.is_some() { None } else { want };
        self.images_maj();
        if want != self.fx_cur {
            self.fx_cur = want;
            unsafe {
                match want {
                    Some(ms) => SetTimer(self.main, T_ILE_FX, ms, None),
                    None => {
                        KillTimer(self.main, T_ILE_FX);
                        0
                    }
                };
            }
        }
    }

    /// Chaque minute : alarme, heure.
    fn ile_tick(&mut self) {
        let now = Local::now();
        if self.clocks.alarm_due(&self.cfg.ile, now.naive_local()) {
            let label = format!("Alarme {:02}:{:02}", self.cfg.ile.alarm_h, self.cfg.ile.alarm_m);
            self.ile_ring(label);
        }
        self.ile_render();
        let ms = now.timestamp_subsec_millis().min(999);
        let wait = (60 - now.second()) * 1000 - ms;
        unsafe { SetTimer(self.main, T_ILE_CLOCK, wait + 20, None) };
    }

    /// Toutes les 10 s : plein écran, non-lus Discord dans Chrome.
    fn ile_slow(&mut self) {
        self.ile_fullscreen_check();
        let u = if self.cfg.ile.discord_title { island::chrome_discord_unread() } else { None };
        if u != self.discord_unread {
            let old = self.discord_unread.unwrap_or(0);
            self.discord_unread = u;
            if let Some(n) = u.filter(|n| *n > old) {
                let body = format!("{n} message{} non lu{} dans l'onglet Discord de Chrome.", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" });
                self.notify(island::Src::Discord, "Discord", &body, None);
            }
            self.ile_render();
        }
    }

    /// Animations (et fin des minuteurs, durée des notifications). `depuis_image` : appelé par le fil des
    /// images (on dessine tout de suite) ; sinon par la minuterie lente : si des images tournent déjà, le
    /// dessin attend la prochaine (pas de dessin en plus, hors cadence, au milieu d'une animation).
    fn ile_fx(&mut self, depuis_image: bool) {
        for name in self.clocks.finished() {
            self.ile_ring(format!("Minuteur : {name}"));
        }
        if self.mem_active() && self.mem.moving {
            // la carte de la mémoire se place à 60 pas par seconde, quel que soit l'écran (avec un pas par image,
            // elle bougeait 2,4 fois plus vite sur un écran 144 Hz)
            let pas = std::time::Duration::from_micros(16_667);
            let n = (self.mem_pas.elapsed().as_micros() / pas.as_micros()) as u32;
            if n > 0 {
                let v = self.jd.get("memoire").cloned();
                for _ in 0..n.min(3) {
                    if !self.mem.step(v.as_ref()) {
                        break;
                    }
                }
                // en retard (pause, appli occupée) : on repart de maintenant au lieu de rattraper d'un coup
                self.mem_pas = if n > 3 { std::time::Instant::now() } else { self.mem_pas + pas * n };
            }
        }
        if let Some(msg) = self.clocks.pomo_check(self.cfg.ile.pomo_break) {
            self.ile_ring(format!("Focus : {msg}"));
        }
        if let Some(st) = &mut self.ile {
            let n = self.cfg.ile.n_secs.max(1.0);
            let mut changed = false;
            if st.toast.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs_f32() > n) {
                st.toast = None;
                changed = true;
            }
            if st.confetti.is_some_and(|t| t.elapsed().as_secs_f32() > 4.2) {
                st.confetti = None;
            }
            let mode = st.mode(self.ring.is_some(), self.jarvis.active(), &self.cfg.ile);
            if changed || mode != self.ile_last_mode {
                self.ile_last_mode = mode;
                self.ile_anim();
                self.ile_fullscreen_check();
                self.ile_set_watch();
            }
        }
        if self.ring.as_ref().is_some_and(|r| r.since.elapsed().as_secs_f32() > self.cfg.ile.ring_minutes * 60.0) {
            self.ile_stop_ring(false);
        }
        if self.ile.is_none() {
            self.update_fx(None);
        } else if self.images_on && !depuis_image {
            self.ile_redessin();
        } else {
            self.ile_render();
        }
    }

    fn beep(&self, kind: usize) {
        let k = match kind {
            0 => MB_OK,
            1 => MB_ICONASTERISK,
            2 => MB_ICONEXCLAMATION,
            3 => MB_ICONHAND,
            _ => return,
        };
        unsafe { windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(k) };
    }

    fn ile_ring(&mut self, label: String) {
        sys::log(&format!("île : sonnerie ({label})"));
        self.ring = Some(island::Ring { label: label.clone(), since: std::time::Instant::now() });
        self.bruit(sys::Son::Carillon);
        self.ile_wake();
        if let Some(st) = &mut self.ile {
            if st.hidden {
                st.hidden = false;
                unsafe { ShowWindow(st.hwnd, SW_SHOWNOACTIVATE) };
            }
        }
        self.beep(self.cfg.ile.ring_sound);
        unsafe { SetTimer(self.main, T_RING, 1500, None) };
        let body = format!("Il est {}.", Local::now().format("%H:%M"));
        let (_, toast) = island::Src::Timer.wanted(&self.cfg.ile);
        if toast || self.ile.is_none() {
            unsafe { tray(self.main, self.icon, NIM_MODIFY, Some((label.as_str(), body.as_str()))) };
        }
        self.notif_next += 1;
        let src = if label.starts_with("Alarme") { island::Src::Alarm } else { island::Src::Timer };
        self.notifs.push(island::INotif { id: self.notif_next, src, kind: String::new(), title: label, body, time: Local::now().naive_local() });
        self.ile_anim();
        self.ile_render();
    }

    fn ile_ring_tick(&mut self) {
        if self.ring.is_some() {
            self.beep(self.cfg.ile.ring_sound);
        } else {
            unsafe { KillTimer(self.main, T_RING) };
        }
    }

    fn ile_stop_ring(&mut self, snooze: bool) {
        unsafe { KillTimer(self.main, T_RING) };
        if self.ring.take().is_none() {
            return;
        }
        if snooze {
            self.clocks.snooze = Some(Local::now().naive_local() + chrono::Duration::seconds((self.cfg.ile.snooze_min * 60.0) as i64));
        }
        self.ile_anim();
        unsafe { SetTimer(self.main, T_ILE_LEAVE, self.cfg.ile.close_delay.max(100.0) as u32 + 800, None) };
    }

    fn ile_anim(&mut self) {
        if self.ile.is_some() {
            self.anim_on = true;
            self.images_maj();
        }
    }

    /// Un redessin à la prochaine image (au lieu de tout de suite) : la souris peut envoyer des centaines
    /// de mouvements par seconde, on ne dessine qu'une fois par rafraîchissement de l'écran.
    fn ile_redessin(&mut self) {
        if self.ile.is_some() {
            self.redraw = true;
            self.images_maj();
        }
    }

    /// Démarre ou arrête le fil des images selon ce qui bouge.
    fn images_maj(&mut self) {
        let on = self.anim_on || self.fx_vsync.is_some() || self.redraw;
        if on && !self.images_on {
            // l'image d'avant date de la dernière animation : on repart d'un temps propre (1/60 s)
            let now = std::time::Instant::now();
            self.last_frame = now.checked_sub(std::time::Duration::from_micros(16_667)).unwrap_or(now);
        }
        self.images_on = on;
        sys::images(on);
    }

    /// Une image (à chaque rafraîchissement de l'écran tant que quelque chose bouge) : avance les animations
    /// du temps vraiment écoulé, puis dessine une seule fois. Les animations continues (météo, décor…) sont
    /// espacées régulièrement d'au moins `fx_vsync` ms ; un clic, la souris ou l'île qui s'ouvre sont dessinés
    /// au rafraîchissement suivant (ou tous les 2 ou 3 si l'image est trop longue à dessiner pour l'écran).
    fn ile_frame(&mut self) {
        self.dans_image = true;
        self.ile_frame_dedans();
        self.dans_image = false;
    }

    fn ile_frame_dedans(&mut self) {
        sys::image_recue();
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let mut dessiner = std::mem::take(&mut self.redraw);
        if self.anim_on {
            dessiner = true;
            if !self.ile_anim_avance(dt) {
                self.anim_on = false;
            }
        }
        // une image tous les N rafraîchissements de l'écran, N entier et fixe : les images restent régulières
        // (sur un écran 144 Hz, « 60 par seconde » donnait 2 puis 3 rafraîchissements, 14 puis 21 ms : ça
        // saccade). N vient de la cadence voulue (`fx_vsync`) et du temps qu'il faut pour dessiner une image
        // (on ne demande pas plus que ce que la barre peut tenir, sinon une image sur deux arrive en retard).
        let periode = sys::periode_ecran().max(2.0);
        // avec une marge, pour ne pas hésiter entre deux valeurs quand le dessin prend juste 2 rafraîchissements
        // (2, 3, 2, 3… saccaderait autant qu'avant) : on monte dès qu'il en faut plus, on ne redescend que
        // quand le dessin est nettement plus rapide
        let besoin = (self.cout_image + 1.0) / periode;
        if besoin > self.pas_tenable || besoin < self.pas_tenable - 1.25 {
            self.pas_tenable = besoin.ceil().max(1.0);
        }
        let tenable = self.pas_tenable;
        let ecart = now.duration_since(self.last_render).as_secs_f32() * 1000.0;
        let a_temps = |ms: u32| {
            let n = (ms as f32 / periode).round().max(tenable).max(1.0);
            ecart >= (n - 0.5) * periode
        };
        match self.fx_vsync {
            Some(ms) => {
                if a_temps(if dessiner { 0 } else { ms }) {
                    self.ile_fx(true);
                } else if dessiner {
                    // un geste à dessiner, mais trop tôt : à l'image suivante
                    self.redraw = true;
                }
            }
            None if dessiner => {
                if a_temps(0) {
                    self.ile_render();
                } else {
                    self.redraw = true;
                }
            }
            None => {}
        }
        self.images_maj();
    }

    /// Avance la taille de l'île et sa sortie vers le haut de `dt` secondes. `true` tant que ça bouge.
    fn ile_anim_avance(&mut self, dt: f32) -> bool {
        let tgt = self.ile_with(island_draw::target);
        let languette = self.cfg.ile.languette;
        match (tgt, &mut self.ile) {
            (Some((mode, tw, th)), Some(st)) => {
                self.ile_last_mode = mode;
                // une image très en retard (appli occupée) : l'animation ralentit au lieu de sauter
                let dt = dt.clamp(0.0, 0.05);
                let a = st.step(tw, th, &self.cfg.ile, dt);
                let b = st.step_slide(&self.cfg.ile, dt);
                let more = a || b;
                if st.gone && st.slide >= 1.0 {
                    // partie : on rend la mémoire des grandes images ; il ne reste que la languette (ou rien)
                    gfx::liberer();
                    island_draw::liberer_fond();
                    if !languette {
                        unsafe { ShowWindow(st.hwnd, SW_HIDE) };
                    }
                }
                more
            }
            _ => false,
        }
    }

    /// La petite languette doit-elle rester visible en haut de l'écran ?
    /// Oui quand l'île s'est cachée toute seule ou derrière une fenêtre agrandie ; jamais en plein écran (jeux, vidéos).
    fn languette_ok(&self) -> bool {
        let Some(st) = &self.ile else { return false };
        self.cfg.ile.on && self.cfg.ile.languette && ((st.gone && st.slide >= 1.0) || (st.hidden && !st.plein_ecran))
    }

    /// Dessine la languette (fenêtre de l'île réduite à une petite barre en haut de l'écran).
    fn languette_render(&mut self) {
        let Some(Some((pm, x, y))) = self.ile_with(island_draw::languette) else { return };
        let Some(st) = &mut self.ile else { return };
        unsafe {
            if IsWindowVisible(st.hwnd) == 0 {
                ShowWindow(st.hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(st.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            gfx::present(st.hwnd, &pm, x, y);
        }
        st.hits.clear();
        st.win = (x, y);
    }

    fn ile_open(&mut self) {
        let Some(st) = &mut self.ile else { return };
        if !st.want {
            st.want = true;
            let c = &self.cfg.ile;
            if c.grande == 1 || st.big_force {
                if c.g_anim_ouverture {
                    st.page_t = Some((std::time::Instant::now(), true));
                }
                if st.view == island::View::Main {
                    use island::View;
                    let v = match c.g_depart {
                        1 => Some(View::Today),
                        2 => self.ui.last_view,
                        3 => Some(View::Chat),
                        4 => Some(View::Tasks),
                        5 => Some(View::School),
                        6 => Some(View::JSettings),
                        _ => None,
                    };
                    if let Some(v) = v {
                        st.view = v;
                        st.scroll = 0;
                        self.jfetch_view(v);
                    }
                }
            }
            if self.cfg.ile.open_sound {
                sys::soft_sound(0);
            }
            self.ile_anim();
        }
    }

    /// Souris sur l'île (true) ou partie (false).
    fn ile_hover(&mut self, on: bool) {
        if let Some(st) = &mut self.ile {
            st.seen = std::time::Instant::now();
        }
        let Some(st) = &self.ile else { return };
        let c = &self.cfg.ile;
        unsafe {
            if on {
                KillTimer(self.main, T_ILE_LEAVE);
                if !st.want && !c.open_on_click {
                    if c.open_delay < 10.0 {
                        self.ile_open();
                    } else {
                        SetTimer(self.main, T_ILE_OPEN, c.open_delay as u32, None);
                    }
                }
            } else {
                KillTimer(self.main, T_ILE_OPEN);
                if !st.typing {
                    SetTimer(self.main, T_ILE_LEAVE, c.close_delay.max(100.0) as u32, None);
                }
            }
        }
    }

    fn cursor_in_ile(&self) -> bool {
        let Some(st) = &self.ile else { return false };
        let mut c = POINT { x: 0, y: 0 };
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetCursorPos(&mut c);
            GetWindowRect(st.hwnd, &mut r);
        }
        c.x >= r.left && c.x < r.right && c.y >= r.top && c.y < r.bottom
    }

    /// Délai après le départ de la souris : on referme si elle n'est vraiment plus dessus.
    fn ile_leave(&mut self) {
        unsafe { KillTimer(self.main, T_ILE_LEAVE) };
        if self.cursor_in_ile() {
            return;
        }
        let Some(st) = &mut self.ile else { return };
        if st.typing || st.big_force {
            return;
        }
        // montrée « en coup d'œil » par-dessus une fenêtre agrandie : elle se recache
        let peek = std::mem::take(&mut st.peek);
        if st.want {
            st.want = false;
            if self.cfg.ile.grande == 1 {
                self.ui.last_view = Some(st.view);
            }
            st.view = island::View::Main;
            st.sel = None;
            st.scroll = 0;
            self.ile_anim();
        }
        if peek {
            self.ile_fullscreen_check();
        }
    }

    fn ile_fullscreen_check(&mut self) {
        let c = &self.cfg.ile;
        let plein = c.hide_fullscreen && island::fullscreen_app();
        let fs = plein || (c.hide_maximized && island::maximized_app());
        // exceptions : sonnerie, notification, Jarvis actif, saisie, île ouverte, coup d'œil par le haut
        let keep = self.ring.is_some() || self.jarvis.active() || agent_ile::actif();
        let Some(st) = &mut self.ile else { return };
        let hide = fs && !(keep || st.toast.is_some() || st.typing || st.want || st.peek);
        let plein_change = st.plein_ecran != plein;
        st.plein_ecran = plein;
        if hide == st.hidden {
            if hide && plein_change {
                // passage plein écran ↔ fenêtre agrandie : la languette apparaît ou disparaît
                if self.languette_ok() {
                    self.languette_render();
                } else if let Some(st) = &self.ile {
                    unsafe { ShowWindow(st.hwnd, SW_HIDE) };
                }
            }
            return;
        }
        if hide {
            st.edge_since = None;
        }
        st.hidden = hide;
        let h = st.hwnd;
        if !hide && st.gone && st.slide >= 1.0 {
            return; // cachée toute seule : elle reviendra par le haut de l'écran
        }
        if hide {
            gfx::liberer();
            island_draw::liberer_fond();
            if self.languette_ok() {
                self.languette_render();
            } else {
                unsafe { ShowWindow(h, SW_HIDE) };
            }
            return;
        }
        unsafe {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.ile_render();
    }

    fn ile_hit(&self, x: i32, y: i32) -> Option<Action> {
        let st = self.ile.as_ref()?;
        let (fx, fy) = (x as f32, y as f32);
        st.hits.iter().rev().find(|h| fx >= h.x && fx < h.x + h.w && fy >= h.y && fy < h.y + h.h).map(|h| h.act)
    }

    fn set_view(&mut self, v: island::View, sel: Option<usize>) {
        if let Some(st) = &mut self.ile {
            if st.view != v {
                st.scroll = 0;
                st.page_t = Some((std::time::Instant::now(), false));
                st.fondu = Some((std::time::Instant::now(), st.view));
            }
            st.view = v;
            st.sel = sel;
            if v == island::View::Notifs {
                st.unseen = 0;
            }
        }
        self.jfetch_view(v);
        self.ile_anim();
    }

    fn ile_click(&mut self, x: i32, y: i32, dbl: bool) {
        let Some(st) = &self.ile else { return };
        if st.gone || st.hidden {
            // clic sur la languette : l'île revient
            if let Some(st) = &mut self.ile {
                st.peek = st.hidden;
            }
            self.ile_wake();
            return;
        }
        if self.ring.is_none() && agent_ile::actif() {
            // l'agent occupe l'île : seuls ses boutons répondent
            match self.ile_hit(x, y) {
                Some(Action::Ile(island::A_AGENT)) => agent_ile::cliquer(&self.out),
                Some(Action::Ile(island::A_AGENT_OUI)) => agent_ile::repondre_accord(&self.out, true),
                Some(Action::Ile(island::A_AGENT_NON)) => agent_ile::repondre_accord(&self.out, false),
                _ => {}
            }
            return;
        }
        let open = st.want || self.cfg.ile.always_open || st.typing;
        if !open && self.ring.is_none() && st.toast.is_none() {
            if matches!(self.ile_hit(x, y), Some(Action::Ile(island::A_AGENT))) && !dbl {
                agent_ile::cliquer(&self.out);
                return;
            }
            // pilule fermée : clic sur l'indicateur de Jarvis = parler, ailleurs = ouvrir
            if matches!(self.ile_hit(x, y), Some(Action::Ile(island::A_JARVIS_LISTEN))) && !dbl {
                jarvis_link::fire("/ecouter", serde_json::json!({}));
                return;
            }
            self.ile_open();
            return;
        }
        if dbl {
            // double-clic : on reprend l'action du premier clic (la page a pu changer entre-temps)
            let act = self.ile_last_act.take();
            let pronote = |a: &App| {
                let b = a.data.pronote.base.clone();
                if !b.is_empty() {
                    sys::open_url(&format!("{b}/eleve.html"));
                }
            };
            match act {
                Some(Action::IleN(island::N_HW | island::N_GRADE, _)) => pronote(self),
                Some(Action::IleN(island::N_VIEW, v)) if v == island::View::Homework as u16 || v == island::View::Grades as u16 => pronote(self),
                Some(Action::IleN(island::N_MAIL, i)) => {
                    if let Some(m) = self.data.mail.mails.get(i as usize) {
                        let (l, f) = (m.link.clone(), m.find.clone());
                        self.open_mail(&l, &f);
                    }
                }
                Some(Action::IleN(island::N_VIEW, v)) if v == island::View::Mails as u16 => sys::open_url("https://mail.google.com/mail/u/0/#inbox"),
                Some(Action::IleN(island::N_DISCORD, _)) => sys::open_url("https://discord.com/channels/@me"),
                Some(Action::IleN(island::N_VIEW, v)) if v == island::View::Discord as u16 => sys::open_url("https://discord.com/channels/@me"),
                _ => {}
            }
            return;
        }
        let Some(act) = self.ile_hit(x, y) else { return };
        self.ile_last_act = Some(act);
        let hwnd = st.hwnd;
        // une onde de lumière là où on clique, et un petit son de verre qui dépend du bouton
        if let Some(st) = &mut self.ile {
            st.onde = Some((x as f32, y as f32, std::time::Instant::now()));
        }
        let son = match act {
            Action::IleN(island::N_VIEW | island::N_SECTION, _) => Some(sys::Son::Onglet),
            Action::Ile(island::A_BACK) => Some(sys::Son::Ferme),
            Action::Ile(island::A_BIG_OPEN | island::A_BIG_CLOSE) => None,
            Action::IleN(island::N_TASK_TOGGLE, _) => Some(sys::Son::Coche),
            Action::IleN(island::N_SONS | island::N_EFFETS | island::N_SONS_VOL, _) => None,
            _ => Some(sys::Son::Clic),
        };
        if let Some(s) = son {
            self.bruit(s);
        }
        if self.big_action(act) {
            self.ile_render();
            return;
        }
        let now = Local::now().naive_local();
        match act {
            Action::Ile(code) => {
                let a = &mut self.cfg.ile;
                match code {
                    island::A_ALARM => a.alarm_on = !a.alarm_on,
                    island::A_ALARM_DAYS => a.alarm_days = (a.alarm_days + 1) % 3,
                    island::A_H_DOWN => a.alarm_h = (a.alarm_h + 23) % 24,
                    island::A_H_UP => a.alarm_h = (a.alarm_h + 1) % 24,
                    island::A_M_DOWN => a.alarm_m = (a.alarm_m + 55) / 5 * 5 % 60,
                    island::A_M_UP => a.alarm_m = (a.alarm_m / 5 * 5 + 5) % 60,
                    island::A_STOP => return self.ile_stop_ring(false),
                    island::A_SNOOZE => return self.ile_stop_ring(true),
                    island::A_ASK => {
                        if let Some(st) = &mut self.ile {
                            st.typing = true;
                            st.input_for = island::InputFor::Chat;
                        }
                        // l'île prend le clavier le temps de taper la question
                        unsafe {
                            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE as isize));
                            SetForegroundWindow(hwnd);
                            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
                        }
                    }
                    island::A_SEND => self.ile_send(),
                    island::A_IA => self.refresh_accounts(),
                    island::A_SETTINGS => self.open_ile_settings(),
                    island::A_BACK => self.set_view(island::View::Main, None),
                    island::A_CHRONO => self.clocks.chrono_toggle(),
                    island::A_CHRONO_RESET => self.clocks.chrono_cmd("zero"),
                    island::A_NEWCHAT => {
                        self.chat.log.clear();
                        self.chat.error.clear();
                        if self.jarvis.online() {
                            jarvis_link::fire("/oublier", serde_json::json!({}));
                        }
                    }
                    island::A_JARVIS_LISTEN => jarvis_link::fire("/ecouter", serde_json::json!({})),
                    island::A_JARVIS_MIC => {
                        self.jarvis.micro = !self.jarvis.micro;
                        jarvis_link::fire("/micro", serde_json::json!({"actif": self.jarvis.micro}));
                    }
                    island::A_CLEAR_NOTIFS => {
                        self.notifs.clear();
                        if let Some(st) = &mut self.ile {
                            st.unseen = 0;
                        }
                    }
                    island::A_DISCORD_OPEN => sys::open_url("https://discord.com/channels/@me"),
                    island::A_MENU => unsafe {
                        PostMessageW(self.main, WM_APP_MENU, 0, 0);
                    },
                    island::A_POMO => self.clocks.pomo_toggle(self.cfg.ile.pomo_work),
                    island::A_POMO_RESET => self.clocks.pomo_reset(),
                    island::A_PREV => {
                        let _ = self.media_tx.send(MCmd::Prev);
                    }
                    island::A_PLAY => {
                        let _ = self.media_tx.send(MCmd::Toggle);
                    }
                    island::A_NEXT => {
                        let _ = self.media_tx.send(MCmd::Next);
                    }
                    island::A_VOLUME => volume_key(0xAD),
                    island::A_VOL_UP => volume_key(0xAF),
                    island::A_VOL_DOWN => volume_key(0xAE),
                    island::A_DND => {
                        self.cfg.ile.dnd = !self.cfg.ile.dnd;
                        self.save_soon();
                    }
                    island::A_NOTIF_SETTINGS => self.open_ile_settings_tab(10),
                    island::A_TABS_SETTINGS => self.open_ile_settings_tab(13),
                    _ => {}
                }
                if matches!(code, island::A_ALARM | island::A_ALARM_DAYS | island::A_H_DOWN | island::A_H_UP | island::A_M_DOWN | island::A_M_UP) {
                    self.save_soon();
                }
            }
            Action::IleN(code, n) => match code {
                island::N_VIEW => self.set_view(island::View::from(n), None),
                island::N_HW => {
                    // 1er clic : détails ; clic sur le devoir déjà choisi : le cocher
                    let cur = self.ile.as_ref().map(|s| (s.view, s.sel));
                    if cur == Some((island::View::Homework, Some(n as usize))) {
                        self.toggle_homework(n as usize);
                    } else {
                        self.set_view(island::View::Homework, Some(n as usize));
                    }
                }
                island::N_HW_DONE => self.toggle_homework(n as usize),
                island::N_GRADE => self.set_view(island::View::Grades, Some(n as usize)),
                island::N_MAIL => {
                    let i = n as usize;
                    if self.mail_ai.n != Some(i) {
                        self.mail_ai = island::MailAi::default();
                    }
                    self.set_view(island::View::Mails, Some(i));
                    // Jarvis sait de quel mail on parle (« fais-moi un résumé » à la voix)
                    if let Some(m) = self.data.mail.mails.get(i) {
                        jarvis_link::fire("/selection", serde_json::json!({"type": "mail", "n": i, "de": m.from, "sujet": m.subject}));
                    }
                }
                island::N_MAIL_ASK => {
                    if let Some(i) = self.ile.as_ref().and_then(|s| s.sel) {
                        let q = if n == 0 { "Fais-moi un résumé de ce mail." } else { "Que pourrais-je répondre à ce mail ?" };
                        self.mail_ask(i, q.to_string());
                    }
                }
                island::N_DISCORD => self.set_view(island::View::Discord, Some(n as usize)),
                island::N_TAB => {
                    if let Some(tab) = island::Tab::ALL.get(n as usize) {
                        self.set_view(tab.view(), None);
                    }
                }
                island::N_CLIP => {
                    if let Some(s) = self.clips.get(n as usize).cloned() {
                        self.clip_skip = Some(s.clone());
                        sys::copy_text(&s);
                    }
                }
                island::N_TIMER_ADD => {
                    self.clocks.add_timer(n as i64, "");
                }
                island::N_TIMER_PAUSE => self.clocks.toggle_timer(n as usize),
                island::N_TIMER_DEL => {
                    if (n as usize) < self.clocks.timers.len() {
                        self.clocks.timers.remove(n as usize);
                    }
                }
                _ => {}
            },
            Action::OpenMail(n) => {
                if let Some(m) = self.data.mail.mails.get(n as usize) {
                    let (l, f) = (m.link.clone(), m.find.clone());
                    self.open_mail(&l, &f);
                }
            }
            Action::OpenInbox => sys::open_url("https://mail.google.com/mail/u/0/#inbox"),
            Action::OpenPronote => {
                let b = self.data.pronote.base.clone();
                if !b.is_empty() {
                    sys::open_url(&format!("{b}/eleve.html"));
                }
            }
            Action::Refresh => self.refresh_weather(),
            Action::Accounts => self.open_settings_at(3),
            _ => {}
        }
        let _ = now;
        self.ile_render();
    }

    fn toggle_homework(&mut self, i: usize) {
        if let Some(h) = self.data.pronote.homework.get_mut(i) {
            h.done = !h.done;
            let _ = self.pn_tx.send(PJob::Done(h.id.clone(), h.done));
        }
        self.accord_si_jour_fini(i);
    }

    /// Joue le petit accord si le devoir n° `i` vient d'être coché et que tous ceux du même jour sont faits.
    fn accord_si_jour_fini(&self, i: usize) {
        let hw = &self.data.pronote.homework;
        if let Some(h) = hw.get(i) {
            if h.done && pronote::jour_termine(hw, h.due) {
                self.bruit(sys::Son::Accord);
            }
        }
    }

    fn ile_wheel(&mut self, d: i16, sx: i32, sy: i32) {
        // molette sur le haut-parleur : volume de Windows
        let win = self.ile.as_ref().map(|s| s.win).unwrap_or((0, 0));
        if matches!(self.ile_hit(sx - win.0, sy - win.1), Some(Action::Ile(island::A_VOLUME))) {
            volume_key(if d > 0 { 0xAF } else { 0xAE });
            return;
        }
        if self.mem_active() && self.mem.inside((sx - win.0) as f32, (sy - win.1) as f32) {
            self.mem.zoom = (self.mem.zoom * if d > 0 { 1.15 } else { 1.0 / 1.15 }).clamp(0.3, 3.0);
            self.ile_render();
            return;
        }
        let Some(st) = &mut self.ile else { return };
        if st.view == island::View::Main {
            return;
        }
        st.scroll = if d < 0 { st.scroll + 1 } else { st.scroll.saturating_sub(1) };
        self.ile_render();
    }

    /// Envoie la question tapée à l'IA.
    fn ile_send(&mut self) {
        let Some(st) = &mut self.ile else { return };
        let q = st.input.trim().to_string();
        if q.is_empty() {
            return;
        }
        if st.input_for == island::InputFor::ParamSearch {
            // Entrée : on garde le filtre (déjà appliqué pendant la frappe) et on referme la saisie
            return self.ile_end_typing();
        }
        st.input.clear();
        let kind = st.input_for;
        if kind != island::InputFor::Chat {
            st.input_for = island::InputFor::Chat;
            self.send_for(kind, q);
            self.ile_render();
            return;
        }
        let Some(st) = &mut self.ile else { return };
        let mail = (st.view == island::View::Mails).then_some(st.sel).flatten();
        match mail {
            Some(i) => self.mail_ask(i, q),
            None => self.ai_ask(q, Origin::Island),
        }
    }

    /// Fin de la saisie : l'île redevient « non activable » (elle ne vole plus le clavier).
    fn ile_end_typing(&mut self) {
        let Some(st) = &mut self.ile else { return };
        if !st.typing {
            return;
        }
        st.typing = false;
        let hwnd = st.hwnd;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
            SetTimer(self.main, T_ILE_LEAVE, self.cfg.ile.close_delay.max(100.0) as u32, None);
        }
        self.ile_render();
    }

    fn ile_char(&mut self, ch: u32) {
        let Some(st) = &mut self.ile else { return };
        if !st.typing {
            return;
        }
        match ch {
            8 => {
                st.input.pop();
            }
            13 => self.ile_send(),
            // Ctrl+V : colle le texte du presse-papiers
            22 => {
                if let Some(t) = sys::clipboard_text() {
                    st.input.push_str(t.replace(['\r', '\n'], " ").trim());
                }
            }
            27 => {
                if st.input_for == island::InputFor::ParamSearch {
                    self.ui.reg_search.clear();
                }
                st.input.clear();
                return self.ile_end_typing();
            }
            c if c >= 32 => {
                if let Some(c) = char::from_u32(c) {
                    if st.input.chars().count() < 400 {
                        st.input.push(c);
                    }
                }
            }
            _ => {}
        }
        if let Some(st) = &mut self.ile {
            if st.input_for == island::InputFor::ParamSearch {
                self.ui.reg_search = st.input.clone();
                st.scroll = 0;
            }
        }
        self.ile_redessin();
    }

    // ---------- Notifications ----------

    fn notify(&mut self, src: island::Src, title: &str, body: &str, link: Option<(String, String)>) {
        self.notify_kind(src, "", title, body, link, true);
    }

    /// `bubble` = false : seulement dans l'historique des notifications (pas de bulle ni de toast).
    fn notify_kind(&mut self, src: island::Src, kind: &str, title: &str, body: &str, link: Option<(String, String)>, bubble: bool) {
        if !self.cfg.ile.on {
            self.notif_link = link;
            unsafe { tray(self.main, self.icon, NIM_MODIFY, Some((title, body))) };
            return;
        }
        self.notif_next += 1;
        let n = island::INotif { id: self.notif_next, src, kind: kind.to_string(), title: sys::clean(title), body: sys::clean(body), time: Local::now().naive_local() };
        self.notifs.push(n.clone());
        if self.notifs.len() > 60 {
            self.notifs.remove(0);
        }
        let (isl, toast) = if bubble { src.wanted(&self.cfg.ile) } else { (false, false) };
        if let Some(st) = &mut self.ile {
            st.unseen += 1;
            if isl {
                st.toast = Some((n, std::time::Instant::now()));
            }
        }
        if toast {
            self.notif_link = link;
            unsafe { tray(self.main, self.icon, NIM_MODIFY, Some((title, body))) };
        }
        if isl {
            self.ile_wake();
        }
        if isl && self.cfg.ile.n_sound {
            sys::soft_sound(1);
        }
        self.ile_anim();
        self.ile_render();
    }

    /// Nouvelle bonne note : confettis (option).
    fn check_good_grades(&mut self, s: &pronote::School) {
        if !self.cfg.ile.on || !self.cfg.ile.confetti || !self.cfg.ile.show_grades || !self.data.pronote.connected {
            return;
        }
        let old: std::collections::HashSet<&str> = self.data.pronote.grades.iter().map(|g| g.id.as_str()).collect();
        let good = s.grades.iter().filter(|g| !old.contains(g.id.as_str())).any(|g| {
            match (pronote::grade_num(&g.value), pronote::grade_num(&g.out_of)) {
                (Some(v), Some(o)) if o > 0.0 => v / o * 20.0 >= self.cfg.ile.confetti_min,
                _ => false,
            }
        });
        if good {
            if let Some(st) = &mut self.ile {
                st.confetti = Some(std::time::Instant::now());
            }
        }
    }

    // ---------- IA ----------

    /// Résumé à jour des données, donné à l'IA dans sa consigne.
    fn ai_context(&self) -> String {
        use chrono::Datelike;
        let c = &self.cfg.ile;
        let now = Local::now().naive_local();
        let wd = now.weekday().num_days_from_monday() as usize;
        let mut s = format!(
            "Nous sommes le {} {} {} {}, il est {}.\n",
            widgets::JOURS[wd].to_lowercase(),
            now.day(),
            widgets::MOIS[now.month0() as usize],
            now.year(),
            now.format("%H:%M")
        );
        if let Some(w) = &self.data.weather {
            s += &format!(
                "Météo à {} : {}, {}, ressenti {}, vent {}.",
                self.cfg.weather.city,
                island_draw::temp_txt(c, w.temp),
                data::wmo_label(w.code, w.day).to_lowercase(),
                island_draw::temp_txt(c, w.feels),
                island_draw::wind_txt(c, w.wind)
            );
            if let Some(r) = &w.rain {
                s += &format!(" {r}.");
            }
            for d in w.days.iter().take(3) {
                s += &format!(" {} : {} à {}, {}.", d.date.format("%d/%m"), island_draw::temp_txt(c, d.min), island_draw::temp_txt(c, d.max), data::wmo_label(d.code, true).to_lowercase());
            }
            s.push('\n');
        }
        let p = &self.data.pronote;
        if p.connected {
            if let Some(l) = p.next(now).0 {
                s += &format!("Prochain cours : {} de {} à {}{} ({}).\n", l.subject, l.start.format("%H:%M"), l.end.format("%H:%M"), if l.room.is_empty() { String::new() } else { format!(", salle {}", l.room) }, widgets::countdown_txt(l, now));
            }
            let today = now.date();
            let hw: Vec<String> = p
                .homework
                .iter()
                .filter(|h| h.due >= today)
                .take(10)
                .map(|h| format!("pour le {} en {} : {}{}{}", h.due.format("%d/%m"), h.subject, h.text.chars().take(160).collect::<String>(), if h.done { " (fait)" } else { "" }, if pai::va_au_cours(p, h.due, &h.subject) == Some(false) { " (il ne va pas à ce cours : PAI)" } else { "" }))
                .collect();
            s += &if hw.is_empty() { "Aucun devoir à venir.\n".to_string() } else { format!("Devoirs : {}.\n", hw.join(" ; ")) };
            let g: Vec<String> = p.grades.iter().take(6).map(|g| format!("{} {}/{} le {}", g.subject, pronote::grade_txt(&g.value), g.out_of, g.date.format("%d/%m"))).collect();
            if !g.is_empty() {
                s += &format!("Dernières notes : {}.", g.join(", "));
            }
            if !p.overall.is_empty() {
                s += &format!(" Moyenne générale : {}.", p.overall);
            }
            s.push('\n');
        } else if self.cfg.pronote.on {
            s += "Pronote n'est pas connecté.\n";
        }
        let mb = &self.data.mail;
        if mb.accounts > 0 {
            let list: Vec<String> = mb
                .mails
                .iter()
                .enumerate()
                .take(10)
                .map(|(i, m)| format!("[{i}] {} — {}{}", m.from, m.subject, if island_draw::is_important(m, c) { " (important)" } else { "" }))
                .collect();
            s += &format!("Mails non lus ({}) : {}.\n", mb.mails.len(), if list.is_empty() { "aucun".into() } else { list.join(" ; ") });
        }
        let dc: Vec<String> = self.data.discord.iter().rev().take(3).map(|n| format!("{} : {}", n.title, n.body.chars().take(100).collect::<String>())).collect();
        if !dc.is_empty() {
            s += &format!("Derniers messages Discord : {}.\n", dc.join(" ; "));
        }
        let k = &self.clocks;
        let mut tm: Vec<String> = k.timers.iter().map(|t| format!("minuteur « {} » : {} restant{}", t.name, island::fmt_dur(t.remaining()), if t.end.is_none() { " (en pause)" } else { "" })).collect();
        if k.chrono_since.is_some() || !k.chrono_acc.is_zero() {
            tm.push(format!("chronomètre : {}{}", island::fmt_dur(k.chrono().as_secs_f64()), if k.chrono_since.is_some() { " (en marche)" } else { " (en pause)" }));
        }
        s += &format!("Minuteurs : {}. ", if tm.is_empty() { "aucun".into() } else { tm.join(" ; ") });
        s += &if c.alarm_on { format!("Alarme réglée à {:02}:{:02}.\n", c.alarm_h, c.alarm_m) } else { "Pas d'alarme.\n".into() };
        s
    }

    fn sync_pouvoirs(&self) {
        pouvoirs::regler(self.cfg.pouvoirs.clone());
        telephone::regler_importants(&self.cfg.discord.people);
        // le cerveau Rust, quand la voix ne tourne pas : mêmes réglages que le chat de l'île (le service d'IA vient de ia.rs)
        cerveau::regler(cerveau::Reglages {
            temperature: self.cfg.ile.ai_temp,
            historique: self.cfg.ile.ai_history.round().max(1.0) as usize,
            ..cerveau::Reglages::default()
        });
    }

    fn ai_ask(&mut self, q: String, origin: Origin) {
        self.sync_pouvoirs();
        // réponse à « tu confirmes ? » d'un pouvoir sur le PC (fichier, PowerShell…) : oui / non
        if let Some(id) = self.pc_confirm.take() {
            let n = pouvoirs::sans_accents(&q).to_lowercase();
            let n: String = n.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
            let mot = n.split_whitespace().next().unwrap_or("");
            // seul un « oui » explicite confirme ; « d'accord », « ok »… sont des refus
            let oui = securite::est_oui_explicite(&n);
            let non = matches!(mot, "non" | "nan" | "annule" | "stop" | "laisse" | "attends" | "no");
            if oui || non {
                self.chat.log.push((q, String::new()));
                self.chat.asking = true;
                let out = self.out.clone();
                std::thread::spawn(move || {
                    let r = pouvoirs::confirmer(id, oui);
                    let q = if let pouvoirs::Sortie::Question(i, _) = r { Some(i) } else { None };
                    out.send(Msg::PcResult(r.texte().to_string(), q));
                });
                self.ile_render();
                return;
            }
            let _ = pouvoirs::confirmer(id, false); // autre sujet : la question est oubliée
        }
        let c = &self.cfg.ile;
        let n = c.ai_history.round().max(0.0) as usize;
        let done: Vec<(String, String)> = self.chat.log.iter().filter(|(_, a)| !a.is_empty()).cloned().collect();
        let history = done[done.len().saturating_sub(n)..].to_vec();
        let ctx = if c.ai_context { self.ai_context() } else { String::new() };
        let json = c.ai_actions;
        self.chat.next_id += 1;
        let id = self.chat.next_id;
        let req = brain::AskReq {
            id,
            system: brain::system_prompt(c.ai_style, &ctx, json),
            history,
            question: q.clone(),
            temp: c.ai_temp,
            json,
        };
        if self.pending.is_empty() && self.chat.log.len() > 30 {
            let cut = self.chat.log.len() - 30;
            self.chat.log.drain(..cut);
        }
        self.chat.log.push((q, String::new()));
        self.chat.error.clear();
        self.chat.asking = true;
        if self.jarvis.online() && matches!(origin, Origin::Island) {
            // Jarvis est là : c'est lui le cerveau (même mémoire que la voix, il fait les actions lui-même)
            self.pending.insert(id, (origin, self.chat.log.len() - 1, false));
            jarvis_link::ask(self.out.clone(), id, req.question);
        } else {
            // sinon c'est le cerveau Rust (cerveau.rs) : outils de la barre, pouvoirs sur le PC, téléphone
            self.pending.insert(id, (origin, self.chat.log.len() - 1, false));
            let style = if c.ai_style == 0 { String::new() } else { format!("STYLE DEMANDÉ : {}
", brain::style_text(c.ai_style)) };
            let d = cerveau::Demande {
                texte: req.question,
                source: "ile".into(),
                coupe: None,
                pas_dit: None,
                question_coupee: None,
                reprise_depuis: None,
                pas_dit_complet: false,
                verdict: None,
                python: self.jarvis.online(),
                contexte: Some(format!("{style}{ctx}")),
                reglages: None,
            };
            let out = self.out.clone();
            std::thread::spawn(move || {
                let r = cerveau::repondre(d, &mut |_| true);
                out.send(Msg::Answer(id, Ok(r.texte)));
            });
        }
        self.ile_render();
    }

    fn ai_answer(&mut self, id: u64, r: Result<String, String>) {
        if r.is_err() {
            self.bruit(sys::Son::Erreur);
        }
        let Some((origin, idx, json)) = self.pending.remove(&id) else { return };
        if let Origin::Mail(n) = origin {
            if self.mail_ai.n == Some(n) {
                self.mail_ai.asking = false;
                self.mail_ai.answer = match r {
                    Ok(raw) => jarvis_link::strip_think(&raw),
                    Err(e) => format!("Désolé : {e}"),
                };
            }
            self.ile_render();
            return;
        }
        self.chat.asking = !self.pending.is_empty();
        let text = match r {
            Ok(raw) => {
                let (text, acts) = brain::parse(&raw, json);
                if self.cfg.ile.ai_actions {
                    self.ai_apply(acts);
                }
                if let Some(e) = self.chat.log.get_mut(idx) {
                    e.1 = text.clone();
                }
                text
            }
            Err(e) => {
                sys::log(&format!("IA : {e}"));
                if idx < self.chat.log.len() && self.chat.log[idx].1.is_empty() {
                    self.chat.log.remove(idx);
                    for v in self.pending.values_mut() {
                        if v.1 > idx {
                            v.1 -= 1;
                        }
                    }
                }
                self.chat.error = e.clone();
                format!("Désolé, je n'arrive pas à joindre l'IA : {e}")
            }
        };
        if let Origin::Api(tx) = origin {
            let _ = tx.send((200, serde_json::json!({"ok": true, "reponse": text}).to_string()));
        }
        self.ile_render();
    }

    fn ai_apply(&mut self, acts: Vec<brain::AiAction>) {
        for a in acts {
            sys::log(&format!("IA : action {a:?}"));
            match a {
                brain::AiAction::Timer(secs, name) => {
                    self.clocks.add_timer(secs, &name);
                }
                brain::AiAction::Alarm(h, m) => {
                    self.cfg.ile.alarm_on = true;
                    self.cfg.ile.alarm_h = h;
                    self.cfg.ile.alarm_m = m;
                    self.save_soon();
                }
                brain::AiAction::Chrono(cmd) => self.clocks.chrono_cmd(&cmd),
                brain::AiAction::OpenMail(n) => {
                    if let Some(m) = self.data.mail.mails.get(n) {
                        let (l, f) = (m.link.clone(), m.find.clone());
                        self.open_mail(&l, &f);
                    }
                }
                brain::AiAction::OpenPronote => {
                    let b = self.data.pronote.base.clone();
                    if !b.is_empty() {
                        sys::open_url(&format!("{b}/eleve.html"));
                    }
                }
                brain::AiAction::OpenInbox => sys::open_url("https://mail.google.com/mail/u/0/#inbox"),
                brain::AiAction::Weather => self.refresh_weather(),
                brain::AiAction::Notif(t, b) => self.notify(island::Src::Jarvis, &t, &b, None),
                brain::AiAction::Pc(outil, args) => {
                    self.chat.asking = true;
                    let out = self.out.clone();
                    std::thread::spawn(move || {
                        let r = pouvoirs::appeler(&outil, &args);
                        let q = if let pouvoirs::Sortie::Question(i, _) = r { Some(i) } else { None };
                        out.send(Msg::PcResult(r.texte().to_string(), q));
                    });
                }
            }
        }
    }

    // ---------- Mails : corps complet, questions à Jarvis ----------

    /// Demande le corps du mail au fil réseau (une seule fois par mail).
    fn fetch_body(&mut self, m: &data::Mail) {
        let busy = self.mail_waiters.iter().any(|w| w.0 == m.id) || self.mail_ask_wait.as_ref().is_some_and(|w| w.0 == m.id);
        if !busy {
            let _ = self.jobs.send(Job::MailBody(m.clone(), accounts::ms_client_id(&self.cfg.mail.ms_client)));
        }
    }

    fn mail_json(&self, n: usize, m: &data::Mail, body: &str) -> String {
        serde_json::json!({"ok": true, "n": n, "de": m.from, "sujet": m.subject, "date": m.date.format("%Y-%m-%d %H:%M").to_string(), "texte": body}).to_string()
    }

    fn mail_body(&mut self, id: String, r: Result<String, String>) {
        if let Ok(b) = &r {
            self.mail_bodies.insert(id.clone(), b.clone());
        }
        let waiters: Vec<_> = self.mail_waiters.iter().filter(|w| w.0 == id).map(|w| (w.1, w.2.clone())).collect();
        self.mail_waiters.retain(|w| w.0 != id);
        for (n, tx) in waiters {
            let msg = match (&r, self.data.mail.mails.get(n)) {
                (Ok(b), Some(m)) => (200, self.mail_json(n, m, b)),
                (Err(e), _) => (200, serde_json::json!({"ok": false, "erreur": e}).to_string()),
                (_, None) => (200, serde_json::json!({"ok": false, "erreur": "mail introuvable"}).to_string()),
            };
            let _ = tx.send(msg);
        }
        if let Some((wid, n, q, qid)) = self.mail_ask_wait.take() {
            if wid == id {
                let body = r.unwrap_or_else(|e| format!("(corps du mail indisponible : {e})"));
                self.mail_fallback(qid, n, &body, &q);
            } else {
                self.mail_ask_wait = Some((wid, n, q, qid));
            }
        }
    }

    /// Question sur un mail : à Jarvis s'il est là, sinon au cerveau de secours avec le corps du mail.
    fn mail_ask(&mut self, n: usize, demande: String) {
        let Some(m) = self.data.mail.mails.get(n).cloned() else { return };
        self.mail_ai = island::MailAi { n: Some(n), question: demande.clone(), answer: String::new(), asking: true };
        self.chat.next_id += 1;
        let id = self.chat.next_id;
        if self.jarvis.online() {
            let texte = format!("À propos du mail n°{n} (de {}, « {} ») : {demande}", m.from, m.subject);
            self.pending.insert(id, (Origin::Mail(n), usize::MAX, false));
            jarvis_link::ask(self.out.clone(), id, texte);
        } else if let Some(body) = self.mail_bodies.get(&m.id).cloned() {
            self.mail_fallback(id, n, &body, &demande);
        } else {
            self.fetch_body(&m);
            self.mail_ask_wait = Some((m.id.clone(), n, demande, id));
        }
        self.ile_render();
    }

    fn mail_fallback(&mut self, id: u64, n: usize, body: &str, demande: &str) {
        let Some(m) = self.data.mail.mails.get(n) else { return };
        let ctx = format!("Mail n°{n}\nDe : {}\nObjet : {}\nReçu le : {}\n\n{body}", m.from, m.subject, m.date.format("%d/%m/%Y à %H:%M"));
        let req = brain::AskReq {
            id,
            system: brain::system_prompt(self.cfg.ile.ai_style, &ctx, false),
            history: Vec::new(),
            question: format!("À propos de ce mail : {demande}"),
            temp: self.cfg.ile.ai_temp,
            json: false,
        };
        self.pending.insert(id, (Origin::Mail(n), usize::MAX, false));
        let _ = self.jobs.send(Job::Ask(req));
    }

    // ---------- Grande île et sections de Jarvis ----------

    /// Lit les données de la page affichée (et, pour l'accueil de la grande île, tout ce qu'il montre).
    fn jfetch_view(&mut self, v: island::View) {
        let big = self.cfg.ile.grande == 1 || self.ile.as_ref().is_some_and(|s| s.big_force);
        if let Some(n) = jarvis_data::api_name(v) {
            jarvis_data::fetch(&self.out, n);
        }
        if v == island::View::Main && big {
            for n in ["taches", "rappels", "habitudes", "appareils"] {
                jarvis_data::fetch(&self.out, n);
            }
        }
        if v == island::View::Pc {
            unsafe { SetTimer(self.main, T_JDATA, 2500, None) };
        }
    }

    /// Toutes les 2,5 s : Mon PC, seulement s'il est affiché.
    fn jdata_tick(&mut self) {
        let shown = self.ile.as_ref().is_some_and(|s| s.view == island::View::Pc && (s.want || s.big_force || s.typing) && !s.hidden && !s.gone);
        if shown {
            jarvis_data::fetch(&self.out, "pc");
        } else {
            unsafe { KillTimer(self.main, T_JDATA) };
        }
    }

    fn on_jdata(&mut self, name: String, r: Result<serde_json::Value, String>) {
        if let Ok(v) = &r {
            if let Some(m) = v["message"].as_str() {
                self.ui.msg = m.to_string();
            } else if v["ok"].as_bool() == Some(false) {
                if let Some(e) = v["erreur"].as_str() {
                    self.ui.msg = e.to_string();
                }
            }
        }
        // réponses d'action sans données (ex. PC) : on garde les anciennes
        // (seulement un vrai accusé de réception, « ok » + « message » ou « erreur » : {"ok", "listes"} est une donnée)
        let keep = matches!(&r, Ok(v) if v.as_object().is_some_and(|o| o.len() <= 2 && (o.contains_key("message") || o.contains_key("erreur"))));
        if !keep {
            self.jd.set(&name, r);
        }
        if name == "memoire" {
            self.mem.sync(self.jd.get("memoire"));
            let ids: Vec<String> = jarvis_data::arr(self.jd.get("memoire"), "noeuds").iter().map(|n| jarvis_data::s(n, "id").to_string()).collect();
            self.ui.mem_checked.retain(|x| ids.contains(x));
        }
        if name == "taches" {
            let n = jarvis_data::arr(self.jd.get("taches"), "listes").len();
            self.ui.task_list = self.ui.task_list.min(n.saturating_sub(1));
        }
        self.ile_render();
    }

    fn jact(&mut self, name: &str, body: serde_json::Value) {
        jarvis_data::act(&self.out, name, body);
    }

    /// Identifiant (champ « id ») du n-ième élément d'une liste de Jarvis.
    fn jid(&self, name: &str, key: &str, i: usize) -> Option<String> {
        jarvis_data::arr(self.jd.get(name), key).get(i).map(|x| jarvis_data::s(x, "id").to_string())
    }

    fn task_id(&self, i: usize) -> Option<String> {
        let lists = jarvis_data::arr(self.jd.get("taches"), "listes");
        let l = lists.get(self.ui.task_list.min(lists.len().saturating_sub(1)))?;
        jarvis_data::arr(Some(l), "taches").get(i).map(|x| jarvis_data::s(x, "id").to_string())
    }

    fn task_list_name(&self) -> String {
        let lists = jarvis_data::arr(self.jd.get("taches"), "listes");
        lists.get(self.ui.task_list.min(lists.len().saturating_sub(1))).map(|l| jarvis_data::s(l, "nom").to_string()).unwrap_or_default()
    }

    /// Commence une saisie (l'île prend le clavier).
    fn start_typing(&mut self, kind: island::InputFor, prefill: String) {
        let Some(st) = &mut self.ile else { return };
        st.typing = true;
        st.input_for = kind;
        st.input = prefill;
        let hwnd = st.hwnd;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE as isize));
            SetForegroundWindow(hwnd);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
        }
    }

    /// Texte validé (Entrée) pour une section de Jarvis. `false` = c'est une question pour le chat.
    fn send_for(&mut self, kind: island::InputFor, q: String) -> bool {
        use serde_json::json;
        match kind {
            island::InputFor::Chat => return false,
            island::InputFor::Task => {
                let liste = self.task_list_name();
                self.jact("taches", json!({"action": "ajouter", "texte": q, "liste": liste}));
            }
            island::InputFor::NewList => {
                self.jact("taches", json!({"action": "nouvelle_liste", "nom": q}));
                self.ui.task_list = jarvis_data::arr(self.jd.get("taches"), "listes").len();
            }
            island::InputFor::Reminder => {
                let quand = self.ui.rem_when.format("%Y-%m-%dT%H:%M").to_string();
                self.jact("rappels", json!({"action": "ajouter", "texte": q, "quand": quand}));
            }
            island::InputFor::Habit => self.jact("habitudes", json!({"action": "ajouter", "nom": q})),
            island::InputFor::Memory => self.jact("memoire", json!({"action": "ajouter", "texte": q})),
            island::InputFor::Deezer => {
                self.ui.msg = format!("Recherche de « {q} » sur Deezer…");
                self.jact("musique", json!({"action": "deezer", "recherche": q}));
            }
            island::InputFor::RoutineName => self.ui.rt_nom = q,
            island::InputFor::RoutineTrigger => self.ui.rt_decl = q,
            island::InputFor::RoutineTime => match brain::parse_hhmm(&q) {
                Some((h, m)) => self.ui.rt_heure = format!("{h:02}:{m:02}"),
                None => self.ui.msg = "Heure invalide (ex : 07:30).".into(),
            },
            island::InputFor::RoutineStep => self.ui.rt_etapes.push(q),
            island::InputFor::Pin => {
                self.cfg.pn_pin = q;
                self.pn_login();
            }
            island::InputFor::ParamSearch => self.ui.reg_search = q,
            island::InputFor::Fond => {
                self.cfg.fond.lien = q.trim().to_string();
                self.cfg.fond.source = 1;
                if self.cfg.fond.actif {
                    fond::demarrer(&self.cfg.fond);
                }
                config::save(&self.cfg);
            }
            island::InputFor::MemSearch => {
                self.ui.mem_search = q;
                self.mem_scroll_top();
            }
            island::InputFor::MemRename => {
                if let Some(id) = self.ui.mem_edit.take() {
                    self.ui.mem_checked.clear();
                    self.jact("memoire", json!({"action": "modifier", "id": id, "nom": q}));
                }
            }
            island::InputFor::Relation => {
                if let (Some(a), Some(b)) = (self.ui.link_from.take(), self.ui.link_to.take()) {
                    self.jact("memoire", json!({"action": "lier", "a": a, "b": b, "relation": q}));
                }
            }
            island::InputFor::Pai(i) => {
                if i < 6 {
                    self.cfg.pronote.pai.jours[i] = q.trim().to_string();
                } else {
                    self.cfg.pronote.pai.sans = q.trim().to_string();
                }
                self.pai_change();
            }
            island::InputFor::Param(f) => {
                if f == F::IaCle {
                    self.ia_cle(q.trim().to_string());
                } else {
                    settings::set_t(&mut self.cfg, f, q.trim().to_string());
                    self.apply(f);
                }
            }
            island::InputFor::Setting(i) => {
                if let Some(rg) = jarvis_data::arr(self.jd.get("parametres"), "reglages").get(i) {
                    let body = json!({"section": rg["section"], "cle": rg["cle"], "valeur": q});
                    self.jact("parametres", body);
                }
            }
        }
        true
    }

    /// Boutons des sections de Jarvis. `true` = action reconnue.
    fn big_action(&mut self, act: Action) -> bool {
        use serde_json::json;
        use island::*;
        match act {
            Action::Ile(A_LIST_DEL) => {
                let nom = self.task_list_name();
                self.jact("taches", json!({"action": "supprimer_liste", "nom": nom}));
                self.ui.task_list = 0;
            }
            Action::Ile(A_COPIES_CLEAR) => self.jact("copies", json!({"action": "effacer"})),
            Action::Ile(A_HIST_CLEAR) => self.jact("historique", json!({"action": "effacer"})),
            Action::Ile(A_REM_CLEAN) => self.jact("rappels", json!({"action": "nettoyer"})),
            // supprimer : 1er clic = « Confirmer ? », 2e clic dans les 5 s = suppression (annulable)
            Action::Ile(A_MEM_DEL) => {
                if !self.ui.mem_confirming() {
                    self.ui.mem_confirm = Some(std::time::Instant::now());
                } else if let Some(id) = self.mem.sel.take() {
                    self.ui.mem_confirm = None;
                    self.jact("memoire", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::Ile(A_MEM_MODE) => {
                self.ui.mem_list = !self.ui.mem_list;
                self.ui.mem_confirm = None;
                self.ui.mem_edit = None;
                self.ui.msg.clear();
                self.mem_scroll_top();
            }
            Action::Ile(A_MEM_FILTER) => {
                self.ui.mem_filter = (self.ui.mem_filter + 1) % jarvis_data::MEM_FILTERS.len() as u8;
                self.mem_scroll_top();
            }
            Action::Ile(A_MEM_SORT) => {
                self.ui.mem_sort = (self.ui.mem_sort + 1) % jarvis_data::MEM_SORTS.len() as u8;
                self.mem_scroll_top();
            }
            Action::Ile(A_MEM_SEARCH_CLEAR) => {
                self.ui.mem_search.clear();
                self.mem_scroll_top();
            }
            // « Nettoyer les suggestions » : on coche tout ce qui serait supprimé et on le montre, sans rien supprimer
            Action::Ile(A_MEM_SUGG) => {
                let v = self.jd.get("memoire");
                let gardes: Vec<String> = jarvis_data::arr(v, "noeuds").iter().filter(|n| n["garde"].as_bool() == Some(true)).map(|n| jarvis_data::s(n, "id").to_string()).collect();
                self.ui.mem_checked = jarvis_data::arr(v, "suggestions").iter().map(|x| jarvis_data::s(x, "id").to_string()).filter(|id| !gardes.contains(id)).collect();
                self.ui.mem_filter = 1;
                self.ui.mem_search.clear();
                self.ui.mem_confirm = None;
                self.ui.msg = format!("Voici ce qui serait supprimé ({}). Décoche ce que tu veux garder, puis « Supprimer ».", self.ui.mem_checked.len());
                self.mem_scroll_top();
            }
            Action::Ile(A_MEM_DEL_SEL) => {
                if self.ui.mem_checked.is_empty() {
                } else if !self.ui.mem_confirming() {
                    self.ui.mem_confirm = Some(std::time::Instant::now());
                } else {
                    let ids = std::mem::take(&mut self.ui.mem_checked);
                    self.ui.mem_confirm = None;
                    self.jact("memoire", json!({"action": "nettoyer", "ids": ids}));
                }
            }
            Action::Ile(A_MEM_KEEP) => {
                let ids = std::mem::take(&mut self.ui.mem_checked);
                let v = self.jd.get("memoire");
                let tous_gardes = jarvis_data::arr(v, "noeuds").iter().filter(|n| ids.iter().any(|i| i == jarvis_data::s(n, "id"))).all(|n| n["garde"].as_bool() == Some(true));
                self.ui.msg = if tous_gardes { "Ces souvenirs ne sont plus épinglés.".into() } else { "Gardés : ils ne seront jamais proposés au nettoyage.".into() };
                self.jact("memoire", json!({"action": "modifier", "ids": ids, "garde": !tous_gardes}));
            }
            Action::Ile(A_MEM_UNDO) => self.jact("memoire", json!({"action": "annuler_nettoyage"})),
            Action::Ile(A_MEM_ALL) => {
                if !self.ui.mem_checked.is_empty() {
                    self.ui.mem_checked.clear();
                } else {
                    let ui = &self.ui;
                    self.ui.mem_checked = jarvis_data::mem_rows(self.jd.get("memoire"), ui.mem_filter, ui.mem_sort, &ui.mem_search).iter().filter(|n| n["garde"].as_bool() != Some(true)).map(|n| jarvis_data::s(n, "id").to_string()).collect();
                }
                self.ui.mem_confirm = None;
            }
            Action::Ile(A_MEM_RENAME) => {
                if let [id] = self.ui.mem_checked.as_slice() {
                    let id = id.clone();
                    let nom = jarvis_data::arr(self.jd.get("memoire"), "noeuds").iter().find(|n| jarvis_data::s(n, "id") == id).map(|n| jarvis_data::s(n, "nom").to_string()).unwrap_or_default();
                    self.ui.mem_edit = Some(id);
                    self.start_typing(InputFor::MemRename, nom);
                }
            }
            // « Changer la couleur » : catégorie suivante pour tous les souvenirs cochés
            Action::Ile(A_MEM_TYPE) => {
                let ids = self.ui.mem_checked.clone();
                let types = jarvis_data::MEM_TYPES;
                let cur = jarvis_data::arr(self.jd.get("memoire"), "noeuds").iter().find(|n| ids.first().is_some_and(|i| i == jarvis_data::s(n, "id"))).map(|n| jarvis_data::s(n, "type").to_string()).unwrap_or_default();
                let next = types[(types.iter().position(|t| *t == cur).map_or(0, |p| p + 1)) % types.len()];
                self.ui.msg = format!("Catégorie : {next}");
                self.jact("memoire", json!({"action": "modifier", "ids": ids, "type": next}));
            }
            Action::IleN(N_MEM_ROW, i) => {
                let ui = &self.ui;
                let id = jarvis_data::mem_rows(self.jd.get("memoire"), ui.mem_filter, ui.mem_sort, &ui.mem_search).get(i as usize).map(|n| jarvis_data::s(n, "id").to_string());
                if let Some(id) = id {
                    match self.ui.mem_checked.iter().position(|x| *x == id) {
                        Some(p) => {
                            self.ui.mem_checked.remove(p);
                        }
                        None => self.ui.mem_checked.push(id),
                    }
                    self.ui.mem_confirm = None;
                    self.ui.mem_edit = None;
                }
            }
            Action::IleN(N_MEM_PIN, i) => {
                let ui = &self.ui;
                let row = jarvis_data::mem_rows(self.jd.get("memoire"), ui.mem_filter, ui.mem_sort, &ui.mem_search).get(i as usize).map(|n| (jarvis_data::s(n, "id").to_string(), n["garde"].as_bool() == Some(true)));
                if let Some((id, garde)) = row {
                    self.ui.mem_checked.retain(|x| *x != id);
                    self.jact("memoire", json!({"action": "modifier", "ids": [id], "garde": !garde}));
                }
            }
            Action::Ile(A_MEM_CENTER) => {
                self.mem.pan = (0.0, 0.0);
                self.mem.zoom = 1.0;
            }
            Action::Ile(A_BIG_CLOSE) => self.big_close(),
            Action::Ile(island::A_OPEN_STUDIO) => studio::ouvrir_studio(None),
            Action::Ile(A_ACCOUNTS) => self.big_open("comptes"),
            Action::Ile(A_BIG_OPEN) => self.big_open("accueil"),
            Action::Ile(A_SETTINGS_ACC) => self.open_settings_at(3),
            Action::Ile(A_PN_PASTE) => self.paste_qr(),
            // « Désactiver Pronote / les mails » (page Comptes) : plus d'alerte rouge, Jarvis n'en parle plus
            Action::Ile(A_PN_TOGGLE) => {
                self.cfg.pronote.on = !self.cfg.pronote.on;
                config::save(&self.cfg);
                self.pn_sync();
            }
            Action::Ile(A_MAIL_TOGGLE) => {
                self.cfg.mail.on = !self.cfg.mail.on;
                config::save(&self.cfg);
                if self.cfg.mail.on {
                    self.sync();
                }
            }
            Action::Ile(A_PN_OPEN) => {
                let b = self.data.pronote.base.clone();
                if !b.is_empty() {
                    sys::open_url(&format!("{b}/eleve.html"));
                }
            }
            Action::Ile(A_PN_LOGIN) => {
                // code tapé dans la case (même si la saisie est encore en cours)
                if let Some(st) = self.ile.as_mut().filter(|s| s.input_for == InputFor::Pin) {
                    let typed: String = st.input.chars().filter(|c| c.is_ascii_digit()).collect();
                    if !typed.is_empty() {
                        self.cfg.pn_pin = typed;
                        st.input.clear();
                        st.typing = false;
                        st.input_for = InputFor::Chat;
                    }
                }
                if self.cfg.pn_pin.trim().is_empty() {
                    self.start_typing(InputFor::Pin, String::new());
                } else {
                    self.pn_login();
                }
            }
            Action::Ile(A_G_ADD) => {
                let _ = self.jobs.send(Job::GoogleAdd);
            }
            Action::Ile(A_MS_ADD) => {
                if accounts::ms_client_id(&self.cfg.mail.ms_client).is_empty() {
                    self.status = "Hotmail : il faut un identifiant d'appli Microsoft (Réglages avancés). Plus simple : transfère tes mails Hotmail vers Gmail.".into();
                } else {
                    let _ = self.jobs.send(Job::MsAdd(accounts::ms_client_id(&self.cfg.mail.ms_client)));
                }
            }
            Action::Ile(A_ROUT_CLEAR) => {
                let u = &mut self.ui;
                (u.rt_nom, u.rt_decl, u.rt_heure) = (String::new(), String::new(), String::new());
                u.rt_etapes.clear();
            }
            Action::Ile(A_ROUT_SAVE) => {
                if self.ui.rt_nom.trim().is_empty() || self.ui.rt_etapes.is_empty() {
                    self.ui.msg = "Donne un nom et au moins une étape.".into();
                } else {
                    let u = &self.ui;
                    let body = json!({"action": "enregistrer", "nom": u.rt_nom, "declencheur": u.rt_decl, "heure": u.rt_heure, "etapes": u.rt_etapes, "active": true});
                    self.jact("routines", body);
                    let u = &mut self.ui;
                    (u.rt_nom, u.rt_decl, u.rt_heure) = (String::new(), String::new(), String::new());
                    u.rt_etapes.clear();
                }
            }
            Action::Ile(A_MEM_LINK) => {
                if self.ui.link_from.take().is_none() {
                    self.ui.link_from = self.mem.sel.clone();
                }
                self.ui.link_to = None;
            }
            Action::IleN(N_ROUT_DEL, i) => {
                if let Some(id) = self.jid("routines", "routines", i as usize) {
                    self.jact("routines", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::IleN(N_SECTION, v) => self.set_view(View::from(v), None),
            Action::IleN(N_INPUT, k) => {
                let kind = InputFor::from(k);
                let debut = if kind == InputFor::ParamSearch { self.ui.reg_search.clone() } else { String::new() };
                self.start_typing(kind, debut);
            }
            Action::IleN(N_TASK_TOGGLE, i) => {
                if let Some(id) = self.task_id(i as usize) {
                    self.jact("taches", json!({"action": "cocher", "id": id}));
                }
            }
            Action::IleN(N_TASK_DEL, i) => {
                if let Some(id) = self.task_id(i as usize) {
                    self.jact("taches", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::IleN(N_LIST, i) => self.ui.task_list = i as usize,
            Action::IleN(N_REM_DEL, i) => {
                if let Some(id) = self.jid("rappels", "rappels", i as usize) {
                    self.jact("rappels", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::IleN(N_REM_ADJ, k) => {
                let d = match k {
                    0 => chrono::Duration::days(-1),
                    1 => chrono::Duration::days(1),
                    2 => chrono::Duration::hours(-1),
                    3 => chrono::Duration::hours(1),
                    4 => chrono::Duration::minutes(-15),
                    _ => chrono::Duration::minutes(15),
                };
                self.ui.rem_when += d;
            }
            Action::IleN(N_HAB_TOGGLE, i) => {
                if let Some(id) = self.jid("habitudes", "habitudes", i as usize) {
                    self.jact("habitudes", json!({"action": "cocher", "id": id}));
                }
            }
            Action::IleN(N_HAB_DEL, i) => {
                if let Some(id) = self.jid("habitudes", "habitudes", i as usize) {
                    self.jact("habitudes", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::IleN(N_COPY, i) => {
                if let Some(id) = self.jid("copies", "copies", i as usize) {
                    self.jact("copies", json!({"action": "copier", "id": id}));
                    self.ui.msg = "Copié !".into();
                }
            }
            Action::IleN(N_COPY_DEL, i) => {
                if let Some(id) = self.jid("copies", "copies", i as usize) {
                    self.jact("copies", json!({"action": "supprimer", "id": id}));
                }
            }
            Action::IleN(N_ROUT_RUN, i) => {
                if let Some(id) = self.jid("routines", "routines", i as usize) {
                    self.jact("routines", json!({"action": "lancer", "id": id}));
                }
            }
            Action::IleN(N_PC_ACT, i) => {
                let Some(a) = island_big::PC_ACTIONS.get(i as usize) else { return true };
                let danger = island_big::PC_DANGER.contains(a);
                let confirmed = self.ui.pc_confirm.is_some_and(|(k, at)| k == i as usize && at.elapsed().as_secs() < 5);
                if danger && !confirmed {
                    self.ui.pc_confirm = Some((i as usize, std::time::Instant::now()));
                } else {
                    self.ui.pc_confirm = None;
                    self.jact("pc", json!({"action": a}));
                }
            }
            Action::IleN(N_VOL, v) => {
                if let Some(m) = self.jd.v.get_mut("musique") {
                    m["volume"] = json!(v);
                }
                self.jact("musique", json!({"action": "volume", "valeur": v}));
            }
            Action::IleN(N_VOICE, dir) => {
                let p = self.jd.get("parametres");
                let list: Vec<String> = jarvis_data::arr(p.map(|p| &p["voix"]), "liste").iter().map(|x| jarvis_data::s(x, "nom").to_string()).collect();
                let cur = p.and_then(|p| p["voix"]["actuelle"].as_str()).unwrap_or("").to_string();
                if !list.is_empty() {
                    let i = list.iter().position(|x| *x == cur).unwrap_or(0) as i32;
                    let n = list.len() as i32;
                    let next = &list[((i + if dir == 0 { -1 } else { 1 }).rem_euclid(n)) as usize];
                    self.jact("parametres", json!({"cle": "voix", "valeur": next}));
                }
            }
            Action::IleN(N_REG_PAGE, i) => {
                self.ui.reg_page = (i as usize).min(reglages::PAGES.len() - 1);
                if let Some(st) = &mut self.ile {
                    st.scroll = 0;
                    st.typing = false;
                    st.page_t = Some((std::time::Instant::now(), false));
                }
            }
            Action::IleN(N_REG_ILE, code) => {
                let list = ile_settings::opts();
                let (i, b) = ((code / 4) as usize, code % 4);
                if let Some(o) = list.get(i) {
                    let old = self.cfg.ile.clone();
                    ile_settings::change(o, &mut self.cfg.ile, if b == 1 { -1 } else { 1 });
                    self.ile_cfg_changed(&old);
                }
            }
            Action::IleN(N_REG_PAR, code) => self.reg_par(code),
            Action::IleN(N_REG_SEC, i) => {
                let old = self.cfg.ile.clone();
                let c = &mut self.cfg.ile.g_cachees;
                match c.iter().position(|x| *x == i as u8) {
                    Some(k) => {
                        c.remove(k);
                    }
                    None => c.push(i as u8),
                }
                self.ile_cfg_changed(&old);
            }
            Action::IleN(code @ (N_REG_UP | N_REG_DOWN), i) => {
                let old = self.cfg.ile.clone();
                let mut o: Vec<u8> = island_big::ordre(&self.cfg.ile).into_iter().map(|x| x as u8).collect();
                if let Some(k) = o.iter().position(|x| *x == i as u8) {
                    let j = if code == N_REG_UP { k.checked_sub(1) } else { (k + 1 < o.len()).then_some(k + 1) };
                    if let Some(j) = j {
                        o.swap(k, j);
                    }
                }
                self.cfg.ile.g_ordre = o;
                self.ile_cfg_changed(&old);
            }
            Action::IleN(N_REG_RESET, p) => {
                let old = self.cfg.ile.clone();
                let tabs = reglages::onglets(p as usize);
                for t in &tabs {
                    ile_settings::reset_tab(*t, &mut self.cfg.ile);
                }
                if tabs.contains(&14) {
                    self.cfg.ile.g_cachees.clear();
                    self.cfg.ile.g_ordre.clear();
                }
                self.ile_cfg_changed(&old);
            }
            Action::IleN(N_SONS, _) => {
                self.cfg.ile.sons = !self.cfg.ile.sons;
                config::save(&self.cfg);
                sys::son(if self.cfg.ile.sons { sys::Son::Allume } else { sys::Son::Eteint }, self.cfg.ile.sons_volume.max(0.3));
            }
            Action::IleN(N_SONS_VOL, dir) => {
                let v = self.cfg.ile.sons_volume + if dir == 0 { -0.1 } else { 0.1 };
                self.cfg.ile.sons_volume = (v * 10.0).round().clamp(0.0, 10.0) / 10.0;
                config::save(&self.cfg);
                self.bruit(sys::Son::Clic);
            }
            Action::IleN(N_EFFETS, _) => {
                self.cfg.ile.effets = !self.cfg.ile.effets;
                config::save(&self.cfg);
            }
            Action::IleN(N_IA_MODE, dir) => {
                let c = &profils::CHOIX_MODELE;
                let k = c.iter().position(|x| x.0 == self.cfg.ia_mode).unwrap_or(0) as i32;
                self.cfg.ia_mode = c[((k + if dir == 0 { -1 } else { 1 }).rem_euclid(c.len() as i32)) as usize].0;
                // le choix du modèle suit le niveau : le modèle du PC = semi, un autre = complète
                if self.cfg.ile.ia_niveau != 2 {
                    self.cfg.ile.ia_niveau = if self.cfg.ia_mode == 2 { 1 } else { 0 };
                }
                if self.cfg.ia_mode != 2 {
                    self.cfg.ia_mode_fort = self.cfg.ia_mode;
                }
                self.ia_change(false);
            }
            Action::IleN(N_IA_NIVEAU, _) => {
                // bouton IA de la barre du haut : Complète → Semi → Coupée → Complète
                let n = (self.cfg.ile.ia_niveau + 1) % 3;
                self.ia_niveau(n);
            }
            Action::IleN(N_PROFIL, dir) => {
                let ids: Vec<&str> = std::iter::once("").chain(profils::PROFILS.iter().map(|p| p.id)).collect();
                let k = ids.iter().position(|x| *x == self.cfg.profil).unwrap_or(0) as i32;
                let n = ids.len() as i32;
                self.cfg.profil = ids[((k + if dir == 0 { -1 } else { 1 }).rem_euclid(n)) as usize].to_string();
                self.ia_change(true);
            }
            Action::IleN(N_DETECT, _) => {
                self.ui.msg = "Je regarde ton PC (carte graphique, mémoire, processeur)…".into();
                let (mode, manuel) = (self.cfg.ia_mode, self.cfg.profil.clone());
                std::thread::spawn(move || {
                    let m = detecter_materiel();
                    let p = profils::par_id(&manuel).unwrap_or_else(|| profils::choisir(&m));
                    ia::regler_mode(mode, p.id);
                });
            }
            Action::IleN(N_PAI_TEXT, i) => {
                let i = (i as usize).min(6);
                let val = if i < 6 { self.cfg.pronote.pai.jours[i].clone() } else { self.cfg.pronote.pai.sans.clone() };
                self.start_typing(InputFor::Pai(i), val);
            }
            Action::IleN(N_PAI_RESET, _) => {
                self.cfg.pronote.pai.sautes.clear();
                self.cfg.pronote.pai.remis.clear();
                self.pai_change();
            }
            Action::IleN(N_MAJ, k) => {
                // la vérification (réseau) se fait dans Jarvis, dans un fil à part : l'interface ne se fige pas
                self.ui.msg = if k == 0 { "Recherche des mises à jour…".into() } else { "Téléchargement de la mise à jour…".into() };
                self.jact("parametres", json!({"cle": if k == 0 { "maj_verifier" } else { "maj_installer" }}));
            }
            Action::IleN(N_STARTUP, _) => {
                let on = self.jd.get("parametres").and_then(|p| p["demarrage_windows"].as_bool()).unwrap_or(false);
                self.jact("parametres", json!({"cle": "demarrage_windows", "valeur": !on}));
            }
            Action::IleN(code @ (N_SET_TOGGLE | N_SET_DEC | N_SET_INC | N_SET_TEXT), i) => {
                let p = self.jd.get("parametres").cloned();
                let Some(rg) = jarvis_data::arr(p.as_ref(), "reglages").get(i as usize).map(|x| (*x).clone()) else { return true };
                let val = &rg["valeur"];
                let new = match (jarvis_data::s(&rg, "type"), code) {
                    ("booleen", _) => json!(!val.as_bool().unwrap_or(false)),
                    ("nombre", N_SET_DEC) => json!(jarvis_data::step_number(val.as_f64().unwrap_or(0.0), -1.0)),
                    ("nombre", _) => json!(jarvis_data::step_number(val.as_f64().unwrap_or(0.0), 1.0)),
                    ("modele", _) => {
                        let list: Vec<String> = p.as_ref().and_then(|p| p["modeles"].as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                        if list.is_empty() {
                            return true;
                        }
                        let k = list.iter().position(|x| Some(x.as_str()) == val.as_str()).unwrap_or(0) as i32;
                        let n = list.len() as i32;
                        json!(list[((k + if code == N_SET_DEC { -1 } else { 1 }).rem_euclid(n)) as usize])
                    }
                    ("choix", _) => {
                        let list: Vec<String> = jarvis_data::arr(Some(&rg), "choix").into_iter().map(|x| jarvis_data::s(x, "valeur").to_string()).collect();
                        if list.is_empty() {
                            return true;
                        }
                        let k = list.iter().position(|x| Some(x.as_str()) == val.as_str()).unwrap_or(0) as i32;
                        let n = list.len() as i32;
                        json!(list[((k + if code == N_SET_DEC { -1 } else { 1 }).rem_euclid(n)) as usize])
                    }
                    _ => {
                        self.start_typing(InputFor::Setting(i as usize), val.as_str().unwrap_or("").to_string());
                        return true;
                    }
                };
                // affichage tout de suite, puis enregistrement par Jarvis
                if let Some(x) = self.jd.v.get_mut("parametres").and_then(|p| p["reglages"].get_mut(i as usize)) {
                    x["valeur"] = new.clone();
                }
                self.jact("parametres", json!({"section": rg["section"], "cle": rg["cle"], "valeur": new}));
            }
            Action::IleN(N_FOND, k) => {
                match k {
                    0 => {
                        self.cfg.fond.actif = !self.cfg.fond.actif;
                        if self.cfg.fond.actif {
                            fond::demarrer(&self.cfg.fond);
                        } else {
                            fond::arreter(false);
                        }
                    }
                    1 | 2 => {
                        self.cfg.fond.source = (k - 1) as u8;
                        if self.cfg.fond.actif {
                            fond::demarrer(&self.cfg.fond);
                        }
                    }
                    3 => {
                        if let Some(f) = fond::choisir_fichier() {
                            self.cfg.fond.fichier = f;
                            self.cfg.fond.source = 0;
                            if self.cfg.fond.actif {
                                fond::demarrer(&self.cfg.fond);
                            }
                        }
                    }
                    4 => {
                        let v = self.cfg.fond.lien.clone();
                        self.start_typing(InputFor::Fond, v);
                    }
                    // SEULEMENT sur clic : télécharge yt-dlp (GitHub officiel), puis relance le fond
                    5 => fond::installer_ytdlp(self.cfg.fond.clone()),
                    _ => {}
                }
                config::save(&self.cfg);
            }
            Action::IleN(N_POWER, k) => match k {
                0 => self.voix_basculer(),
                1 => {
                    self.cfg.voix_demarrage = !self.cfg.voix_demarrage;
                    fichier_sans_voix(self.cfg.voix_demarrage);
                    config::save(&self.cfg);
                }
                2 => {
                    self.cfg.stop_lmstudio = !self.cfg.stop_lmstudio;
                    config::save(&self.cfg);
                }
                3 => {
                    self.cfg.sans_local = !self.cfg.sans_local;
                    ia::regler_sans_local(self.cfg.sans_local);
                    config::save(&self.cfg);
                }
                _ => {
                    // tout éteindre : la voix (Python), puis la barre (et LM Studio en sortant)
                    let _ = jarvis_link::post("/quitter", serde_json::json!({}), 2);
                    unsafe { DestroyWindow(self.main) };
                }
            },
            Action::IleN(N_PRINTER, k) => match k {
                0 => {
                    let q = if imprimante::en_pause(self.data.printer.status) { "reprendre" } else { "pause" };
                    if let Err(e) = self.printer_ordre(q) {
                        self.ui.printer_msg = e;
                    }
                }
                1 => {
                    if self.ui.printer_stopping() {
                        self.ui.printer_stop = None;
                        match self.printer_ordre("arreter") {
                            Ok(m) | Err(m) => self.ui.printer_msg = m,
                        }
                    } else {
                        self.ui.printer_stop = Some(std::time::Instant::now());
                    }
                }
                2 => {
                    if let Err(e) = self.printer_ordre("lumiere") {
                        self.ui.printer_msg = e;
                    }
                }
                3 => {
                    self.ui.printer_msg = "Je cherche l'imprimante sur le Wi-Fi…".into();
                    let _ = self.printer.tx.send(imprimante::PCmd::Chercher);
                }
                4 => self.printer_slicer(),
                5 | 6 | 7 => {
                    let b = match k {
                        5 => &mut self.cfg.printer.pilule,
                        6 => &mut self.cfg.printer.alarme,
                        _ => &mut self.cfg.printer.voix,
                    };
                    *b = !*b;
                    config::save(&self.cfg);
                    self.ile_anim();
                }
                8 => {
                    self.ui.reg_page = reglages::PAGE_IMPRIMANTE;
                    self.set_view(island::View::JSettings, None);
                }
                _ => {
                    self.cfg.printer.on = true;
                    config::save(&self.cfg);
                    self.update_printer_ip();
                    let _ = self.printer.tx.send(imprimante::PCmd::Chercher);
                }
            },
            _ => return false,
        }
        true
    }

    /// Ouvre la grande île (à la demande de Jarvis), sur une section.
    fn big_open(&mut self, section: &str) {
        self.bruit(sys::Son::Deplie);
        let v = jarvis_data::section(section);
        if self.ile.is_none() {
            self.ile_set(true);
        }
        let Some(st) = &mut self.ile else { return };
        st.big_force = true;
        if self.cfg.ile.g_anim_ouverture {
            st.page_t = Some((std::time::Instant::now(), true));
        }
        st.peek = true;
        st.want = true;
        let hwnd = st.hwnd;
        self.ile_wake();
        self.set_view(v, None);
        self.jfetch_view(v);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE as isize));
            SetForegroundWindow(hwnd);
            SetTimer(self.main, T_BIG_WATCH, 50, None);
        }
        self.ile_fullscreen_check();
        self.ile_anim();
        self.ile_render();
    }

    fn big_close(&mut self) {
        self.bruit(sys::Son::Replie);
        unsafe { KillTimer(self.main, T_BIG_WATCH) };
        let Some(st) = &mut self.ile else { return };
        if !st.big_force {
            return;
        }
        st.big_force = false;
        st.want = false;
        st.peek = false;
        st.typing = false;
        self.ui.last_view = Some(st.view);
        st.view = island::View::Main;
        let hwnd = st.hwnd;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
        }
        self.ile_fullscreen_check();
        self.ile_anim();
    }

    /// Grande île ouverte à la demande : Échap ou un clic en dehors la referme (suivi simple du clavier et de la souris).
    fn big_watch(&mut self) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        if !self.ile.as_ref().is_some_and(|s| s.big_force) {
            unsafe { KillTimer(self.main, T_BIG_WATCH) };
            return;
        }
        let esc = unsafe { GetAsyncKeyState(0x1B) } as u16 & 0x8000 != 0;
        let click = unsafe { GetAsyncKeyState(0x01) as u16 & 0x8000 != 0 || GetAsyncKeyState(0x02) as u16 & 0x8000 != 0 };
        if esc || (click && !self.cursor_in_ile()) {
            self.big_close();
        }
    }

    // ---------- Carte mentale : glisser, déplacer, zoomer ----------

    fn mem_active(&self) -> bool {
        !self.ui.mem_list && self.ile.as_ref().is_some_and(|s| s.view == island::View::Memory && (s.want || s.big_force))
    }

    /// Liste de la mémoire : retour en haut (nouveau filtre, tri ou recherche).
    fn mem_scroll_top(&mut self) {
        if let Some(st) = &mut self.ile {
            st.scroll = 0;
        }
    }

    /// Bouton enfoncé sur la carte : on retient le souvenir pris (ou la vue). `true` = capture de la souris.
    fn mem_down(&mut self, x: i32, y: i32) -> bool {
        if !self.mem_active() || !self.mem.inside(x as f32, y as f32) {
            return false;
        }
        let node = self.mem.node_at(x as f32, y as f32);
        self.mem.drag = Some((node, x as f32, y as f32, false));
        true
    }

    fn mem_move(&mut self, x: i32, y: i32) {
        let Some((node, sx, sy, moved)) = self.mem.drag.clone() else { return };
        let (dx, dy) = (x as f32 - sx, y as f32 - sy);
        if !moved && dx * dx + dy * dy < 16.0 {
            return;
        }
        let sc = self.mem.view.get().2;
        match &node {
            Some(id) => {
                let (wx, wy) = self.mem.to_world(x as f32, y as f32);
                if let Some(p) = self.mem.pos.get_mut(id) {
                    *p = [wx, wy, 0.0, 0.0];
                }
                self.mem.moving = true;
            }
            None => {
                self.mem.pan.0 += dx / sc;
                self.mem.pan.1 += dy / sc;
            }
        }
        self.mem.drag = Some((node, x as f32, y as f32, true));
        self.ile_redessin();
    }

    /// Bouton relâché. `true` = c'était un glisser (pas un clic).
    fn mem_up(&mut self) -> bool {
        let Some((node, _, _, moved)) = self.mem.drag.take() else { return false };
        if !moved {
            // lien en cours : le 2e souvenir cliqué, puis la relation à écrire
            if let (Some(from), Some(to)) = (self.ui.link_from.clone(), node.clone()) {
                if from != to && self.ui.link_to.is_none() {
                    self.ui.link_to = Some(to);
                    self.start_typing(island::InputFor::Relation, String::new());
                }
            }
            self.mem.sel = node;
            self.ile_render();
            return true;
        }
        self.mem.moving = true;
        self.ile_render();
        true
    }

    // ---------- Téléphone (Mobile connecté) ----------

    /// Notification du téléphone : gardée (30 dernières), bulle pour les appels et SMS récents.
    /// Le contenu n'est jamais écrit dans givre.log (codes de vérification).
    fn on_phone(&mut self, mut p: data::PhoneItem) {
        // filet de sécurité : jamais de code 2FA/OTP en clair dans l'île, l'historique ou l'IA
        p.from = telephone::masquer_codes(&p.from);
        p.text = telephone::masquer_codes(&p.text);
        telephone::memoriser(&p);
        p.from = sys::clean(&p.from);
        p.text = sys::clean(&p.text);
        let fresh = Local::now().naive_local() - p.time < chrono::Duration::minutes(2);
        self.data.phone.push(p.clone());
        if self.data.phone.len() > 30 {
            self.data.phone.remove(0);
        }
        if self.cfg.ile.on && fresh {
            let title = match p.kind.as_str() {
                "appli" if !p.app.is_empty() => format!("{} — {}", p.app, p.from),
                "batterie" => "Batterie du téléphone".to_string(),
                _ => p.from.clone(),
            };
            let bubble = matches!(p.kind.as_str(), "sms" | "appel");
            self.notify_kind(island::Src::Phone, &p.kind, &title, &p.text, None, bubble);
        }
        self.ile_render();
    }

    // ---------- Jarvis ----------

    /// Nouvelle de GET :47801/etat (toutes les 5 s).
    fn jarvis_link(&mut self, st: Option<(String, bool)>) {
        let was = self.jarvis.online();
        if let Some((etat, micro)) = st {
            self.jarvis.seen = Some(std::time::Instant::now());
            self.jarvis.micro = micro;
            if etat != self.jarvis.state {
                if etat != "repos" {
                    self.ile_wake();
                }
                self.jarvis.state = etat;
                self.jarvis.at = Some(std::time::Instant::now());
            }
        }
        if was != self.jarvis.online() {
            sys::log(if was { "Jarvis : hors ligne" } else { "Jarvis : en ligne" });
            self.ile_anim();
        }
        self.ile_render();
    }

    // ---------- API locale (Jarvis) ----------

    fn api(&mut self, req: api::ApiReq, tx: Sender<(u16, String)>) {
        use serde_json::json;
        let ok = |tx: &Sender<(u16, String)>, v: serde_json::Value| {
            let _ = tx.send((200, v.to_string()));
        };
        match req {
            api::ApiReq::Etat => ok(&tx, self.etat_json()),
            api::ApiReq::Demander { texte, source } => {
                sys::log(&format!("API : question de {}", if source.is_empty() { "?" } else { &source }));
                self.ai_ask(texte, Origin::Api(tx));
            }
            api::ApiReq::Jarvis { etat, texte, question, reponse, duree, toi } => {
                let e = etat.trim().to_lowercase().replace(['é', 'è'], "e");
                if !e.is_empty() && !matches!(e.as_str(), "repos" | "ecoute" | "parole" | "reflechit" | "parle" | "parle_ecoute") {
                    let _ = tx.send((400, json!({"ok": false, "erreur": "etat doit valoir repos, ecoute, parole, reflechit, parle ou parle_ecoute"}).to_string()));
                    return;
                }
                let now = std::time::Instant::now();
                self.jarvis.seen = Some(now);
                let avant_parle = island::parle(&self.jarvis.state);
                if !toi.trim().is_empty() {
                    // nouvelle phrase de l'utilisateur : nouvelle réponse
                    self.jarvis.toi = toi.trim().to_string();
                    self.jarvis.dit.clear();
                    self.jarvis.said = None;
                }
                if !e.is_empty() {
                    let reveil = e != "repos";
                    let parle = island::parle(&e);
                    if parle && !avant_parle {
                        self.jarvis.dit.clear(); // il commence une réponse
                    } else if avant_parle && !parle && self.jarvis.said.is_some() {
                        // il a fini (ou on l'a coupé) : sa dernière phrase rejoint le reste de la réponse
                        let fin = std::mem::take(&mut self.jarvis.text);
                        jarvis_ajouter(&mut self.jarvis.dit, &fin);
                        self.jarvis.said = None;
                    }
                    self.jarvis.state = e;
                    self.jarvis.at = Some(now);
                    // après avoir noté son état : Jarvis actif fait revenir l'île cachée derrière une fenêtre
                    // agrandie (avant, elle restait cachée jusqu'à 10 s, le temps de la vérification suivante)
                    if reveil {
                        self.ile_wake();
                    }
                }
                if !texte.is_empty() {
                    if island::parle(&self.jarvis.state) && avant_parle && self.jarvis.said.is_some() && self.jarvis.text != texte {
                        let avant = std::mem::take(&mut self.jarvis.text);
                        jarvis_ajouter(&mut self.jarvis.dit, &avant); // phrase précédente, dite en entier
                    }
                    self.jarvis.text = texte;
                    self.jarvis.said = (duree > 0.0 && island::parle(&self.jarvis.state)).then_some((now, duree.min(120.0)));
                    if self.jarvis.said.is_some() {
                        unsafe { SetTimer(self.main, T_JARVIS_SAY, 90, None) };
                    }
                }
                if !question.is_empty() {
                    let today = Local::now().date_naive();
                    if self.jarvis_day != Some(today) {
                        self.jarvis_day = Some(today);
                        self.jarvis_cmds = 0;
                    }
                    self.jarvis_cmds += 1;
                }
                // échanges à la voix : ajoutés au fil du chat de l'île
                match (question.is_empty(), reponse.is_empty()) {
                    (false, false) => self.chat.log.push((question, reponse)),
                    (false, true) => self.chat.log.push((question, String::new())),
                    (true, false) => match self.chat.log.last_mut().filter(|(_, a)| a.is_empty()) {
                        Some(last) => last.1 = reponse,
                        None => self.chat.log.push((String::new(), reponse)),
                    },
                    (true, true) => {}
                }
                if self.chat.log.len() > 40 && self.pending.is_empty() {
                    let cut = self.chat.log.len() - 40;
                    self.chat.log.drain(..cut);
                }
                ok(&tx, json!({"ok": true}));
                self.ile_anim();
                self.ile_render();
            }
            api::ApiReq::Notif { titre, texte, source } => {
                let (titre, texte) = (sys::clean(&titre), sys::clean(&texte));
                let src = island::Src::parse(&source);
                if src == island::Src::Discord && !self.cfg.ile.discord_servers && sys::discord_is_server(&titre) {
                    ok(&tx, json!({"ok": true, "ignore": "message de serveur"}));
                    return;
                }
                let titre = if titre.is_empty() { src.label().to_string() } else { titre };
                ok(&tx, json!({"ok": true}));
                if src == island::Src::Discord {
                    // MP lus par l'extension Chrome de Jarvis : dans le module Discord, sans doublon
                    if self.data.discord.iter().any(|o| o.title == titre && o.body == texte) {
                        return;
                    }
                    self.data.discord.push(data::Notif { title: titre.clone(), body: texte.clone(), time: Local::now().naive_local() });
                    telephone::memoriser(&data::PhoneItem { kind: "appli".into(), from: titre.clone(), text: texte.clone(), app: "Discord".into(), time: Local::now().naive_local() });
                    if self.data.discord.len() > 40 {
                        self.data.discord.remove(0);
                    }
                }
                self.notify(src, &titre, &texte, None);
            }
            api::ApiReq::Timer { secs, nom } => {
                let id = self.clocks.add_timer(secs.round() as i64, &nom);
                ok(&tx, json!({"ok": true, "id": id}));
                self.ile_render();
            }
            api::ApiReq::TimerRename { nom } => {
                let nom = nom.trim().to_string();
                // le dernier minuteur lancé = celui qui a le plus grand numéro
                match self.clocks.timers.iter_mut().max_by_key(|t| t.id) {
                    _ if nom.is_empty() => ok(&tx, json!({"ok": false, "erreur": "Comment je l'appelle ?"})),
                    Some(t) => {
                        t.name = nom.clone();
                        ok(&tx, json!({"ok": true, "dire": format!("C'est fait, ton minuteur s'appelle maintenant « {nom} ».")}));
                        self.ile_render();
                    }
                    None => ok(&tx, json!({"ok": false, "erreur": "Je ne trouve aucun minuteur en cours. Une alarme n'a pas de nom que je peux changer."})),
                }
            }
            api::ApiReq::DevoirsFaits { jour, matiere } => {
                let today = Local::now().date_naive();
                let jour = if jour.trim().is_empty() { "demain".to_string() } else { jour };
                match pai::lire_date(&jour, today) {
                    None => ok(&tx, json!({"ok": false, "erreur": "Quel jour ? Par exemple « demain » ou « lundi »."})),
                    Some(d) => {
                        let idx = pronote::devoirs_a_cocher(&self.data.pronote.homework, d, &matiere);
                        let quand = if d == today { "aujourd'hui".to_string() } else { widgets::day_label(d, today) };
                        if idx.is_empty() {
                            let reste = self.data.pronote.homework.iter().any(|h| h.due == d);
                            let msg = if reste { format!("Tous tes devoirs pour {quand} sont déjà cochés.") } else { format!("Je ne vois aucun devoir à faire pour {quand} dans Pronote.") };
                            ok(&tx, json!({"ok": false, "erreur": msg}));
                        } else {
                            let mut noms = Vec::new();
                            for &i in &idx {
                                if let Some(h) = self.data.pronote.homework.get_mut(i) {
                                    h.done = true;
                                    let _ = self.pn_tx.send(PJob::Done(h.id.clone(), true));
                                    noms.push(h.subject.to_lowercase());
                                }
                            }
                            self.accord_si_jour_fini(idx[0]);
                            let n = noms.len();
                            let s = if n > 1 { "s" } else { "" };
                            ok(&tx, json!({"ok": true, "dire": format!("C'est noté, {n} devoir{s} coché{s} pour {quand} : {}.", noms.join(", "))}));
                            self.ile_render();
                        }
                    }
                }
            }
            api::ApiReq::TimerCancel { id, tous } => {
                let before = self.clocks.timers.len();
                if tous {
                    self.clocks.timers.clear();
                } else if let Some(id) = id {
                    self.clocks.timers.retain(|t| t.id != id);
                }
                let n = before - self.clocks.timers.len();
                ok(&tx, json!({"ok": n > 0 || tous, "annules": n}));
                self.ile_render();
            }
            api::ApiReq::Alarm { heure, active } => {
                if heure.is_empty() {
                    self.cfg.ile.alarm_on = active;
                } else if let Some((h, m)) = brain::parse_hhmm(&heure) {
                    self.cfg.ile.alarm_h = h;
                    self.cfg.ile.alarm_m = m;
                    self.cfg.ile.alarm_on = active;
                } else {
                    let _ = tx.send((400, json!({"ok": false, "erreur": "heure invalide (HH:MM)"}).to_string()));
                    return;
                }
                self.save_soon();
                ok(&tx, json!({"ok": true, "heure": format!("{:02}:{:02}", self.cfg.ile.alarm_h, self.cfg.ile.alarm_m), "active": self.cfg.ile.alarm_on}));
                self.ile_render();
            }
            api::ApiReq::Chrono { commande } => {
                self.clocks.chrono_cmd(&commande.to_lowercase());
                ok(&tx, json!({"ok": true, "secondes": self.clocks.chrono().as_secs_f64().floor(), "en_marche": self.clocks.chrono_since.is_some()}));
                self.ile_render();
            }
            api::ApiReq::Open { quoi, .. } if quoi == "fermer" => {
                self.big_close();
                ok(&tx, json!({"ok": true}));
            }
            api::ApiReq::Open { quoi, section, .. } if quoi == "grande" || quoi == "application" => {
                self.big_open(&section);
                ok(&tx, json!({"ok": true}));
            }
            api::ApiReq::Open { quoi, n, .. } => {
                let base = self.data.pronote.base.clone();
                let res = match quoi.as_str() {
                    "pronote" | "devoirs" | "notes" if !base.is_empty() => {
                        sys::open_url(&format!("{base}/eleve.html"));
                        if quoi == "devoirs" {
                            self.ile_open();
                            self.set_view(island::View::Homework, None);
                        }
                        Ok(())
                    }
                    "pronote" | "devoirs" | "notes" => Err("Pronote n'est pas connecté"),
                    "mails" => {
                        sys::open_url("https://mail.google.com/mail/u/0/#inbox");
                        Ok(())
                    }
                    "mail" => match self.data.mail.mails.get(n).map(|m| (m.link.clone(), m.find.clone())) {
                        Some((l, f)) => {
                            self.open_mail(&l, &f);
                            Ok(())
                        }
                        None => Err("pas de mail avec ce numéro"),
                    },
                    _ => Err("« quoi » doit valoir pronote, mails, mail ou devoirs"),
                };
                match res {
                    Ok(()) => ok(&tx, json!({"ok": true})),
                    Err(e) => {
                        let _ = tx.send((400, json!({"ok": false, "erreur": e}).to_string()));
                    }
                }
            }
            api::ApiReq::WeatherRefresh => {
                self.refresh_weather();
                ok(&tx, json!({"ok": true}));
            }
            api::ApiReq::IaModele { choix } => match profils::mode_depuis(&choix) {
                Some(m) => {
                    self.cfg.ia_mode = m;
                    self.ia_change(false);
                    let nom = profils::CHOIX_MODELE.iter().find(|c| c.0 == m).map(|c| c.1).unwrap_or("");
                    let manque = if m != 2 && !ia::cle_nvidia() { " Il manque ta clé NVIDIA : ajoute-la dans Paramètres, IA." } else { "" };
                    ok(&tx, json!({"ok": true, "dire": format!("C'est fait : {nom}.{manque}")}));
                }
                None => ok(&tx, json!({"ok": false, "erreur": "Je peux prendre : le plus fort, le rapide qui voit les images, le très rapide, celui de ce PC, ou auto."})),
            },
            api::ApiReq::Pai { jour, matiere, heure, sauter } => match pai::lire_date(&jour, Local::now().date_naive()) {
                None => ok(&tx, json!({"ok": false, "erreur": "Quel jour ? Par exemple « demain » ou « lundi »."})),
                Some(d) => {
                    let mut p = self.cfg.pronote.pai.clone();
                    let faits = pai::basculer(&mut p, &self.data.pronote, d, &matiere, pai::lire_heure(&heure), sauter);
                    if faits.is_empty() {
                        ok(&tx, json!({"ok": false, "erreur": format!("Je ne trouve pas ce cours le {} dans Pronote.", d.format("%d/%m"))}));
                    } else {
                        self.cfg.pronote.pai = p;
                        self.pai_change();
                        let quoi = if sauter { "tu ne vas pas à" } else { "tu vas à" };
                        ok(&tx, json!({"ok": true, "dire": format!("C'est noté : {quoi} {}.", faits.join(", "))}));
                    }
                }
            },
            api::ApiReq::Dnd { on } => {
                if let Some(on) = on {
                    if self.cfg.ile.dnd != on {
                        self.cfg.ile.dnd = on;
                        self.save_soon();
                    }
                }
                ok(&tx, json!({"ok": true, "actif": self.cfg.ile.dnd}));
            }
            api::ApiReq::Imprimante { action } => match self.printer_ordre(&action) {
                Ok(t) => ok(&tx, json!({"ok": true, "dire": t})),
                Err(e) => ok(&tx, json!({"ok": false, "erreur": e})),
            },
            api::ApiReq::ReglagesLister => {
                let info = self.settings_info();
                let liste: Vec<serde_json::Value> = reglages::entrees(&self.cfg, &info).iter().map(|e| e.vers_json()).collect();
                ok(&tx, json!({"ok": true, "entrees": liste}));
            }
            api::ApiReq::ReglageChanger { cle, valeur } => match self.reglage_voix_changer(&cle, &valeur) {
                Ok(()) => ok(&tx, json!({"ok": true})),
                Err(e) => ok(&tx, json!({"ok": false, "erreur": e})),
            },
            api::ApiReq::Quit => {
                ok(&tx, json!({"ok": true}));
                unsafe { PostMessageW(self.main, WM_APP_QUIT, 0, 0) };
            }
            api::ApiReq::Mail { n } => {
                let Some(m) = self.data.mail.mails.get(n).cloned() else {
                    ok(&tx, json!({"ok": false, "erreur": format!("pas de mail n°{n} (voir /etat)")}));
                    return;
                };
                if let Some(b) = self.mail_bodies.get(&m.id) {
                    let _ = tx.send((200, self.mail_json(n, &m, b)));
                } else {
                    self.fetch_body(&m);
                    self.mail_waiters.push((m.id.clone(), n, tx));
                }
            }
            api::ApiReq::Notifs { depuis } => {
                let list: Vec<_> = self
                    .notifs
                    .iter()
                    .filter(|n| n.id > depuis)
                    .map(|n| {
                        let mut v = json!({"id": n.id, "source": n.src.key(), "titre": n.title, "texte": n.body, "heure": n.time.format("%H:%M").to_string()});
                        if !n.kind.is_empty() {
                            v["type"] = json!(n.kind);
                        }
                        v
                    })
                    .collect();
                ok(&tx, json!({"ok": true, "dernier": self.notif_next, "notifs": list}));
            }
        }
    }

    /// Résumé détaillé, en français, servant de contexte à l'IA de Jarvis.
    fn etat_json(&self) -> serde_json::Value {
        use serde_json::json;
        let c = &self.cfg.ile;
        let now = Local::now().naive_local();
        let today = now.date();
        let meteo = match &self.data.weather {
            Some(w) => json!({
                "ville": self.cfg.weather.city,
                "actuelle": {"temperature": w.temp.round(), "ressenti": w.feels.round(), "ciel": data::wmo_label(w.code, w.day),
                    "vent_kmh": w.wind.round(), "humidite": w.humidity.round(), "pluie": w.rain, "lever": w.sunrise, "coucher": w.sunset},
                "prochaines_heures": w.hours.iter().take(8).map(|h| json!({"heure": h.label, "temperature": h.temp.round(), "ciel": data::wmo_label(h.code, h.day)})).collect::<Vec<_>>(),
                "prochains_jours": w.days.iter().take(5).map(|d| json!({"date": d.date.format("%Y-%m-%d").to_string(), "jour": widgets::day_label(d.date, today), "min": d.min.round(), "max": d.max.round(), "ciel": data::wmo_label(d.code, true)})).collect::<Vec<_>>(),
                "phrase": island_draw::weather_phrase(c, w.code, w.day, w.temp, chrono::Datelike::ordinal(&now)),
            }),
            None => json!({"disponible": false}),
        };
        let p = &self.data.pronote;
        let pronote = if !self.cfg.pronote.on {
            json!({"connecte": false, "desactive": true})
        } else if !p.connected {
            json!({"connecte": false})
        } else {
            let tomorrow = today + chrono::Duration::days(1);
            // dans l'ordre de la journée ; PAI : « n_y_va_pas » = la raison, « perso » = créneau à lui
            let cours = |d: chrono::NaiveDate| {
                p.lessons_on(d)
                    .into_iter()
                    .map(|l| json!({"debut": l.start.format("%H:%M").to_string(), "fin": l.end.format("%H:%M").to_string(), "matiere": l.subject, "salle": l.room, "prof": l.teacher, "annule": l.bad(), "statut": l.status, "n_y_va_pas": l.manque, "perso": l.perso}))
                    .collect::<Vec<_>>()
            };
            json!({
                "connecte": true,
                "eleve": p.name, "classe": p.class,
                "prochain_cours": p.next(now).0.map(|l| json!({"matiere": l.subject, "debut": l.start.format("%H:%M").to_string(), "dans": widgets::countdown_txt(l, now)})),
                "cours_aujourdhui": cours(today),
                "cours_demain": cours(tomorrow),
                // les 7 prochains jours (les jours sans cours sont sautés) : l'IA ne devine plus rien
                "semaine": (0..8).map(|k| today + chrono::Duration::days(k)).filter(|d| !p.lessons_on(*d).is_empty())
                    .map(|d| json!({"date": d.format("%Y-%m-%d").to_string(), "jour": widgets::day_label(d, today), "cours": cours(d)}))
                    .collect::<Vec<_>>(),
                "devoirs": p.homework.iter().filter(|h| h.due >= today).take(20).map(|h| json!({"matiere": h.subject, "pour": h.due.format("%Y-%m-%d").to_string(), "pour_quand": widgets::day_label(h.due, today), "texte": h.text, "fait": h.done, "cours_manque": pai::va_au_cours(p, h.due, &h.subject) == Some(false)})).collect::<Vec<_>>(),
                "pai": !self.cfg.pronote.pai.vide(),
                // Notes masquées dans les réglages de l'île : Jarvis ne les reçoit pas non plus.
                "notes": p.grades.iter().take(if self.cfg.ile.show_grades { 5 } else { 0 }).map(|g| json!({"matiere": g.subject, "note": format!("{}/{}", pronote::grade_txt(&g.value), g.out_of), "moyenne_classe": g.class_avg, "coef": g.coef, "date": g.date.format("%Y-%m-%d").to_string()})).collect::<Vec<_>>(),
                "moyenne_generale": if self.cfg.ile.show_grades { json!(p.overall) } else { serde_json::Value::Null },
                "notes_masquees": !self.cfg.ile.show_grades,
                "messages_non_lus": p.talks.iter().filter(|t| t.unread > 0).map(|t| json!({"sujet": t.subject, "de": t.from, "quand": t.when, "non_lus": t.unread})).collect::<Vec<_>>(),
                "actualites_non_lues": p.news.iter().filter(|n| !n.read).take(5).map(|n| json!({"titre": n.title, "de": n.author, "date": n.date.format("%Y-%m-%d").to_string(), "texte": n.text.chars().take(300).collect::<String>()})).collect::<Vec<_>>(),
                // « 16:01 » si c'est aujourd'hui, sinon « 15/11 à 16:01 » : Jarvis voit si les infos sont vieilles.
                "mis_a_jour": p.updated.map(|u| if u.format("%Y-%m-%d").to_string() == today.format("%Y-%m-%d").to_string() {
                    u.format("%H:%M").to_string()
                } else {
                    u.format("%d/%m à %H:%M").to_string()
                }),
                // Connexion en panne (jeton refusé, serveur…) : les données ci-dessus sont celles d'avant.
                "erreur": if p.error.is_empty() { serde_json::Value::Null } else { json!(p.error) },
            })
        };
        let level = |m: &data::Mail| {
            if m.urgent {
                "urgent"
            } else if m.cat == data::Cat::Important {
                "important"
            } else if m.cat == data::Cat::Reply {
                "à répondre"
            } else {
                "normal"
            }
        };
        let mails: Vec<_> = self
            .data
            .mail
            .mails
            .iter()
            .enumerate()
            .filter(|(_, m)| island_draw::is_important(m, c))
            .take(10)
            .map(|(i, m)| json!({"n": i, "de": m.from, "sujet": m.subject, "extrait": m.snippet.chars().take(200).collect::<String>(), "date": m.date.format("%Y-%m-%d %H:%M").to_string(), "niveau": level(m)}))
            .collect();
        let mails_json = if !self.cfg.mail.on {
            json!({"connecte": false, "desactive": true})
        } else if self.data.mail.accounts == 0 {
            json!({"connecte": false})
        } else {
            json!(mails)
        };
        let minuteurs: Vec<_> = self.clocks.timers.iter().map(|t| json!({"id": t.id, "nom": t.name, "restant_s": t.remaining().ceil(), "total_s": t.total, "pause": t.end.is_none()})).collect();
        let discord: Vec<_> = self.data.discord.iter().rev().take(8).map(|n| json!({"de": n.title, "texte": n.body, "heure": n.time.format("%H:%M").to_string()})).collect();
        json!({
            "ok": true,
            "heure": now.format("%H:%M").to_string(),
            "date": now.format("%Y-%m-%d").to_string(),
            "jour": format!("{} {}", widgets::JOURS[chrono::Datelike::weekday(&now).num_days_from_monday() as usize].to_lowercase(), now.format("%d/%m/%Y")),
            "meteo": meteo,
            "imprimante": self.printer_json(),
            "pronote": pronote,
            "mails": mails_json,
            "mails_non_lus": self.data.mail.mails.len(),
            "minuteurs": minuteurs,
            "chrono": {"en_marche": self.clocks.chrono_since.is_some(), "secondes": self.clocks.chrono().as_secs_f64().floor()},
            "alarme": {"active": c.alarm_on, "heure": format!("{:02}:{:02}", c.alarm_h, c.alarm_m), "sonne": self.ring.as_ref().map(|r| r.label.clone())},
            "discord": discord,
            "discord_non_lus_chrome": self.discord_unread,
            "telephone": if self.data.phone.is_empty() {
                json!({"connecte": false})
            } else {
                json!(self.data.phone.iter().rev().take(10).map(|p| json!({"type": p.kind, "de": p.from, "texte": p.text, "heure": p.time.format("%H:%M").to_string(), "appli": p.app})).collect::<Vec<_>>())
            },
            "jarvis": {"etat": self.jarvis.state, "texte": self.jarvis.text},
            "ile": c.on,
        })
    }

    // ---------- Réglages de l'île ----------

    /// Ancienne fenêtre « Réglages de l'île… » : ouvre la grande appli › Paramètres › Apparence.
    fn open_ile_settings(&mut self) {
        self.open_reglages(reglages::page_de_ile(0));
    }

    fn open_ile_settings_tab(&mut self, tab: usize) {
        self.open_reglages(reglages::page_de_ile(tab));
    }

    /// Nouveau texte dans le presse-papiers : gardé (10 derniers, en mémoire seulement).
    fn on_clip(&mut self) {
        let Some(s) = sys::clipboard_text() else { return };
        let s = s.trim().to_string();
        if s.is_empty() || self.clip_skip.take().is_some_and(|k| k.trim() == s) {
            return;
        }
        self.clips.retain(|x| *x != s);
        self.clips.insert(0, s.chars().take(2000).collect());
        self.clips.truncate(10);
        if self.ile.as_ref().is_some_and(|st| st.view == island::View::Clips) {
            self.ile_render();
        }
    }

    /// Souris qui bouge sur l'île ouverte : redessin (boutons qui apparaissent au survol).
    fn ile_mouse_move(&mut self) {
        let open = self.ile.as_ref().is_some_and(|s| s.want && s.view == island::View::Main) && self.cfg.ile.layout == 0;
        if open && self.data.media.is_some() {
            self.ile_redessin();
        }
    }

    fn ile_settings_draw(&mut self) {
        self.refresh_settings();
    }

    /// Une option de l'île a changé : on applique ce qui doit l'être.
    fn ile_cfg_changed(&mut self, old: &config::IleCfg) {
        if self.cfg.ile.ia_niveau != old.ia_niveau {
            let n = std::mem::replace(&mut self.cfg.ile.ia_niveau, old.ia_niveau);
            self.ia_niveau(n);
        }
        if self.cfg.ile.languette != old.languette {
            self.ile_render();
            if let Some(st) = &self.ile {
                if !self.cfg.ile.languette && (st.hidden || (st.gone && st.slide >= 1.0)) {
                    unsafe { ShowWindow(st.hwnd, SW_HIDE) };
                }
            }
        }
        let c = self.cfg.ile.clone();
        if c.font != old.font {
            self.ile_fonts = None;
        }
        if c.blur != old.blur || c.g_flou != old.g_flou || (c.blur_amount - old.blur_amount).abs() > 0.001 {
            self.ensure_backdrop();
        }
        self.api_port.store(if c.api_on { c.api_port.round() as u32 } else { 0 }, Ordering::Relaxed);
        if c.on && (c.mail_refresh - old.mail_refresh).abs() > 0.01 {
            unsafe { SetTimer(self.main, T_SYNC, (c.mail_refresh.max(1.0) * 60_000.0) as u32, None) };
        }
        if !c.auto_hide || c.always_open || c.auto_hide_secs <= 0.0 {
            self.ile_wake();
        }
        if c.hide_fullscreen != old.hide_fullscreen || c.hide_maximized != old.hide_maximized {
            self.ile_fullscreen_check();
        }
        self.save_soon();
        self.ile_anim();
        self.ile_render();
    }
}

/// Détection du matériel gardée dans materiel.txt (dossier de la barre).
fn materiel_garde() -> Option<profils::Materiel> {
    std::fs::read_to_string(config::dir().join("materiel.txt")).ok().and_then(|t| profils::depuis_texte(&t))
}

/// Un slicer installé : celui des réglages, sinon Elegoo Slicer, OrcaSlicer, Cura, PrusaSlicer, Bambu Studio…
fn trouver_slicer(choisi: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if !choisi.trim().is_empty() && PathBuf::from(choisi.trim()).exists() {
        return Some(PathBuf::from(choisi.trim()));
    }
    let bases: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|b| if b.to_lowercase().contains("appdata") { PathBuf::from(b).join("Programs") } else { PathBuf::from(b) })
        .collect();
    for nom in ["elegoo", "orca", "cura", "prusa", "bambu", "slicer"] {
        for base in &bases {
            let Ok(dossiers) = std::fs::read_dir(base) else { continue };
            for d in dossiers.flatten() {
                let n = d.file_name().to_string_lossy().to_lowercase();
                if !n.contains(nom) || !d.path().is_dir() {
                    continue;
                }
                let Ok(fichiers) = std::fs::read_dir(d.path()) else { continue };
                let exe = fichiers.flatten().map(|f| f.path()).find(|f| {
                    let x = f.file_name().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                    x.ends_with(".exe") && !x.contains("unins") && !x.contains("uninstall") && ["slicer", "orca", "cura", "prusa", "bambu"].iter().any(|k| x.contains(k))
                });
                if exe.is_some() {
                    return exe;
                }
            }
        }
    }
    None
}

/// Regarde le PC (1 à 2 s), garde le résultat dans materiel.txt et pour l'affichage.
fn detecter_materiel() -> profils::Materiel {
    let m = profils::detecter();
    let _ = std::fs::write(config::dir().join("materiel.txt"), profils::vers_texte(&m));
    profils::retenir(m.clone());
    m
}

/// Profil en service : celui choisi à la main, sinon celui qui va avec le PC détecté (« moyen » en attendant).
fn profil_en_service(cfg: &config::Config) -> &'static profils::Profil {
    profils::par_id(&cfg.profil)
        .or_else(|| profils::materiel_connu().map(|m| profils::choisir(&m)))
        .unwrap_or(&profils::PROFILS[2])
}

/// Ajoute une phrase dite par Jarvis à sa réponse en cours (on ne garde que la fin, l'île n'en montre qu'une ligne).
fn jarvis_ajouter(dit: &mut String, phrase: &str) {
    let phrase = phrase.trim();
    if phrase.is_empty() {
        return;
    }
    if !dit.is_empty() {
        dit.push(' ');
    }
    dit.push_str(phrase);
    let n = dit.chars().count();
    if n > 600 {
        *dit = dit.chars().skip(n - 600).collect();
    }
}

/// Touche multimédia de volume (0xAD couper, 0xAE moins, 0xAF plus) : Windows affiche son propre indicateur.
fn volume_key(vk: u8) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, keybd_event};
    unsafe {
        keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY, 0);
        keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
    }
}

/// Qui attend la réponse de l'IA.
enum Origin {
    Island,
    /// Question sur le mail n° n (page détail d'un mail).
    Mail(usize),
    Api(Sender<(u16, String)>),
}

// ---------- Icône de la zone de notification ----------

unsafe fn tray(main: HWND, icon: HICON, action: u32, info: Option<(&str, &str)>) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = main;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP_TRAY;
    nid.hIcon = icon;
    sys::copy_wide(&mut nid.szTip, "Jarvis");
    if let Some((t, m)) = info {
        nid.uFlags |= NIF_INFO;
        sys::copy_wide(&mut nid.szInfoTitle, t);
        sys::copy_wide(&mut nid.szInfo, m);
        nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        nid.hBalloonIcon = icon;
    }
    Shell_NotifyIconW(action, &nid);
}

unsafe fn show_menu() {
    let Some((main, edit, auto, locked, ile, hide, grades, big, widgets, micro, online, (jpath, powers))) = with_app(|a| {
        (
            a.main,
            a.edit,
            a.cfg.autostart,
            a.cfg.locked,
            a.cfg.ile.on,
            a.cfg.ile.auto_hide,
            a.cfg.ile.show_grades,
            a.cfg.ile.grande == 1,
            a.cfg.widgets,
            a.jarvis.micro,
            a.jarvis.seen.is_some_and(|t| t.elapsed().as_secs() < 15),
            (a.cfg.ile.jarvis_path.clone(), a.cfg.pouvoirs.actif),
        )
    }) else {
        return;
    };
    // Le menu de Jarvis : la voix et l'île. (Les widgets du bureau sont dans Givre, une autre appli.)
    let m = CreatePopupMenu();
    let im = CreatePopupMenu();
    let wm = CreatePopupMenu();
    let add = |menu: HMENU, id: usize, text: &str, checked: bool, on: bool| {
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 } | if on { 0 } else { MF_GRAYED };
        unsafe { AppendMenuW(menu, flags, id, wide(text).as_ptr()) };
    };
    add(m, 21, "Parler à Jarvis", false, online);
    add(m, 22, "Micro activé (« Hey Jarvis »)", micro, online);
    add(m, 16, "Ouvrir l'application Jarvis", false, true);
    add(m, 17, "Mes comptes (Pronote, mails…)", false, true);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    add(im, 6, "Afficher l'île en haut de l'écran", ile, true);
    add(im, 15, "Grande île (dépliée)", big, true);
    add(im, 12, "Cacher l'île automatiquement", hide, true);
    add(im, 13, "Afficher les notes Pronote sur l'île", grades, true);
    add(im, 7, "Réglages de l'île…", false, true);
    AppendMenuW(m, MF_POPUP, im as usize, wide("Île").as_ptr());
    // Les widgets du bureau sont dans Givre, une appli à part : plus de sous-menu ici.
    let _ = (wm, widgets, edit, locked);
    add(m, 3, "Actualiser (météo, mails, Pronote)", false, true);
    add(m, 1, "Paramètres…", false, true);
    add(m, 26, "Relier un téléphone…", false, true);
    let nb_tel = telephone::nb_appareils();
    if nb_tel > 0 {
        add(m, 27, &format!("Délier le téléphone ({nb_tel})"), false, true);
    }
    add(m, 25, "Pouvoirs sur le PC (fichiers, PowerShell…)", powers, true);
    add(m, 23, "Réglages de la voix (config.toml)", false, true);
    add(m, 24, "Journal de Jarvis", false, true);
    AppendMenuW(m, MF_SEPARATOR, 0, null());
    add(m, 4, "Lancer au démarrage de Windows", auto, true);
    add(m, 28, if !ia::coupee() { "Couper l'IA (libère la mémoire)" } else { "Allumer l'IA" }, false, true);
    add(m, 10, "Redémarrer Jarvis", false, true);
    add(m, 9, "Quitter Jarvis", false, true);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(main);
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, main, null());
    PostMessageW(main, WM_NULL, 0, 0);
    DestroyMenu(m);
    DestroyMenu(wm); // jamais attaché à `m` : sans ça, un menu fuit à chaque clic droit
    match cmd {
        1 => {
            with_app(|a| a.open_settings());
        }
        2 => {
            with_app(|a| {
                a.apply(F::Edit);
                a.refresh_settings();
            });
        }
        3 => {
            with_app(|a| {
                a.refresh_weather();
                a.refresh_holidays();
                a.pn_sync();
            });
        }
        4 => {
            with_app(|a| {
                a.cfg.autostart = !a.cfg.autostart;
                a.apply(F::Autostart);
                a.refresh_settings();
            });
        }
        18 => {
            with_app(|a| {
                a.cfg.widgets = !widgets;
                if !a.cfg.widgets {
                    a.edit = false;
                }
                a.save_soon();
                a.check_visibility();
            });
        }
        21 => {
            jarvis_link::fire("/ecouter", serde_json::json!({}));
        }
        26 => {
            if let Some(out) = with_app(|a| a.out.clone()) {
                telephone::demarrer(out);
            }
            let code = telephone::nouveau_code();
            let ip = telephone::ip_du_pc().unwrap_or_else(|| "(introuvable : es-tu sur le Wi-Fi ?)".into());
            let texte = format!(
                "Dans l'appli « Jarvis Téléphone » sur ton Android, tape :\n\n\
                 Adresse du PC :  {ip}\n\
                 Code :  {code}\n\n\
                 Le code marche 5 minutes, une seule fois. Le téléphone doit être sur le même Wi-Fi.\n\
                 Si Windows demande l'accès réseau pour Jarvis, coche seulement « Réseaux privés »."
            );
            MessageBoxW(main, wide(&texte).as_ptr(), wide("Relier un téléphone").as_ptr(), MB_OK | MB_ICONINFORMATION);
        }
        27 => {
            if MessageBoxW(main, wide("Délier le téléphone ? Il faudra refaire l'appairage.").as_ptr(), wide("Jarvis").as_ptr(), MB_YESNO | MB_ICONQUESTION) == IDYES {
                telephone::delier_tout();
            }
        }
        25 => {
            with_app(|a| {
                a.cfg.pouvoirs.actif = !powers;
                a.save_soon();
                a.sync_pouvoirs();
            });
        }
        22 => {
            with_app(|a| a.jarvis.micro = !micro);
            jarvis_link::fire("/micro", serde_json::json!({"actif": !micro}));
        }
        23 | 24 => {
            let file = if cmd == 23 {
                jarvis_link::find_exe(&jpath).and_then(|p| p.parent().map(|d| d.join("config.toml")))
            } else {
                std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("Jarvis").join("jarvis.log"))
            };
            if let Some(f) = file.filter(|f| f.is_file()) {
                let _ = std::process::Command::new("notepad.exe").arg(f).spawn();
            }
        }
        5 => {
            with_app(|a| {
                a.cfg.locked = !a.cfg.locked;
                a.apply(F::Locked);
                a.refresh_settings();
            });
        }
        6 => {
            with_app(|a| a.ile_set(!ile));
        }
        7 => {
            with_app(|a| a.open_ile_settings());
        }
        10 => {
            with_app(|a| jarvis_link::restart(a.cfg.ile.jarvis_path.clone()));
        }
        12 | 13 => {
            with_app(|a| {
                let old = a.cfg.ile.clone();
                if cmd == 12 {
                    a.cfg.ile.auto_hide = !hide;
                } else {
                    a.cfg.ile.show_grades = !grades;
                }
                a.ile_cfg_changed(&old);
                a.ile_settings_draw();
            });
        }
        15 => {
            with_app(|a| {
                let old = a.cfg.ile.clone();
                a.cfg.ile.grande = if big { 0 } else { 1 };
                a.ile_cfg_changed(&old);
                a.ile_settings_draw();
            });
        }
        17 => {
            with_app(|a| a.big_open("comptes"));
        }
        28 => {
            with_app(|a| a.voix_basculer());
        }
        16 => {
            with_app(|a| a.big_open("accueil"));
        }
        9 => {
            // « Quitter Jarvis » arrête tout : la voix (Python) puis l'île et les widgets
            let _ = jarvis_link::post("/quitter", serde_json::json!({}), 2);
            DestroyWindow(main);
        }
        _ => {}
    }
}

// ---------- Procédures de fenêtres ----------

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            match wp {
                T_CLOCK => {
                    with_app(|a| a.tick());
                }
                T_VIS | T_SAFE => {
                    if wp == T_VIS {
                        KillTimer(hwnd, T_VIS);
                    }
                    with_app(|a| a.check_visibility());
                }
                T_WEATHER => {
                    with_app(|a| a.refresh_weather());
                }
                T_HOLI => {
                    with_app(|a| a.refresh_holidays());
                }
                T_SYNC => {
                    with_app(|a| a.sync());
                }
                T_PRONOTE => {
                    with_app(|a| a.pn_sync());
                }
                T_ILE_CLOCK => {
                    with_app(|a| a.ile_tick());
                }
                T_ILE_ANIM => {
                    // l'appli est occupée (menu ouvert…) : la minuterie réessaie au prochain tour
                    if with_app(|a| a.ile_frame()).is_some() {
                        KillTimer(hwnd, T_ILE_ANIM);
                    }
                }
                T_ILE_LEAVE => {
                    with_app(|a| a.ile_leave());
                }
                T_RING => {
                    with_app(|a| a.ile_ring_tick());
                }
                T_ILE_FX => {
                    with_app(|a| a.ile_fx(false));
                }
                T_ILE_OPEN => {
                    KillTimer(hwnd, T_ILE_OPEN);
                    with_app(|a| a.ile_open());
                }
                T_ILE_SLOW => {
                    with_app(|a| a.ile_slow());
                }
                T_JDATA => {
                    with_app(|a| a.jdata_tick());
                }
                T_BIG_WATCH => {
                    with_app(|a| a.big_watch());
                }
                T_ILE_WATCH => {
                    with_app(|a| a.ile_watch());
                }
                T_JARVIS_SAY => {
                    with_app(|a| {
                        if !a.jarvis.speaking() {
                            KillTimer(hwnd, T_JARVIS_SAY);
                        }
                        a.ile_render();
                    });
                }
                T_SAVE => {
                    KillTimer(hwnd, T_SAVE);
                    with_app(|a| config::save(&a.cfg));
                }
                T_RETRY => {
                    KillTimer(hwnd, T_RETRY);
                    with_app(|a| {
                        a.refresh_weather();
                        if a.data.holidays.is_empty() {
                            a.refresh_holidays();
                        }
                    });
                }
                _ => {}
            }
            return 0;
        }
        data::WM_APP_NET => {
            with_app(|a| a.on_net());
            return 0;
        }
        WM_APP_TRAY => {
            match (lp & 0xFFFF) as u32 {
                WM_LBUTTONUP => {
                    with_app(|a| a.open_settings());
                }
                // clic sur la notification : ouvre le mail (ou Pronote)
                NIN_BALLOONUSERCLICK => {
                    with_app(|a| {
                        if let Some((l, f)) = a.notif_link.take() {
                            a.open_mail(&l, &f);
                        }
                    });
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(),
                _ => {}
            }
            return 0;
        }
        WM_APP_SHOW => {
            with_app(|a| a.open_settings());
            return 0;
        }
        WM_APP_QUIT => {
            DestroyWindow(hwnd);
            return 0;
        }
        WM_APP_MENU => {
            show_menu();
            return 0;
        }
        WM_APP_FRAME => {
            // toujours libérer le fil des images, même si l'image ne peut pas être dessinée maintenant :
            // sinon il n'en envoie plus jamais et l'île reste figée (grande, sans réponse)
            sys::image_recue();
            if with_app(|a| a.ile_frame()).is_none() {
                SetTimer(hwnd, T_ILE_ANIM, 16, None);
            }
            return 0;
        }
        WM_APP_ILE => {
            with_app(|a| a.ile_set(wp != 0));
            return 0;
        }
        WM_SETTINGCHANGE => {
            let wall = wp as u32 == SPI_SETDESKWALLPAPER;
            with_app(|a| {
                if wall {
                    a.backdrop = None;
                    a.ensure_backdrop();
                }
                if a.shown {
                    a.render_all();
                }
                a.refresh_settings();
            });
            return 0;
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| {
                a.dpi = sys::dpi();
                a.backdrop = None;
                a.ensure_backdrop();
                a.ensure_places();
                if a.shown {
                    a.render_all();
                }
                a.ile_render();
            });
            return 0;
        }
        WM_POWERBROADCAST => {
            if wp == 0x12 {
                with_app(|a| {
                    a.refresh_weather();
                    a.pn_sync();
                    a.last_day = None;
                    a.tick();
                });
            }
            return 1;
        }
        WM_DESTROY => {
            with_app(|a| {
                config::save(&a.cfg);
                ARRETER_LMSTUDIO.store(a.cfg.stop_lmstudio, Ordering::Relaxed);
                // « Quitter Jarvis » : le fond animé s'arrête aussi (rien ne reste en mémoire)
                if a.cfg.fond.actif {
                    fond::arreter(true);
                }
                tray(a.main, a.icon, NIM_DELETE, None);
                for s in &a.slots {
                    DestroyWindow(s.hwnd);
                }
                if let Some(st) = &a.ile {
                    DestroyWindow(st.hwnd);
                }
            });
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    let tc = with_app(|a| a.taskbar_created).unwrap_or(0);
    if tc != 0 && msg == tc {
        with_app(|a| tray(a.main, a.icon, NIM_ADD, None));
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn widget_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_SETCURSOR => {
            if with_app(|a| a.dragging() || (a.edit && !a.cfg.locked)).unwrap_or(false) {
                SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
                return 1;
            }
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_LBUTTONDOWN => {
            if with_app(|a| a.press(hwnd)).unwrap_or(false) {
                SetCapture(hwnd);
            }
            return 0;
        }
        WM_MOUSEMOVE => {
            if wp & 1 != 0 {
                with_app(|a| a.drag_to());
                if with_app(|a| a.dragging()).unwrap_or(false) {
                    SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
                }
            }
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.release(hwnd, x, y));
            ReleaseCapture();
            return 0;
        }
        WM_CAPTURECHANGED => {
            with_app(|a| {
                if a.drag.take().is_some_and(|d| d.moved) {
                    a.save_soon();
                }
            });
            return 0;
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) & 0xFFFF) as u16 as i16;
            let ctrl = wp & 0x8 != 0;
            with_app(|a| a.wheel(hwnd, d, ctrl));
            return 0;
        }
        WM_LBUTTONDBLCLK => {
            with_app(|a| a.open_settings());
            return 0;
        }
        0x0208 => {
            // WM_MBUTTONUP : clic du milieu sur l'île = pause ou reprise de la musique (idée 30)
            sys::touche_media(0xB3);
            with_app(|a| a.bruit(sys::Son::Clic));
            return 0;
        }
        WM_RBUTTONUP | WM_NCRBUTTONUP => {
            show_menu();
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe extern "system" fn ile_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
    match msg {
        // l'image est entièrement dessinée par nous (UpdateLayeredWindow) : Windows n'efface jamais le fond
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => {
            // clic sur un champ de saisie : l'île prend le clavier tout de suite
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let field = with_app(|a| {
                matches!(a.ile_hit(pt.x, pt.y), Some(Action::IleN(island::N_INPUT, _)) | Some(Action::Ile(island::A_ASK)))
            })
            .unwrap_or(false);
            let typing = with_app(|a| a.ile.as_ref().is_some_and(|s| s.typing)).unwrap_or(false);
            return if typing || field { MA_ACTIVATE } else { MA_NOACTIVATE } as LRESULT;
        }
        WM_MOUSEMOVE => {
            // île cachée : seule la languette est là, elle fait revenir l'île comme le haut de l'écran
            if with_app(|a| a.ile.as_ref().is_some_and(|s| s.gone || s.hidden)).unwrap_or(false) {
                return 0;
            }
            let start = with_app(|a| {
                let st = a.ile.as_mut()?;
                let first = !st.tracking;
                st.tracking = true;
                Some(first)
            })
            .flatten()
            .unwrap_or(false);
            if start {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                with_app(|a| a.ile_hover(true));
            }
            if wp & 1 != 0 {
                let (x, y) = xy(lp);
                with_app(|a| a.mem_move(x, y));
            }
            let (mx, my) = xy(lp);
            // redessin seulement quand le survol change (plus à chaque pixel parcouru : c'était le clignotement)
            if with_app(|a| a.ile_survol(mx, my)).unwrap_or(false) {
                with_app(|a| a.ile_mouse_move());
            }
            return 0;
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            with_app(|a| {
                if let Some(st) = &mut a.ile {
                    st.tracking = false;
                    st.souris = None;
                    st.survol = None;
                }
                a.ile_hover(false);
            });
            return 0;
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            if with_app(|a| a.mem_down(x, y)).unwrap_or(false) {
                SetCapture(hwnd);
            }
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            let dragged = with_app(|a| a.mem_up()).unwrap_or(false);
            ReleaseCapture();
            if !dragged {
                with_app(|a| a.ile_click(x, y, false));
            }
            return 0;
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy(lp);
            with_app(|a| a.ile_click(x, y, true));
            return 0;
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) & 0xFFFF) as u16 as i16;
            let (sx, sy) = xy(lp);
            with_app(|a| a.ile_wheel(d, sx, sy));
            return 0;
        }
        WM_CHAR => {
            with_app(|a| a.ile_char(wp as u32));
            return 0;
        }
        WM_KILLFOCUS => {
            with_app(|a| a.ile_end_typing());
            return 0;
        }
        0x031D => {
            // WM_CLIPBOARDUPDATE
            with_app(|a| a.on_clip());
            return 0;
        }
        WM_RBUTTONUP => {
            show_menu();
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Appelé par Windows quand une fenêtre s'ouvre, se ferme, se réduit… (aucune scrutation en boucle).
unsafe extern "system" fn win_event(_h: HWINEVENTHOOK, ev: u32, hwnd: HWND, obj: i32, child: i32, _t: u32, _ms: u32) {
    if obj != 0 || child != 0 || hwnd.is_null() {
        return;
    }
    if ev != 0x0003 && GetAncestor(hwnd, GA_ROOT) != hwnd {
        return;
    }
    // nos propres widgets (sinon les remettre en place relancerait l'événement en boucle)
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == GetCurrentProcessId() {
        return;
    }
    let main = MAIN.load(Ordering::Relaxed) as HWND;
    if !main.is_null() {
        SetTimer(main, T_VIS, 80, None);
        sys::images_demarrer(main, WM_APP_FRAME);
    }
}

unsafe fn register(name: &str, proc_: WNDPROC, style: u32, icon: HICON) {
    let n = wide(name);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style,
        lpfnWndProc: proc_,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: GetModuleHandleW(null()),
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: n.as_ptr(),
        hIconSm: icon,
    };
    RegisterClassExW(&wc);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--pronote-test" {
        pronote::selftest(&args[2]);
        return;
    }
    if args.len() >= 2 && args[1] == "--imprimante-test" {
        imprimante::selftest();
        return;
    }
    if args.len() >= 2 && args[1] == "--notif-test" {
        extra::notif_selftest();
        return;
    }
    if args.len() >= 3 && args[1] == "--apercu" {
        preview::run(&args[2]);
        return;
    }
    if args.len() >= 3 && args[1] == "--apercu-ile" {
        preview::run_ile(&args[2]);
        return;
    }
    // --ile : démarre en mode Dynamic Island ; --widgets : revient aux widgets du bureau
    // la barre de Jarvis est toujours en mode île (pas de widgets du bureau)
    unsafe { run(Some(true)) }
}

unsafe fn run(ile: Option<bool>) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let test = config::test_profile().is_some();
    // une seule instance : « Givre-instance-unique » (nom connu de Jarvis) + l'ancien nom
    CreateMutexW(null(), 0, wide(if test { "JarvisBarre-instance-test" } else { "JarvisBarre-instance-unique" }).as_ptr());
    let mut other = GetLastError() == ERROR_ALREADY_EXISTS;
    if !test {
        CreateMutexW(null(), 0, wide("Local\\JarvisBarreWidgets").as_ptr());
        other |= GetLastError() == ERROR_ALREADY_EXISTS;
    }
    if other && !test {
        let h = FindWindowW(wide(MAIN_CLASS).as_ptr(), null());
        if !h.is_null() {
            match ile {
                Some(on) => PostMessageW(h, WM_APP_ILE, on as usize, 0),
                None => PostMessageW(h, WM_APP_SHOW, 0, 0),
            };
        }
        return;
    }
    let Some(fonts) = Fonts::load() else {
        MessageBoxW(null_mut(), wide("Polices Windows introuvables.").as_ptr(), wide("Jarvis").as_ptr(), MB_ICONERROR);
        return;
    };
    config::import_hidden();
    // Givre (les widgets du bureau) est une appli à part : Jarvis ne le ferme pas et n'affiche pas de widgets.
    let first_run = !config::exists();
    let mut cfg = config::load();
    pai::regler(&cfg.pronote.pai);
    if !test {
        sys::autostart_one_app(jarvis_link::find_exe(&cfg.ile.jarvis_path));
    }
    cfg.autostart = sys::autostart_enabled();
    // la nouvelle icône (ressource n° 1 de l'exe) ; dessinée à la main si elle manque
    let icon = {
        let h = LoadImageW(
            GetModuleHandleW(null()),
            1usize as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        if h.is_null() { gfx::make_icon(32) } else { h as HICON }
    };
    register(MAIN_CLASS, Some(main_proc), 0, icon);
    register(WIDGET_CLASS, Some(widget_proc), CS_DBLCLKS, icon);
    register(ILE_CLASS, Some(ile_proc), CS_DBLCLKS, icon);
    if let Some(on) = ile {
        cfg.ile.on = on;
    }
    let main = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        wide(MAIN_CLASS).as_ptr(),
        wide("Jarvis").as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if main.is_null() {
        return;
    }
    MAIN.store(main as isize, Ordering::Relaxed);
    // le fil des images dès le départ (sinon l'île attend un événement de fenêtre pour s'animer)
    sys::images_demarrer(main, WM_APP_FRAME);
    let vault = Arc::new(Mutex::new(accounts::load()));
    let (jobs, rx, out) = data::spawn(main as isize, vault.clone());
    let media_tx = extra::spawn_media(out.clone());
    let discord_tx = extra::spawn_discord(out.clone(), vault.clone(), cfg.discord.id.clone(), cfg.discord.secret.clone());
    let winnotif_on = Arc::new(std::sync::atomic::AtomicBool::new(cfg.discord.on && cfg.discord.win_notifs));
    let winnotif_tx = extra::spawn_winnotif(out.clone(), winnotif_on.clone());
    let printer_ip = Arc::new(Mutex::new(if cfg.printer.on { cfg.printer.ip.clone() } else { String::new() }));
    let printer_cherche = Arc::new(std::sync::atomic::AtomicBool::new(cfg.printer.on && cfg.printer.cherche));
    let printer = imprimante::spawn(out.clone(), printer_ip.clone(), printer_cherche.clone());
    let pn_tx = pronote::spawn(out.clone(), vault.clone());
    // l'API de la barre est sur 47802 (47800 reste celle de Givre)
    if cfg.ile.api_port.round() as u32 == 47800 {
        cfg.ile.api_port = 47802.0;
    }
    let api_port = Arc::new(AtomicU32::new(if cfg.ile.api_on { cfg.ile.api_port.round() as u32 } else { 0 }));
    pilote::demarrer(); // raccourci d'arrêt d'urgence + bandeau « Jarvis pilote »
    ia::charger(&cfg.mail.ollama_url);
    ia::regler_sans_local(cfg.sans_local);
    fichier_sans_voix(cfg.voix_demarrage);
    // profil matériel : la détection est gardée dans materiel.txt ; la 1re fois, on regarde le PC (hors de l'interface)
    match materiel_garde() {
        Some(m) => profils::retenir(m),
        None => {
            let (mode, manuel) = (cfg.ia_mode, cfg.profil.clone());
            std::thread::spawn(move || {
                let m = detecter_materiel();
                let p = profils::par_id(&manuel).unwrap_or_else(|| profils::choisir(&m));
                ia::regler_mode(mode, p.id);
                sys::log(&format!("profil du PC : {} ({})", p.nom, profils::resume(&m)));
            });
        }
    }
    ia::regler_mode(cfg.ia_mode, profil_en_service(&cfg).id);
    ia::regler_coupee(cfg.ile.ia_niveau == 2);
    // IA coupée au dernier arrêt : Jarvis.exe (lancé par Windows) ne démarre pas le moteur
    if !test {
        jarvis_link::ecrire_marqueur(cfg.ile.ia_niveau == 2);
    }
    cerveau::init(out.clone());
    api::spawn(out.clone(), api_port.clone());
    // téléphone Android : le port 47803 n'est ouvert que si un téléphone est déjà relié (ou pendant l'appairage)
    if !test && telephone::nb_appareils() > 0 {
        telephone::demarrer(out.clone());
    }
    // Jarvis : surveillance de son API ; lancé avec Givre (pas avec un profil de test)
    jarvis_link::spawn(out.clone(), cfg.ile.jarvis_autostart && !test, cfg.ile.jarvis_path.clone());
    // fond d'écran animé : relancé s'il est activé (JarvisFond.exe, processus séparé)
    fond::demarrer_si_actif(&cfg.fond);
    let app = App {
        main,
        cfg,
        fonts,
        backdrop: None,
        data: Data::default(),
        slots: Vec::new(),
        shown: false,
        edit: false,
        icon,
        month_off: 0,
        dpi: sys::dpi(),
        jobs,
        rx,
        last_day: None,
        last_block: None,
        notif_link: None,
        status: String::new(),
        taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        drag: None,
        media_tx,
        discord_tx,
        winnotif_tx,
        winnotif_on,
        printer_ip,
        printer,
        printer_cherche,
        printer_suivi: imprimante::Suivi::default(),
        pn_tx,
        sel_day: None,
        ile: None,
        ile_fonts: None,
        ile_last_act: None,
        ile_last_mode: island::Mode::Pill,
        fx_cur: None,
        anim_on: false,
        fx_vsync: None,
        redraw: false,
        images_on: false,
        last_frame: std::time::Instant::now(),
        last_render: std::time::Instant::now(),
        cout_image: 0.0,
        pas_tenable: 1.0,
        dans_image: false,
        mem_pas: std::time::Instant::now(),
        clocks: island::Clocks::default(),
        chat: island::Chat::default(),
        jarvis: island::Jarvis::default(),
        notifs: Vec::new(),
        ring: None,
        discord_unread: None,
        pending: HashMap::new(),
        api_port,
        notif_next: 0,
        out: out.clone(),
        jarvis_cmds: 0,
        jarvis_day: None,
        clips: Vec::new(),
        clip_skip: None,
        jd: jarvis_data::JData::default(),
        mem: jarvis_data::MemGraph::default(),
        ui: island_big::BigUi::default(),
        mail_bodies: HashMap::new(),
        mail_waiters: Vec::new(),
        mail_ai: island::MailAi::default(),
        mail_ask_wait: None,
        pc_confirm: None,
    };
    APP.with(|c| *c.borrow_mut() = Some(app));
    with_app(|a| {
        sys::set_menu_theme(a.theme().dark);
        a.sync_pouvoirs();
        a.ensure_backdrop();
        a.ensure_places();
        a.sync_slots();
        a.refresh_weather();
        a.refresh_holidays();
        a.refresh_accounts();
        a.sync();
        SetTimer(main, T_SYNC, 5 * 60_000, None);
        a.pn_sync();
        SetTimer(main, T_PRONOTE, 30 * 60_000, None);
        SetTimer(main, T_WEATHER, 30 * 60_000, None);
        SetTimer(main, T_HOLI, 12 * 3_600_000, None);
        SetTimer(main, T_SAFE, 20_000, None);
        tray(main, a.icon, NIM_ADD, None);
        if a.cfg.ile.on {
            a.ile_set(true);
        }
        a.ile_tick();
        a.check_visibility();
        if first_run {
            tray(
                main,
                a.icon,
                NIM_MODIFY,
                Some((
                    "Jarvis est lancé",
                    "Tes widgets restent sur le bureau, sous tes fenêtres. Clique sur l'icône près de l'horloge pour les réglages.",
                )),
            );
            config::save(&a.cfg);
        }
    });
    // Événements « fenêtre au premier plan / déplacée ou redimensionnée / réduite / affichée / cachée /
    // agrandie / changée de bureau virtuel » : aucune scrutation en boucle, juste un contrôle 80 ms après.
    for (lo, hi) in [(0x0003, 0x0003), (0x000B, 0x000B), (0x0016, 0x0017), (0x8001, 0x8003), (0x800B, 0x800B), (0x8017, 0x8018)] {
        SetWinEventHook(lo, hi, null_mut(), Some(win_event), 0, 0, 2);
    }
    sys::trim_memory();
    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    // « Quitter Jarvis » = tout éteindre : LM Studio aussi (son modèle prend plusieurs Go de mémoire)
    if ARRETER_LMSTUDIO.load(Ordering::Relaxed) {
        ia::arreter_lmstudio();
    }
}

/// Réglage « Quitter Jarvis arrête aussi LM Studio », lu quand la fenêtre se ferme.
static ARRETER_LMSTUDIO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// « Allumer la voix au démarrage du PC » : Jarvis.exe (le lanceur) lit ce fichier au démarrage de Windows.
fn fichier_sans_voix(voix_au_demarrage: bool) {
    let Some(f) = config::dir().parent().map(|d| d.join("sans-voix-au-demarrage")) else { return };
    if voix_au_demarrage {
        let _ = std::fs::remove_file(f);
    } else {
        let _ = std::fs::write(f, "Jarvis démarre sans la voix : la barre la rallume (Paramètres › Jarvis et voix).");
    }
}
