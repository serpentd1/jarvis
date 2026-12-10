//! Coffre de clés de Jarvis Studio (chiffré avec DPAPI : lisible seulement par ta session Windows).
//!
//! Ordre de recherche d'une clé : 1. le coffre de Studio (cles.bin), 2. le coffre de Jarvis
//! (%APPDATA%\Jarvis\barre\ia.bin, lu en lecture seule, jamais modifié), 3. les variables d'environnement.
//! Une clé n'est jamais écrite en clair sur le disque ni dans le journal.

use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};

fn dpapi(data: &[u8], proteger: bool) -> Option<Vec<u8>> {
    unsafe {
        let entree = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut sortie = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
        let ok = if proteger {
            CryptProtectData(&entree, null(), null(), null(), null(), 1, &mut sortie)
        } else {
            CryptUnprotectData(&entree, null_mut(), null(), null(), null(), 1, &mut sortie)
        };
        if ok == 0 || sortie.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(sortie.pbData, sortie.cbData as usize).to_vec();
        LocalFree(sortie.pbData as _);
        Some(v)
    }
}

/// D'où vient une clé (affiché dans les réglages).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Studio,
    Jarvis,
    Environnement,
}

impl Source {
    pub fn libelle(self) -> &'static str {
        match self {
            Source::Studio => "saisie dans Studio",
            Source::Jarvis => "reprise de Jarvis",
            Source::Environnement => "variable d'environnement",
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Fichier {
    cles: HashMap<String, String>,
}

/// Une entrée du coffre de Jarvis (ia.bin) : seuls les champs utiles.
#[derive(Deserialize, Default)]
#[serde(default)]
struct EntreeJarvis {
    nom: String,
    url: String,
    cle: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FichierJarvis {
    fournisseurs: Vec<EntreeJarvis>,
}

#[derive(Default, Clone)]
pub struct Coffre {
    studio: HashMap<String, String>,
    /// Clés reprises de Jarvis, indexées par l'identifiant du fournisseur de Studio.
    jarvis: HashMap<String, String>,
}

fn chemin() -> PathBuf {
    crate::stockage::dossier().join("cles.bin")
}

/// Associe une entrée du coffre de Jarvis à un fournisseur de Studio, d'après son adresse ou son nom.
fn id_depuis_jarvis(e: &EntreeJarvis) -> Option<&'static str> {
    let u = e.url.to_lowercase();
    let n = e.nom.to_lowercase();
    let t = format!("{u} {n}");
    let table: [(&str, &str); 10] = [
        ("nvidia", "nvidia"),
        ("anthropic", "anthropic"),
        ("openai.com", "openai"),
        ("generativelanguage", "gemini"),
        ("groq", "groq"),
        ("mistral", "mistral"),
        ("deepseek", "deepseek"),
        ("openrouter", "openrouter"),
        ("models.github", "github"),
        ("github", "github"),
    ];
    table.iter().find(|(motif, _)| t.contains(motif)).map(|(_, id)| *id)
}

fn variable_env(id: &str) -> &'static [&'static str] {
    match id {
        "nvidia" => &["NVIDIA_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "openai" => &["OPENAI_API_KEY"],
        "gemini" => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        "groq" => &["GROQ_API_KEY"],
        "mistral" => &["MISTRAL_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "github" => &["GITHUB_TOKEN"],
        "brave" => &["BRAVE_API_KEY", "BRAVE_SEARCH_API_KEY"],
        "tavily" => &["TAVILY_API_KEY"],
        _ => &[],
    }
}

impl Coffre {
    pub fn charger() -> Coffre {
        let studio = std::fs::read(chemin())
            .ok()
            .and_then(|b| dpapi(&b, false))
            .and_then(|b| serde_json::from_slice::<Fichier>(&b).ok())
            .map(|f| f.cles)
            .unwrap_or_default();
        Coffre { studio, jarvis: lire_jarvis() }
    }

    fn ecrire(&self) {
        let f = Fichier { cles: self.studio.clone() };
        if let Some(b) = serde_json::to_vec(&f).ok().and_then(|j| dpapi(&j, true)) {
            let _ = std::fs::create_dir_all(crate::stockage::dossier());
            let _ = crate::stockage::ecrire_atomique(&chemin(), b);
        }
    }

    pub fn definir(&mut self, id: &str, cle: &str) {
        let cle = nettoyer(cle);
        if cle.is_empty() {
            self.studio.remove(id);
        } else {
            self.studio.insert(id.to_string(), cle);
        }
        self.ecrire();
    }

    /// La clé et sa provenance (à ne jamais afficher ni journaliser).
    pub fn cle(&self, id: &str) -> Option<(String, Source)> {
        if std::env::var_os("JARVIS_STUDIO_SANS_CLES").is_some() {
            return None; // tests et captures : jamais de requête avec une vraie clé
        }
        if let Some(c) = self.studio.get(id).filter(|c| !c.is_empty()) {
            return Some((c.clone(), Source::Studio));
        }
        if let Some(c) = self.jarvis.get(id).filter(|c| !c.is_empty()) {
            return Some((c.clone(), Source::Jarvis));
        }
        for v in variable_env(id) {
            if let Ok(c) = std::env::var(v) {
                let c = c.trim().to_string();
                if !c.is_empty() {
                    return Some((c, Source::Environnement));
                }
            }
        }
        None
    }

    pub fn source(&self, id: &str) -> Option<Source> {
        self.cle(id).map(|(_, s)| s)
    }
}

/// Retire les espaces, guillemets et préfixes collés avec la clé (« Bearer xxx », « KEY="xxx" »).
pub fn nettoyer(s: &str) -> String {
    let mut t = s.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    if let Some((_, droite)) = t.split_once('=') {
        if !t.starts_with("sk-") && !droite.is_empty() {
            t = droite.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        }
    }
    if let Some(reste) = t.strip_prefix("Bearer ") {
        t = reste.trim().to_string();
    }
    t
}

fn lire_jarvis() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(appdata) = std::env::var_os("APPDATA") else { return out };
    let p = PathBuf::from(appdata).join("Jarvis").join("barre").join("ia.bin");
    let Some(f) = std::fs::read(p)
        .ok()
        .and_then(|b| dpapi(&b, false))
        .and_then(|b| serde_json::from_slice::<FichierJarvis>(&b).ok())
    else {
        return out;
    };
    for e in &f.fournisseurs {
        if e.cle.trim().is_empty() {
            continue;
        }
        if let Some(id) = id_depuis_jarvis(e) {
            out.entry(id.to_string()).or_insert_with(|| e.cle.trim().to_string());
        }
    }
    out
}

/// Masque une clé pour l'affichage (jamais la clé entière).
pub fn masquer(c: &str) -> String {
    let n = c.chars().count();
    if n <= 8 {
        "••••".to_string()
    } else {
        let fin: String = c.chars().skip(n - 3).collect();
        format!("••••••{fin}")
    }
}
