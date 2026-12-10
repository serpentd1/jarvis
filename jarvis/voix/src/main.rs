#![windows_subsystem = "windows"]
//! JarvisVoix.exe : la boucle vocale de Jarvis (mot-cle -> ecoute -> cerveau -> reponse parlee).
//!
//! - ecoute et parole : bibliotheques `voix-ecoute` et `voix-parole` (feature `reels`), sinon implementations factices ;
//! - orchestration (etats, suite de la conversation, coupure de la parole) : `orchestre.rs` ;
//! - cerveau : la barre (127.0.0.1:47802/cerveau), qui appelle les modules Python (127.0.0.1:47801) ;
//! - serveur local 127.0.0.1:47801 : TOUTE l'API de Jarvis (voix, /cerveau, /api, WebSocket de l'extension), registre d'outils Rust
//!   (jarvis-registre) et Python de secours (main.py --modules, lance a la demande) pour les modules pas encore portes.
//! Options : `--dossier <jarvis>`, `--config <config.toml>`, `--lanceur <pid>` (ignore : le job de Jarvis.exe nous arrete).

mod barre;
mod cerveau;
mod config;
mod http;
mod journal;
mod moteurs;
mod orchestre;
mod extension;
mod moteur;
mod secours;
mod serveur;
mod texte;

#[cfg(any(feature = "ecoute-reelle", feature = "parole-reelle"))]
mod adaptateurs;
#[cfg(feature = "ecoute-reelle")]
use adaptateurs::ouvrir_oreilles as ouvrir_oreilles_impl;
#[cfg(not(feature = "ecoute-reelle"))]
use moteurs::factices::ouvrir_oreilles as ouvrir_oreilles_impl;
#[cfg(feature = "parole-reelle")]
use adaptateurs::ouvrir_bouche as ouvrir_bouche_impl;
#[cfg(not(feature = "parole-reelle"))]
use moteurs::factices::ouvrir_bouche as ouvrir_bouche_impl;

use config::Config;
use moteurs::{Bouche, Oreilles, RappelEcoute, RappelParole};
use orchestre::{Contexte, Msg, Partage};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub fn ouvrir_oreilles(cfg: &Config, micro: Option<&str>, tx: Sender<Msg>) -> Result<Arc<dyn Oreilles>, String> {
    let rappel: RappelEcoute = Arc::new(move |e| {
        let _ = tx.send(Msg::Ecoute(e));
    });
    ouvrir_oreilles_impl(&cfg.params_oreilles(micro), rappel)
}

fn ouvrir_bouche(cfg: &Config, tx: Sender<Msg>) -> Result<Arc<dyn Bouche>, String> {
    let rappel: RappelParole = Arc::new(move |e| {
        let _ = tx.send(Msg::Parole(e));
    });
    ouvrir_bouche_impl(&cfg.params_bouche(&cfg.nom_voix()), rappel)
}

/// Une seule instance : le verrou Windows « Local\JarvisVoix-instance » (suffixe JARVIS_VOIX_INSTANCE pour les tests).
fn instance_unique() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let nom = format!("Local\\JarvisVoix-instance{}", std::env::var("JARVIS_VOIX_INSTANCE").unwrap_or_default());
    let large: Vec<u16> = nom.encode_utf16().chain(Some(0)).collect();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, large.as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Le dossier « jarvis » : --dossier, sinon on remonte depuis l'exe jusqu'a trouver main.py et config.defaut.toml.
