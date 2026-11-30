//! Petit client HTTPS en lecture seule (GET) par WinHTTP : pas de bibliothèque TLS à embarquer.
//! Sert à la météo de secours (Open-Meteo) et à la recherche YouTube.

use std::ffi::c_void;
use windows_sys::Win32::Networking::WinHttp::*;

fn large(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Poignee(*mut c_void);
impl Drop for Poignee {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Encodage d'un paramètre d'URL (`urllib.parse.quote_plus`).
pub fn quote_plus(texte: &str) -> String {
    let mut s = String::new();
    for b in texte.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => s.push(b as char),
            b' ' => s.push('+'),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

/// `GET url` (http ou https). Renvoie (code HTTP, corps en texte UTF-8).
pub fn get(url: &str, en_tetes: &[(&str, &str)], delai_ms: i32) -> Result<(u16, String), String> {
    let (https, reste) = match url.split_once("://") {
        Some(("https", r)) => (true, r),
        Some(("http", r)) => (false, r),
        _ => return Err("adresse non prise en charge".into()),
    };
    let (hote_port, chemin) = match reste.find('/') {
        Some(i) => (&reste[..i], &reste[i..]),
        None => (reste, "/"),
    };
    let (hote, port) = match hote_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "port invalide")?),
        None => (hote_port, if https { 443 } else { 80 }),
    };
    unsafe {
        let agent = large("Jarvis");
        let session = Poignee(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0));
        if session.0.is_null() {
            return Err("WinHttpOpen".into());
        }
        WinHttpSetTimeouts(session.0, delai_ms, delai_ms, delai_ms, delai_ms);
        let h = large(hote);
        let connexion = Poignee(WinHttpConnect(session.0, h.as_ptr(), port, 0));
        if connexion.0.is_null() {
            return Err("connexion impossible".into());
        }
        let verbe = large("GET");
        let objet = large(chemin);
        let requete = Poignee(WinHttpOpenRequest(
            connexion.0,
            verbe.as_ptr(),
            objet.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            if https { WINHTTP_FLAG_SECURE } else { 0 },
        ));
        if requete.0.is_null() {
            return Err("requête impossible".into());
        }
        let entetes: String = en_tetes.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let e = large(&entetes);
        let (ptr_e, len_e) = if entetes.is_empty() { (std::ptr::null(), 0) } else { (e.as_ptr(), u32::MAX) };
        if WinHttpSendRequest(requete.0, ptr_e, len_e, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(requete.0, std::ptr::null_mut()) == 0 {
            return Err("pas de réponse".into());
        }
        let mut code: u32 = 0;
        let mut taille = 4u32;
        WinHttpQueryHeaders(requete.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut code as *mut u32 as *mut c_void, &mut taille, std::ptr::null_mut());
        let mut corps = Vec::new();
        let mut tampon = vec![0u8; 16384];
        loop {
            let mut lu = 0u32;
            if WinHttpReadData(requete.0, tampon.as_mut_ptr() as *mut c_void, tampon.len() as u32, &mut lu) == 0 || lu == 0 {
                break;
            }
            corps.extend_from_slice(&tampon[..lu as usize]);
            if corps.len() > 8_000_000 {
                break;
            }
        }
        Ok((code as u16, String::from_utf8_lossy(&corps).into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote() {
        assert_eq!(quote_plus("chats mignons é"), "chats+mignons+%C3%A9");
    }
}
