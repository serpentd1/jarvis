//! Souris et clavier de Windows (port de `core/controle.py`) : touches, raccourcis, frappe, molette.
//! Les modules parlent au trait [`Controle`] ; [`Bureau`] est la vraie implementation (SendInput), les tests
//! utilisent une fausse qui note ce qu'on lui demande (aucune touche n'est jamais envoyee au bureau en test).
//! Non porte : capture d'ecran, deplacer/cliquer (seul ecran.py s'en sert, c'est un autre lot).

use std::sync::Mutex;

pub const TOUCHE_HAUT: u32 = 0x0002;
pub const UNICODE: u32 = 0x0004;

/// Code de touche virtuelle d'un nom (« ctrl », « f5 », « a »…). None si on ne connait pas la touche.
pub fn code_touche(nom: &str) -> Option<u16> {
    let nom = nom.trim().to_lowercase();
    let t = match nom.as_str() {
        "ctrl" | "control" | "controle" => 0x11,
        "alt" => 0x12,
        "maj" | "shift" | "majuscule" => 0x10,
        "win" | "windows" => 0x5B,
        "entree" | "enter" | "entrer" => 0x0D,
        "echap" | "echappe" | "escape" => 0x1B,
        "tab" | "tabulation" => 0x09,
        "espace" => 0x20,
        "retour" | "effacer" | "backspace" => 0x08,
        "suppr" | "supprimer" => 0x2E,
        "haut" => 0x26,
        "bas" => 0x28,
        "gauche" => 0x25,
        "droite" => 0x27,
        "debut" => 0x24,
        "fin" => 0x23,
        "page haut" => 0x21,
        "page bas" => 0x22,
        "imprime ecran" => 0x2C,
        _ => 0,
    };
    if t != 0 {
        return Some(t);
    }
    let c: Vec<char> = nom.chars().collect();
    if c.len() >= 2 && c[0] == 'f' && c[1..].iter().all(|x| x.is_ascii_digit()) {
        let n: u16 = nom[1..].parse().ok()?;
        if (1..=12).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    if c.len() == 1 && c[0].is_alphanumeric() {
        // ord(nom.upper()) : lettres et chiffres ASCII ; un accent n'a pas de code de touche utile
        let u = c[0].to_uppercase().next()?;
        return u32::from(u).try_into().ok().filter(|v: &u16| *v < 0x80);
    }
    None
}

/// Une entree clavier ou souris (ce qu'on passe a `SendInput`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entree {
    Touche { vk: u16, scan: u16, drapeaux: u32 },
    Molette(i32),
}

/// Les entrees d'un raccourci : toutes les touches enfoncees dans l'ordre, puis relachees dans l'ordre inverse.
pub fn entrees_raccourci(touches: &[String]) -> Option<Vec<Entree>> {
    let codes: Vec<u16> = touches.iter().map(|t| code_touche(t)).collect::<Option<_>>()?;
    if codes.is_empty() {
        return None;
    }
    let mut v: Vec<Entree> = codes.iter().map(|&vk| Entree::Touche { vk, scan: 0, drapeaux: 0 }).collect();
    v.extend(codes.iter().rev().map(|&vk| Entree::Touche { vk, scan: 0, drapeaux: TOUCHE_HAUT }));
    Some(v)
}

/// Les deux entrees (appui, relachement) de chaque « morceau » UTF-16 d'un caractere.
pub fn entrees_caractere(c: char) -> Vec<Entree> {
    let mut tampon = [0u16; 2];
    let mut v = Vec::new();
    for &code in c.encode_utf16(&mut tampon).iter() {
        v.push(Entree::Touche { vk: 0, scan: code, drapeaux: UNICODE });
        v.push(Entree::Touche { vk: 0, scan: code, drapeaux: UNICODE | TOUCHE_HAUT });
    }
    v
}

/// Ce que les modules demandent au clavier et a la souris.
pub trait Controle: Send + Sync {
    /// Appuie ensemble sur des touches. Faux si une touche est inconnue.
    fn raccourci(&self, touches: &[String]) -> bool;
    /// Tape le texte dans la fenetre active.
    fn taper(&self, texte: &str);
    /// crans > 0 : vers le haut ; < 0 : vers le bas.
    fn molette(&self, crans: i32);
    /// Début d'un pilotage (bandeau « Jarvis pilote », arrêt d'urgence) : rien dans les tests.
    fn debut(&self) {}
}

