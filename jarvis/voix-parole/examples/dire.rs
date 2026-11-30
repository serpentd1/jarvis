//! Usage : dire "texte" [moteur] [--voix NOM] [--wav FICHIER.wav] [--vitesse 1.0]
//! Dit le texte (ou l'ecrit dans un WAV avec --wav) et affiche mesures de latence et de memoire.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use voix_parole::{ConfigParole, EvenementParole, Parole};

struct Journal;
impl log::Log for Journal {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        eprintln!("[{}] {}", r.level(), r.args());
    }
    fn flush(&self) {}
}

#[cfg(windows)]
pub fn memoire_privee_mo() -> f64 {
    #[repr(C)]
    struct Compteurs {
        cb: u32,
        faute: u32,
        pic_ws: usize,
        ws: usize,
        pic_pool_p: usize,
        pool_p: usize,
        pic_pool_np: usize,
        pool_np: usize,
        fichier: usize,
        pic_fichier: usize,
        privee: usize,
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(h: isize, c: *mut Compteurs, cb: u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
    }
    unsafe {
        let mut c: Compteurs = std::mem::zeroed();
        c.cb = std::mem::size_of::<Compteurs>() as u32;
        GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
        c.privee as f64 / 1048576.0
    }
}
#[cfg(not(windows))]
pub fn memoire_privee_mo() -> f64 {
    0.0
}

fn main() {
    let _ = log::set_logger(&Journal).map(|()| log::set_max_level(log::LevelFilter::Debug));
    let mut texte = String::new();
    let mut cfg = ConfigParole::default();
    let jarvis = std::env::var("JARVIS_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."));
    cfg.dossier_modeles = jarvis.join("modeles");
    let mut wav: Option<PathBuf> = None;
    let mut pos = 0;
    let mut repetitions = 1;
    let mut prechauffer = false;
    let mut attente = 0u64;
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--voix" => cfg.voix = a.next().unwrap_or_default(),
            "--wav" => wav = a.next().map(PathBuf::from),
            "--vitesse" => cfg.vitesse = a.next().and_then(|v| v.parse().ok()).unwrap_or(1.0),
            "--sortie" => cfg.sortie = a.next(),
            "--repeter" => repetitions = a.next().and_then(|v| v.parse().ok()).unwrap_or(1),
            "--prechauffer" => prechauffer = true,
            "--attendre" => attente = a.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            _ => {
                if pos == 0 {
                    texte = x;
                } else {
                    cfg.moteur = x;
                }
                pos += 1;
            }
        }
    }
    if texte.is_empty() {
        eprintln!("usage : dire \"texte\" [edge|piper|kokoro] [--voix NOM] [--wav F.wav] [--vitesse 1.0] [--sortie NOM]");
        std::process::exit(2);
    }
    if cfg.voix == "denise" && cfg.moteur != "edge" {
        cfg.voix = String::new(); // voix par defaut du moteur choisi
    }
    let dll = jarvis.join("runtime").join("onnxruntime.dll");
    if let Err(e) = ort::init_from(dll.to_string_lossy().to_string()).commit() {
        eprintln!("ort : {e}");
    }
    println!("memoire privee au demarrage du programme : {:.1} Mo", memoire_privee_mo());
    let (tx, rx) = mpsc::channel();
    let t0 = Instant::now();
    let p = Parole::demarrer(cfg, move |e| {
        let _ = tx.send((Instant::now(), e));
    })
    .expect("demarrage");
    println!("memoire privee, moteur vocal demarre (au repos) : {:.1} Mo", memoire_privee_mo());
    println!("sorties : {:?}", Parole::liste_sorties());
    if let Some(w) = wav {
        let t = Instant::now();
        p.synthetiser_wav(&texte, &w).expect("wav");
        println!("WAV ecrit en {:.0} ms : {}  (memoire privee {:.1} Mo)", t.elapsed().as_secs_f64() * 1000.0, w.display(), memoire_privee_mo());
        return;
    }
    let _ = t0;
    if prechauffer {
        p.prechauffer();
        std::thread::sleep(Duration::from_millis(1500));
    }
    let mut pic = 0f64;
    for tour in 0..repetitions {
    println!("--- essai {} ---", tour + 1);
    let t0 = Instant::now();
    p.dire(&texte);
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((t, e)) => {
                println!("{:>6.0} ms : {:?}   (memoire privee {:.1} Mo)", (t - t0).as_secs_f64() * 1000.0, e, memoire_privee_mo());
                if matches!(e, EvenementParole::Fin | EvenementParole::Interrompu) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => pic = pic.max(memoire_privee_mo()),
            Err(_) => break,
        }
        if t0.elapsed() > Duration::from_secs(90) {
            println!("delai depasse");
            break;
        }
    }
        }
    println!("pic memoire privee pendant la parole : {:.1} Mo", pic.max(memoire_privee_mo()));
    std::thread::sleep(Duration::from_millis(1500));
    println!("memoire privee apres la parole (flux ferme) : {:.1} Mo ; parle() = {}", memoire_privee_mo(), p.parle());
    if attente > 0 {
        std::thread::sleep(Duration::from_secs(attente));
        println!("memoire privee {} s plus tard (modeles decharges) : {:.1} Mo", attente, memoire_privee_mo());
    }
}