fn trouver_racine(arg: Option<PathBuf>) -> PathBuf {
    if let Some(d) = arg {
        return d;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors().skip(1).take(6).find(|d| d.join("main.py").is_file() && d.join("config.defaut.toml").is_file()).map(PathBuf::from)
        .unwrap_or_else(|| exe.parent().map(PathBuf::from).unwrap_or_default())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dossier, mut fichier) = (None, std::env::var("JARVIS_CONFIG").ok().map(PathBuf::from));
    while let Some(a) = args.next() {
        match a.as_str() {
            "--dossier" => dossier = args.next().map(PathBuf::from),
            "--config" => fichier = args.next().map(PathBuf::from),
            "--lanceur" => {
                args.next();
            }
            _ => {}
        }
    }
    journal::ouvrir();
    if !instance_unique() {
        info!("JarvisVoix tourne déjà.");
        return;
    }
    let racine = trouver_racine(dossier);
    let cfg = Config::charger(&racine, fichier);
    info!("JarvisVoix démarre (dossier {})", racine.display());

    #[cfg(any(feature = "ecoute-reelle", feature = "parole-reelle"))]
    if let Err(e) = adaptateurs::init_ort(&racine) {
        erreur!("{e}");
    }

    let (tx, rx) = orchestre::canal();
    // L'écoute (mot-clé, VAD, STT) et la voix (TTS) ne dépendent pas l'une de l'autre : elles se chargent en même
    // temps. L'ordre sûr : ONNX Runtime est initialisé juste avant (ci-dessus), les deux n'arrivent qu'ensuite ;
    // à l'intérieur de la voix, espeak passe avant le modèle. JARVIS_CHARGEMENT_SEQUENTIEL=1 : l'ancien ordre.
    let t0 = std::time::Instant::now();
    let ouvrir_o = || -> Arc<dyn Oreilles> {
        ouvrir_oreilles(&cfg, None, tx.clone()).unwrap_or_else(|e| {
            erreur!("Micro ou écoute indisponible : {e}");
            Arc::new(moteurs::muets::OreillesMuettes)
        })
    };
    let ouvrir_b = || -> Arc<dyn Bouche> {
        ouvrir_bouche(&cfg, tx.clone()).unwrap_or_else(|e| {
            erreur!("Voix indisponible : {e}");
            Arc::new(moteurs::muets::BoucheMuette)
        })
    };
    let (oreilles, bouche) = if std::env::var("JARVIS_CHARGEMENT_SEQUENTIEL").is_ok_and(|v| v == "1") {
        (ouvrir_o(), ouvrir_b())
    } else {
        std::thread::scope(|s| {
            let h = s.spawn(ouvrir_b);
            let o = ouvrir_o();
            let b = h.join().unwrap_or_else(|_| {
                erreur!("Voix indisponible : le chargement a planté");
                Arc::new(moteurs::muets::BoucheMuette) as Arc<dyn Bouche>
            });
            (o, b)
        })
    };
    bouche.precharger(); // le modèle de voix local se charge pendant que le reste démarre
    info!("Écoute et voix prêtes en {} ms", t0.elapsed().as_millis());

    // le registre d'outils Rust (jarvis-registre) et le Python de secours pour ce qui n'est pas encore porte
    let jeton = jeton_interne();
    let secours = Arc::new(secours::Secours::new(cfg.clone(), jeton.clone()));
    let partage = Partage {
        etat: Arc::new(Mutex::new(("chargement".into(), String::new()))),
        micro: Arc::new(AtomicBool::new(true)),
        voix: Mutex::new(cfg.nom_voix()),
    };
    let hote = Arc::new(moteur::HoteVoix {
        tx: tx.clone(),
        micro: partage.micro.clone(),
        etat: partage.etat.clone(),
        selection: Mutex::new(None),
        sortie: AtomicI32::new(moteur::SORTIE_QUITTER),
    });
    let pont = Arc::new(jarvis_registre::Pont::new());
    let donnees = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("Jarvis");
    jarvis_registre::journal::brancher(|niveau, message| journal::ecrire(niveau, message));
    let mut registre = jarvis_registre::Registre::new(jarvis_registre::Ctx::nouveau(cfg.json(), racine.clone(), donnees, hote.clone(), pont.clone()));
    // les lots de modules portes (chaque lot = un crate ; la liste ci-dessous ne change plus)
    let lots = [
        jarvis_modules_exemple::modules(),
        jarvis_modules_systeme::modules(),
        jarvis_modules_web::modules(),
        jarvis_modules_donnees::modules(),
        jarvis_modules_ia::modules(),
    ];
    for m in lots.into_iter().flatten() {
        m.installer(&mut registre);
    }
    let registre = Arc::new(registre);
    registre.lancer_taches();
    let (n_outils, n_regles) = registre.taille();
    info!("Registre Rust : {n_outils} outils, {n_regles} raccourcis");
    let moteur = Arc::new(moteur::Moteur { cfg: cfg.clone(), registre, pont, secours: secours.clone(), hote: hote.clone(), jeton });

    let ctx = Arc::new(Contexte {
        partage,
        barre: barre::Barre::demarrer(cfg.port_barre()),
        cerveau: cerveau::Cerveau::new(cfg.clone(), secours.clone()),
        moteur: moteur.clone(),
        oreilles: Mutex::new(oreilles),
        bouche,
        tx,
        cfg,
    });
    if let Err(e) = serveur::demarrer(ctx.clone(), ctx.cfg.port()) {
        erreur!("{e} (Jarvis tourne déjà ?)");
        return;
    }
    if ctx.cfg.oui("general", "lancer_givre") {
        let cfg = ctx.cfg.clone();
        std::thread::spawn(move || lancer_barre(&cfg));
    }
    {
        let cfg = ctx.cfg.clone();
        std::thread::spawn(move || lancer_studio(&cfg));
    }
    if ctx.cfg.oui("serveur", "secours_au_demarrage") {
        let s = secours.clone();
        std::thread::spawn(move || {
            s.assurer();
        });
    }
    orchestre::Jarvis::new(ctx.clone(), rx).lancer();
    let code = hote.sortie.load(Ordering::SeqCst);
    info!("JarvisVoix s'arrête (code {code}).");
    secours.arreter();
    // « Quitter Jarvis » : l'ile et les widgets partent aussi (pas pour « Couper la voix » ni « Redemarrer »)
    if code == moteur::SORTIE_QUITTER && ctx.cfg.oui("general", "lancer_givre") && barre_exe(&ctx.cfg).is_some() {
        let _ = jarvis_registre::http::requete("POST", ctx.cfg.port_barre(), "/quitter", Some(&serde_json::json!({})), &[], std::time::Duration::from_secs(2));
    }
    if code == moteur::SORTIE_QUITTER {
        fermer_studio();
    }
    std::process::exit(code);
}