/// Le vrai clavier et la vraie souris (SendInput).
pub struct Bureau;

impl Bureau {
    fn envoyer(entrees: &[Entree]) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let tableau: Vec<INPUT> = entrees
            .iter()
            .map(|e| unsafe {
                let mut i: INPUT = std::mem::zeroed();
                match *e {
                    Entree::Touche { vk, scan, drapeaux } => {
                        i.r#type = INPUT_KEYBOARD;
                        i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: drapeaux, time: 0, dwExtraInfo: 0 };
                    }
                    Entree::Molette(donnee) => {
                        i.r#type = INPUT_MOUSE;
                        i.Anonymous.mi = MOUSEINPUT { dx: 0, dy: 0, mouseData: donnee as u32, dwFlags: MOUSEEVENTF_WHEEL, time: 0, dwExtraInfo: 0 };
                    }
                }
                i
            })
            .collect();
        if !tableau.is_empty() {
            unsafe { SendInput(tableau.len() as u32, tableau.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        }
    }
}

impl Controle for Bureau {
    fn debut(&self) {
        jarvis_registre::pilotage::nouvelle_session();
    }

    fn raccourci(&self, touches: &[String]) -> bool {
        match entrees_raccourci(touches) {
            Some(e) => {
                if jarvis_registre::pilotage::autoriser() {
                    Bureau::envoyer(&e);
                }
                true
            }
            None => false,
        }
    }

    fn taper(&self, texte: &str) {
        for c in texte.chars() {
            if !jarvis_registre::pilotage::autoriser() {
                return; // arrêt d'urgence : on s'arrête au milieu du texte
            }
            if c == '\n' {
                self.raccourci(&["entree".to_string()]);
                continue;
            }
            Bureau::envoyer(&entrees_caractere(c));
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }

    fn molette(&self, crans: i32) {
        if jarvis_registre::pilotage::autoriser() {
            Bureau::envoyer(&[Entree::Molette(120 * crans)]);
        }
    }
}

/// Faux controle pour les tests : garde ce qu'on lui demande, n'envoie rien.
#[derive(Default)]
pub struct ControleMuet {
    pub raccourcis: Mutex<Vec<Vec<String>>>,
    pub tapes: Mutex<Vec<String>>,
    pub crans: Mutex<Vec<i32>>,
}

impl Controle for ControleMuet {
    fn raccourci(&self, touches: &[String]) -> bool {
        let ok = entrees_raccourci(touches).is_some();
        if ok {
            self.raccourcis.lock().unwrap().push(touches.to_vec());
        }
        ok
    }
    fn taper(&self, texte: &str) {
        self.tapes.lock().unwrap().push(texte.to_string());
    }
    fn molette(&self, crans: i32) {
        self.crans.lock().unwrap().push(crans);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches() {
        assert_eq!(code_touche("Ctrl"), Some(0x11));
        assert_eq!(code_touche("f5"), Some(0x74));
        assert_eq!(code_touche("F12"), Some(0x7B));
        assert_eq!(code_touche("f13"), None);
        assert_eq!(code_touche("a"), Some(b'A' as u16));
        assert_eq!(code_touche("7"), Some(b'7' as u16));
        assert_eq!(code_touche("n'importe"), None);
        assert_eq!(code_touche(""), None);
    }

    #[test]
    fn raccourci_appuie_puis_relache_a_l_envers() {
        let e = entrees_raccourci(&["ctrl".into(), "c".into()]).unwrap();
        assert_eq!(e.len(), 4);
        assert_eq!(e[0], Entree::Touche { vk: 0x11, scan: 0, drapeaux: 0 });
        assert_eq!(e[2], Entree::Touche { vk: b'C' as u16, scan: 0, drapeaux: TOUCHE_HAUT });
        assert_eq!(e[3], Entree::Touche { vk: 0x11, scan: 0, drapeaux: TOUCHE_HAUT });
        assert!(entrees_raccourci(&[]).is_none());
        assert!(entrees_raccourci(&["ctrl".into(), "zzz".into()]).is_none());
    }

    #[test]
    fn caracteres_unicode() {
        assert_eq!(entrees_caractere('é').len(), 2);
        assert_eq!(entrees_caractere('😀').len(), 4); // deux « morceaux » UTF-16
    }
}
