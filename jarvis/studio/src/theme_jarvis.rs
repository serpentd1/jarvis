//! Suit le thème choisi dans Jarvis : %APPDATA%\Jarvis\barre\config.json (ile.preset, ile.g_auto_theme, g_jour, g_nuit).
//! Le fichier est relu quand sa date change (vérification toutes les secondes) : le thème bascule en direct.
//! Lecture seule : Studio n'écrit jamais dans la configuration de Jarvis.

use std::path::PathBuf;
use std::time::SystemTime;

use serde_json::Value;

/// Indices de « Noir » et « Blanc » dans la barre (island_draw::PRESETS) : les autres thèmes gardent le même numéro dans Studio.
const BARRE_NOIR: usize = 23;
const BARRE_BLANC: usize = 24;

fn chemin() -> Option<PathBuf> {
    let a = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(a).join("Jarvis").join("barre").join("config.json"))
}

#[derive(Default)]
pub struct Suivi {
    modif: Option<SystemTime>,
    preset: usize,
    auto: bool,
    jour: f32,
    nuit: f32,
    pub lu: bool,
}

impl Suivi {
    /// Relit le fichier s'il a changé. Renvoie vrai si quelque chose a changé.
    pub fn verifier(&mut self) -> bool {
        let Some(p) = chemin() else { return false };
        let Ok(m) = std::fs::metadata(&p).and_then(|m| m.modified()) else { return false };
        if self.modif == Some(m) {
            return false;
        }
        let Some(v) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
            return false; // fichier en cours d'écriture : on réessaiera
        };
        self.modif = Some(m);
        let ile = &v["ile"];
        let (preset, auto) = (ile["preset"].as_u64().unwrap_or(0) as usize, ile["g_auto_theme"].as_bool().unwrap_or(false));
        let (jour, nuit) = (ile["g_jour"].as_f64().unwrap_or(7.0) as f32, ile["g_nuit"].as_f64().unwrap_or(20.0) as f32);
        let change = !self.lu || preset != self.preset || auto != self.auto || jour != self.jour || nuit != self.nuit;
        self.preset = preset.min(BARRE_BLANC);
        self.auto = auto;
        self.jour = jour;
        self.nuit = nuit;
        self.lu = true;
        change
    }

    /// L'indice du thème à afficher maintenant (« Clair le jour, sombre la nuit » compris, comme Jarvis).
    /// Les thèmes « Noir » et « Blanc » de la barre correspondent à ceux de Studio.
    pub fn indice(&self) -> usize {
        if !self.lu {
            return crate::themes::DEFAUT_STUDIO;
        }
        let plat = self.preset >= BARRE_NOIR;
        let clair = |i: usize| i == BARRE_BLANC || (i < BARRE_NOIR && crate::themes::PRESETS[i].clair);
        let studio = |i: usize| match i {
            BARRE_NOIR => crate::themes::NOIR,
            BARRE_BLANC => crate::themes::BLANC,
            i => i,
        };
        if self.auto {
            let h = heure_decimale();
            let jour = h >= self.jour && h < self.nuit;
            if jour && !clair(self.preset) {
                if plat {
                    return crate::themes::BLANC;
                }
                return crate::themes::PRESETS.iter().position(|q| q.clair).unwrap_or(self.preset);
            }
            if !jour && clair(self.preset) {
                return if plat { crate::themes::NOIR } else { 0 };
            }
        }
        studio(self.preset)
    }
}

fn heure_decimale() -> f32 {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t.wHour as f32 + t.wMinute as f32 / 60.0
    }
}
