//! Petit client HTTP local (127.0.0.1) sans dépendance : requête JSON, réponse JSON. Sert à parler à la barre
//! (47802) et au Python de secours. HTTP/1.0 : la réponse se termine à la fermeture de la connexion.

use serde_json::Value;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Envoie `methode chemin` à 127.0.0.1:`port` (corps JSON facultatif, `en_tetes` en plus) et renvoie
/// `(code HTTP, corps JSON)` (`Value::Null` si le corps n'est pas du JSON).
pub fn requete(methode: &str, port: u16, chemin: &str, corps: Option<&Value>, en_tetes: &[(&str, &str)], delai: Duration) -> io::Result<(u16, Value)> {
    let adresse = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&adresse, Duration::from_millis(500))?;
    s.set_read_timeout(Some(delai))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let _ = s.set_nodelay(true);
    let corps = corps.map(Value::to_string);
    let mut tete = format!("{methode} {chemin} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in en_tetes {
        tete.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(c) = &corps {
        tete.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", c.len()));
    } else if methode == "POST" {
        tete.push_str("Content-Length: 0\r\n");
    }
    tete.push_str("\r\n");
    s.write_all(tete.as_bytes())?;
    if let Some(c) = &corps {
        s.write_all(c.as_bytes())?;
    }
    let mut brut = Vec::new();
    match s.read_to_end(&mut brut) {
        Ok(_) => {}
        Err(e) if !brut.is_empty() && e.kind() != io::ErrorKind::TimedOut && e.kind() != io::ErrorKind::WouldBlock => {}
        Err(e) => return Err(e),
    }
    let coupure = brut.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io::Error::other("reponse HTTP invalide"))?;
    let tete = String::from_utf8_lossy(&brut[..coupure]);
    let code: u16 = tete.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| io::Error::other("reponse HTTP invalide"))?;
    let chunked = tete.to_lowercase().contains("transfer-encoding: chunked");
    let corps = &brut[coupure + 4..];
    let corps = if chunked { decoder_chunked(corps) } else { corps.to_vec() };
    Ok((code, serde_json::from_slice(&corps).unwrap_or(Value::Null)))
}

fn decoder_chunked(mut b: &[u8]) -> Vec<u8> {
    let mut sortie = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let taille = String::from_utf8_lossy(&b[..i]);
        let Ok(n) = usize::from_str_radix(taille.trim().split(';').next().unwrap_or(""), 16) else { break };
        b = &b[i + 2..];
        if n == 0 || b.len() < n {
            sortie.extend_from_slice(&b[..b.len().min(n)]);
            break;
        }
        sortie.extend_from_slice(&b[..n]);
        b = b.get(n + 2..).unwrap_or(&[]);
    }
    sortie
}
