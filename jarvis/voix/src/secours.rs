//! Le Python de secours : `main.py --modules --port 47803`, qui ne sert que le registre des modules pas encore
//! portes en Rust (/cerveau/*, /api/*). JarvisVoix le lance A LA DEMANDE, le garde dans un objet « job » Windows
//! (il meurt avec nous, meme si on est tue), et il s'arrete tout seul apres 10 min sans requete.
//! Quand tous les modules seront portes : `[serveur] secours_python = false` (puis suppression du Python).

use crate::config::Config;
use crate::{avert, info};
use serde_json::Value;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};

const SANS_FENETRE: u32 = 0x0800_0000;
/// Apres un echec de demarrage, on n'insiste pas avant ce delai.
const PAUSE_ECHEC: Duration = Duration::from_secs(30);
const ATTENTE_PRET: Duration = Duration::from_secs(90);

struct Vivant {
    enfant: Child,
    job: usize,
}

pub struct Secours {
    cfg: Config,
    jeton: String,
    vivant: Mutex<Option<Vivant>>,
    /// Verrou de lancement (un seul lancement a la fois) ; contient l'heure du dernier echec.
    demarrage: Mutex<Option<Instant>>,
}

/// Un objet « job » qui tue tout ce qu'il contient quand il est ferme (ou que JarvisVoix disparait).
fn nouveau_job() -> Option<usize> {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        Some(job as usize)
    }
}

impl Secours {
    pub fn new(cfg: Config, jeton: String) -> Secours {
        Secours { cfg, jeton, vivant: Mutex::new(None), demarrage: Mutex::new(None) }
    }

    /// Le Python de secours est-il autorise (`[serveur] secours_python`) ?
    pub fn actif(&self) -> bool {
        self.cfg.oui("serveur", "secours_python")
    }

    /// Le processus tourne-t-il ? (sans le lancer)
    pub fn en_marche(&self) -> bool {
        let mut v = self.vivant.lock().unwrap();
        let vivant = v.as_mut().is_some_and(|x| matches!(x.enfant.try_wait(), Ok(None)));
        if !vivant {
            if let Some(x) = v.take() {
                unsafe { CloseHandle(x.job as HANDLE) };
            }
        }
        vivant
    }

    /// Le python.exe a utiliser : JARVIS_PYTHON, sinon celui du .venv (pyvenv.cfg), sinon Scripts\python.exe.
    fn python(&self) -> Option<(PathBuf, Option<PathBuf>)> {
        if let Ok(p) = std::env::var("JARVIS_PYTHON") {
            return Some((PathBuf::from(p), None));
        }
        let venv = self.cfg.racine.join(".venv");
        let scripts = venv.join("Scripts");
        let base = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok().and_then(|c| {
            c.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "home").map(|(_, v)| PathBuf::from(v.trim())))
        });
        // comme Jarvis.exe : le vrai python.exe + __PYVENV_LAUNCHER__ (pas de « trampoline » : les antivirus n'aiment pas)
        if let Some(b) = base.map(|b| b.join("python.exe")).filter(|p| p.is_file()) {
            return Some((b, Some(scripts.join("python.exe"))));
        }
        let p = scripts.join("python.exe");
        p.is_file().then_some((p, None))
    }

    fn lancer(&self) -> Result<(), String> {
        let (python, lanceur) = self.python().ok_or("Python introuvable")?;
        let script = self.cfg.racine.join("main.py");
        if !script.is_file() {
            return Err(format!("{} introuvable", script.display()));
        }
        let mut c = Command::new(&python);
        c.arg(&script)
            .args(["--service", "--modules", "--port"])
            .arg(self.cfg.port_secours().to_string())
            .arg("--inactif")
            .arg(self.cfg.num("serveur", "secours_inactif_s").to_string())
            .arg("--lanceur")
            .arg(std::process::id().to_string())
            .current_dir(&self.cfg.racine)
            .env("JARVIS_JETON", &self.jeton)
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(SANS_FENETRE);
        if let Some(l) = lanceur {
            c.env("__PYVENV_LAUNCHER__", l);
        }
        let enfant = c.spawn().map_err(|e| format!("lancement de Python : {e}"))?;
        let job = nouveau_job().unwrap_or(0);
        if job != 0 {
            unsafe { AssignProcessToJobObject(job as HANDLE, enfant.as_raw_handle() as HANDLE) };
        }
        info!("Python de secours lancé (pid {})", enfant.id());
        *self.vivant.lock().unwrap() = Some(Vivant { enfant, job });
        Ok(())
    }

    fn ping(&self) -> Option<bool> {
        let (code, v) = jarvis_registre::http::requete("GET", self.cfg.port_secours(), "/interne/ping", None, &[("X-Jarvis-Jeton", &self.jeton)], Duration::from_secs(2)).ok()?;
        Some(code == 200 && v["pret"].as_bool().unwrap_or(false))
    }

    /// Lance le Python de secours s'il ne tourne pas et attend qu'il soit pret. false = indisponible
    /// (desactive, introuvable, ou echec recent).
    pub fn assurer(&self) -> bool {
        if !self.actif() {
            return false;
        }
        let mut dernier_echec = self.demarrage.lock().unwrap(); // un seul lancement a la fois
        if self.en_marche() && self.ping() == Some(true) {
            return true;
        }
        if dernier_echec.is_some_and(|t| t.elapsed() < PAUSE_ECHEC) {
            return false;
        }
        if !self.en_marche() {
            if let Err(e) = self.lancer() {
                avert!("Python de secours : {e}");
                *dernier_echec = Some(Instant::now());
                return false;
            }
        }
        let debut = Instant::now();
        while debut.elapsed() < ATTENTE_PRET {
            if !self.en_marche() {
                break;
            }
            if self.ping() == Some(true) {
                info!("Python de secours prêt ({:.1} s)", debut.elapsed().as_secs_f32());
                *dernier_echec = None;
                return true;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        avert!("Python de secours : pas prêt");
        drop(dernier_echec);
        self.arreter();
        *self.demarrage.lock().unwrap() = Some(Instant::now());
        false
    }

    /// Appelle le Python de secours : `(code HTTP, JSON)`. `lancer` : le lancer d'abord s'il ne tourne pas ;
    /// sinon None quand il ne tourne pas.
    pub fn appel(&self, methode: &str, chemin: &str, corps: Option<&Value>, delai: Duration, lancer: bool) -> Option<(u16, Value)> {
        let pret = if lancer { self.assurer() } else { self.en_marche() };
        if !pret {
            return None;
        }
        let r = jarvis_registre::http::requete(methode, self.cfg.port_secours(), chemin, corps, &[("X-Jarvis-Jeton", &self.jeton)], delai);
        match r {
            Ok(r) => Some(r),
            Err(e) => {
                avert!("Python de secours {chemin} : {e}");
                None
            }
        }
    }

    /// Arrete le Python de secours (et tout ce qu'il a lance).
    pub fn arreter(&self) {
        if let Some(mut v) = self.vivant.lock().unwrap().take() {
            unsafe {
                if v.job != 0 {
                    TerminateJobObject(v.job as HANDLE, 1);
                    CloseHandle(v.job as HANDLE);
                }
            }
            let _ = v.enfant.kill();
            let _ = v.enfant.wait();
            info!("Python de secours arrêté");
        }
    }
}
