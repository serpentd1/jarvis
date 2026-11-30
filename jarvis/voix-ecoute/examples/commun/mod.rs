#![allow(dead_code)]
use std::path::PathBuf;
use voix_ecoute::ConfigEcoute;

pub fn racine() -> PathBuf {
    // jarvis\voix-ecoute -> jarvis
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// Initialise ONNX Runtime (a faire une seule fois, par l'appelant).
pub fn init_ort() {
    let dll = racine().join("runtime").join("onnxruntime.dll");
    ort::init_from(dll.to_string_lossy().to_string()).commit().expect("initialisation d'ONNX Runtime");
}

pub fn config() -> ConfigEcoute {
    let mut c = ConfigEcoute::default();
    c.dossier_modeles = racine().join("modeles");
    c
}

/// Memoire privee du processus (Mo).
pub fn ram_mo() -> f64 {
    #[repr(C)]
    struct Compteurs {
        cb: u32,
        page_faults: u32,
        peak_ws: usize,
        ws: usize,
        qpp: usize,
        qp: usize,
        qnpp: usize,
        qnp: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(p: isize, c: *mut Compteurs, cb: u32) -> i32;
    }
    unsafe {
        let mut c: Compteurs = std::mem::zeroed();
        c.cb = std::mem::size_of::<Compteurs>() as u32;
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
        c.private as f64 / 1048576.0
    }
}