/// Un jeton aleatoire pour les routes /interne/* (partage avec le Python de secours par l'environnement).
fn jeton_interne() -> String {
    if let Ok(j) = std::env::var("JARVIS_JETON") {
        return j; // tests
    }
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let a = h.finish();
    let b = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{a:016x}{b:016x}")
}

/// La barre de Jarvis (l'ile) : `[general] givre_exe`, sinon a cote de Jarvis, sinon la version compilee.
fn barre_exe(cfg: &Config) -> Option<PathBuf> {
    let configuree = cfg.txt("general", "givre_exe");
    let mut candidats = Vec::new();
    if !configuree.trim().is_empty() {
        candidats.push(PathBuf::from(configuree));
    }
    candidats.push(cfg.racine.join("JarvisBarre.exe"));
    candidats.push(cfg.racine.join("barre").join("target").join("release").join("JarvisBarre.exe"));
    candidats.into_iter().find(|p| p.is_file())
}

/// Lance la barre si elle ne tourne pas (comme `Givre.lancer` de core/givre.py), sans fenetre, detachee.
fn lancer_barre(cfg: &Config) {
    use std::os::windows::process::CommandExt;
    let repond = || http::requete("GET", cfg.port_barre(), "/etat", None, 2).is_ok_and(|r| r.code == 200);
    if repond() {
        return;
    }
    let Some(exe) = barre_exe(cfg) else {
        info!("Barre introuvable (JarvisBarre.exe) : je continue sans elle.");
        return;
    };
    info!("Je lance la barre : {}", exe.display());
    let mut c = std::process::Command::new(&exe);
    c.args(cfg.txt("general", "givre_arguments").split_whitespace())
        .current_dir(exe.parent().unwrap_or(&cfg.racine))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0000_0008 | 0x0000_0200); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
    let _ = c.spawn();
}

/// Jarvis Studio (JarvisStudio.exe) : a cote de Jarvis, sinon la version compilee (studio\target\release\).
fn studio_exe(cfg: &Config) -> Option<PathBuf> {
    [cfg.racine.join("JarvisStudio.exe"), cfg.racine.join("studio").join("target").join("release").join("JarvisStudio.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

fn fenetre_studio() -> windows_sys::Win32::Foundation::HWND {
    let titre: Vec<u16> = "Jarvis Studio\0".encode_utf16().collect();
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(std::ptr::null(), titre.as_ptr()) }
}

/// `[studio] demarrage` : "reduit" (defaut : reduit dans la barre des taches, sans prendre le focus), "ouvert" ou "non".
/// Un seul exemplaire : rien si la fenetre « Jarvis Studio » existe deja.
fn lancer_studio(cfg: &Config) {
    use std::os::windows::process::CommandExt;
    let mode = cfg.txt("studio", "demarrage").trim().to_lowercase();
    if mode == "non" {
        return;
    }
    if !fenetre_studio().is_null() {
        return;
    }
    let Some(exe) = studio_exe(cfg) else {
        info!("Studio introuvable (JarvisStudio.exe) : je continue sans lui.");
        return;
    };
    info!("Je lance Jarvis Studio : {} ({})", exe.display(), if mode == "ouvert" { "ouvert" } else { "reduit" });
    let mut c = std::process::Command::new(&exe);
    if mode != "ouvert" {
        c.arg("--reduit");
    }
    c.current_dir(exe.parent().unwrap_or(&cfg.racine))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0000_0008 | 0x0000_0200); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
    let _ = c.spawn();
}

/// « Quitter Jarvis » : ferme Studio proprement (WM_CLOSE), puis lui laisse 3 s.
fn fermer_studio() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let h = fenetre_studio();
    if h.is_null() {
        return;
    }
    unsafe {
        PostMessageW(h, WM_CLOSE, 0, 0);
    }
    for _ in 0..30 {
        if fenetre_studio().is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
