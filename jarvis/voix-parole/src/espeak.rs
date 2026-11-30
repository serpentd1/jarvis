//! espeak-ng charge a la demande (libloading) : texte -> phonemes IPA, par clause.

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::Path;

use std::sync::Mutex;

use libloading::Library;

/// espeak-ng a un etat global au processus : plusieurs `Espeak` (plusieurs `Parole`) partagent une seule initialisation,
/// et un seul appelant a la fois phonemise.
static GLOBAL: Mutex<usize> = Mutex::new(0);

type FnInit = unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int;
type FnVoix = unsafe extern "C" fn(*const c_char) -> c_int;
type FnPhonemes = unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char;
type FnFin = unsafe extern "C" fn() -> c_int;

pub struct Espeak {
    fin: FnFin,
    voix: FnVoix,
    phonemes: FnPhonemes,
    voix_courante: String,
    // doit rester le dernier champ utilise : la bibliotheque est dechargee au drop
    _lib: Library,
}

/// Une clause : phonemes, ponctuation qui la termine (« . ? ! , : ; » ou vide) et fin de phrase.
pub struct Clause {
    pub phonemes: String,
    pub terminaison: String,
    pub fin_phrase: bool,
    /// Le texte d'origine avait une espace avant la ponctuation (typographie francaise : « bonjour ? »).
    pub espace_avant: bool,
}

impl Espeak {
    /// `dll` : espeak-ng.dll ; `dossier` : le dossier qui CONTIENT `espeak-ng-data`.
    pub fn charger(dll: &Path, dossier: &Path) -> Result<Self, String> {
        if !dossier.join("espeak-ng-data").is_dir() {
            return Err(format!("espeak-ng-data introuvable dans {}", dossier.display()));
        }
        unsafe {
            let lib = Library::new(dll).map_err(|e| format!("chargement de {} : {e}", dll.display()))?;
            let init: FnInit = *lib.get(b"espeak_Initialize\0").map_err(|e| e.to_string())?;
            let voix: FnVoix = *lib.get(b"espeak_SetVoiceByName\0").map_err(|e| e.to_string())?;
            let phonemes: FnPhonemes = *lib.get(b"espeak_TextToPhonemes\0").map_err(|e| e.to_string())?;
            let fin: FnFin = *lib.get(b"espeak_Terminate\0").map_err(|e| e.to_string())?;
            let chemin = CString::new(dossier.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
            // AUDIO_OUTPUT_SYNCHRONOUS = 2, DONT_EXIT = 0x8000
            let mut refs = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
            if *refs == 0 {
                let r = init(2, 0, chemin.as_ptr(), 0x8000);
                if r < 0 {
                    return Err("espeak_Initialize a echoue".into());
                }
            }
            *refs += 1;
            Ok(Espeak { fin, voix, phonemes, voix_courante: String::new(), _lib: lib })
        }
    }

    pub fn definir_voix(&mut self, nom: &str) -> Result<(), String> {
        let c = CString::new(nom).map_err(|e| e.to_string())?;
        let r = unsafe { (self.voix)(c.as_ptr()) };
        if r != 0 {
            return Err(format!("voix espeak « {nom} » inconnue (code {r})"));
        }
        self.voix_courante = nom.to_string();
        Ok(())
    }

    /// Phonemes IPA du texte, clause par clause. `mode` : bit 1 (0x02) = IPA ; bit 0x80 = tie ; etc.
    pub fn phonemiser(&mut self, texte: &str, mode: c_int) -> Vec<Clause> {
        let _verrou = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        if !self.voix_courante.is_empty() {
            if let Ok(c) = CString::new(self.voix_courante.as_str()) {
                unsafe { (self.voix)(c.as_ptr()) };
            }
        }
        let c = match CString::new(texte.replace('\0', " ")) {
            Ok(c) => c,
            Err(_) => return vec![],
        };
        let octets = c.as_bytes_with_nul();
        let debut = octets.as_ptr();
        let mut ptr: *const c_void = debut as *const c_void;
        let mut clauses = Vec::new();
        let mut garde = 0;
        while !ptr.is_null() && garde < 10_000 {
            garde += 1;
            let avant = ptr as usize - debut as usize;
            let ph = unsafe { (self.phonemes)(&mut ptr as *mut *const c_void, 1, mode) };
            let apres = if ptr.is_null() { octets.len() - 1 } else { ptr as usize - debut as usize };
            let ph = if ph.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(ph) }.to_string_lossy().into_owned() };
            let consomme = String::from_utf8_lossy(&octets[avant.min(octets.len() - 1)..apres.max(avant).min(octets.len() - 1)]).into_owned();
            log::trace!("espeak clause {:?} -> {:?} ({}..{})", consomme, ph, avant, apres);
            // espeak avance de un caractere au-dela de la ponctuation (lecture anticipee), sauf en fin de texte
            let fin = if ptr.is_null() { consomme.trim_end() } else { let mut c = consomme.chars(); c.next_back(); c.as_str().trim_end() };
            let (terminaison, fin_phrase) = match fin.chars().last() {
                Some('.') | Some('…') => (".", true),
                Some('?') => ("?", true),
                Some('!') => ("!", true),
                Some(',') => (",", false),
                Some(':') => (":", false),
                Some(';') => (";", false),
                _ => ("", false),
            };
            let espace_avant = !terminaison.is_empty() && fin.trim_end_matches(terminaison.chars().next().unwrap()).ends_with(char::is_whitespace);
            clauses.push(Clause { phonemes: ph, terminaison: terminaison.to_string(), fin_phrase: fin_phrase || ptr.is_null(), espace_avant });
            if apres <= avant && !ptr.is_null() {
                break; // pas de progres : on s'arrete
            }
        }
        clauses
    }
}

impl Drop for Espeak {
    fn drop(&mut self) {
        let mut refs = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        *refs = refs.saturating_sub(1);
        if *refs == 0 {
            unsafe {
                (self.fin)();
            }
        }
    }
}
