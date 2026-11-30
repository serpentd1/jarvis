//! Petit client HTTP/1.1 local (127.0.0.1) sur `std::net`, sans dependance : requetes JSON et flux « chunked »
//! (le flux NDJSON de la barre), avec possibilite de couper la connexion depuis un autre fil.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

#[allow(dead_code)]
pub struct Rep {
    pub code: u16,
    pub corps: Vec<u8>,
}

#[allow(dead_code)]
impl Rep {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.corps).unwrap_or(serde_json::Value::Null)
    }
}

/// Decode « Transfer-Encoding: chunked ».
struct Chunked<R: BufRead> {
    r: R,
    restant: usize,
    fini: bool,
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, tampon: &mut [u8]) -> io::Result<usize> {
        if self.fini || tampon.is_empty() {
            return Ok(0);
        }
        if self.restant == 0 {
            let mut ligne = String::new();
            if self.r.read_line(&mut ligne)? == 0 {
                self.fini = true;
                return Ok(0);
            }
            let taille = ligne.trim().split(';').next().unwrap_or("");
            self.restant = usize::from_str_radix(taille, 16).map_err(|_| io::Error::other("bloc invalide"))?;
            if self.restant == 0 {
                self.fini = true;
                return Ok(0);
            }
        }
        let n = tampon.len().min(self.restant);
        let lu = self.r.read(&mut tampon[..n])?;
        if lu == 0 {
            self.fini = true;
            return Ok(0);
        }
        self.restant -= lu;
        if self.restant == 0 {
            let mut fin = [0u8; 2]; // CRLF apres le bloc
            let _ = self.r.read_exact(&mut fin);
        }
        Ok(lu)
    }
}

/// Une reponse en cours de lecture.
pub struct Flux {
    pub code: u16,
    corps: BufReader<Box<dyn Read + Send>>,
    coupe: TcpStream,
}

impl Flux {
    /// Poignee pour couper la connexion depuis un autre fil (la lecture en cours s'arrete).
    pub fn poignee(&self) -> io::Result<TcpStream> {
        self.coupe.try_clone()
    }

    /// Prochaine ligne (sans fin de ligne), None a la fin du flux.
    pub fn ligne(&mut self) -> io::Result<Option<String>> {
        let mut octets = Vec::new();
        if self.corps.read_until(b'\n', &mut octets)? == 0 {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&octets).trim_end_matches(['\r', '\n']).to_string()))
    }

    pub fn tout(&mut self) -> io::Result<Vec<u8>> {
        let mut v = Vec::new();
        self.corps.read_to_end(&mut v)?;
        Ok(v)
    }
}

pub fn ouvrir(
    methode: &str,
    port: u16,
    chemin: &str,
    corps: Option<&str>,
    connexion: Duration,
    lecture: Duration,
) -> io::Result<Flux> {
    let adresse = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&adresse, connexion)?;
    s.set_read_timeout(Some(lecture))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let _ = s.set_nodelay(true);
    let corps = corps.unwrap_or("");
    // le jeton des API locales (registre/src/jeton.rs) : la barre et le Python de secours l'exigent
    let jeton = jarvis_registre::jeton::lire().map(|j| format!("{}: {j}\r\n", jarvis_registre::jeton::ENTETE)).unwrap_or_default();
    let entete = if methode == "POST" || !corps.is_empty() {
        format!(
            "{methode} {chemin} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{jeton}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            corps.len()
        )
    } else {
        format!("{methode} {chemin} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{jeton}Connection: close\r\n\r\n")
    };
    s.write_all(entete.as_bytes())?;
    s.write_all(corps.as_bytes())?;
    let coupe = s.try_clone()?;
    let mut lecteur = BufReader::new(s);
    let mut ligne = String::new();
    lecteur.read_line(&mut ligne)?;
    let code: u16 = ligne.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| io::Error::other("reponse HTTP invalide"))?;
    let (mut chunked, mut longueur) = (false, None::<u64>);
    loop {
        let mut h = String::new();
        if lecteur.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        let h = h.to_lowercase();
        if let Some(v) = h.strip_prefix("transfer-encoding:") {
            chunked = v.contains("chunked");
        } else if let Some(v) = h.strip_prefix("content-length:") {
            longueur = v.trim().parse().ok();
        }
    }
    let corps: Box<dyn Read + Send> = if chunked {
        Box::new(Chunked { r: lecteur, restant: 0, fini: false })
    } else if let Some(n) = longueur {
        Box::new(lecteur.take(n))
    } else {
        Box::new(lecteur)
    };
    Ok(Flux { code, corps: BufReader::new(corps), coupe })
}

/// Requete simple : toute la reponse.
pub fn requete(methode: &str, port: u16, chemin: &str, corps: Option<&str>, delai_s: u64) -> io::Result<Rep> {
    let mut f = ouvrir(methode, port, chemin, corps, Duration::from_millis(500), Duration::from_secs(delai_s))?;
    let code = f.code;
    Ok(Rep { code, corps: f.tout()? })
}

pub fn post_json(port: u16, chemin: &str, valeur: &serde_json::Value, delai_s: u64) -> io::Result<Rep> {
    requete("POST", port, chemin, Some(&valeur.to_string()), delai_s)
}
