//! Voix Edge (service « lecture a voix haute » de Microsoft) : WebSocket + SSML + MP3 decode au fil de l'eau.
//! Protocole identique a `edge_tts` 7.3.1 (jeton Sec-MS-GEC v2, en-tetes d'extension Chrome).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nanomp3_core::{Decoder, MAX_SAMPLES_PER_FRAME};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Connector, Message, WebSocket};

use crate::drm;

const HOTE: &str = "speech.platform.bing.com";
const CHEMIN: &str = "/consumer/speech/synthesize/readaloud/edge/v1";
const VERSION_CHROMIUM: &str = "143.0.3650.75";
const ORIGINE: &str = "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold";
/// Au-dela, on ne se fie plus a la connexion (le service a pu la fermer) : on en ouvre une neuve.
pub const REPOS_MAX: Duration = Duration::from_secs(45);
pub const FREQ_EDGE: u32 = 24000;

const CONFIG: &str = "Content-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n{\"context\":{\"synthesis\":{\"audio\":{\"metadataoptions\":{\"sentenceBoundaryEnabled\":\"false\",\"wordBoundaryEnabled\":\"false\"},\"outputFormat\":\"audio-24khz-48kbitrate-mono-mp3\"}}}}\r\n";

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub struct ErreurEdge {
    pub message: String,
    /// Du son a deja ete donne a l'appelant avant l'erreur (pas de repli possible sur la phrase).
    pub donne: bool,
}

pub struct EdgeClient {
    ws: Option<Ws>,
    dernier: Instant,
    decalage: f64,
    tls: Option<Arc<rustls::ClientConfig>>,
}

fn alea() -> u64 {
    let mut h = RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}

fn hex32() -> String {
    format!("{:016x}{:016x}", alea(), alea())
}

fn jours_civils(jours: i64) -> (i64, u32, u32, u32) {
    // algorithme de Howard Hinnant : jours depuis 1970 -> (annee, mois, jour, jour de semaine 0 = dimanche)
    let z = jours + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let annee = if m <= 2 { y + 1 } else { y };
    let sem = ((jours + 4).rem_euclid(7)) as u32;
    (annee, m, d, sem)
}

/// Date « a la JavaScript » attendue par le service.
fn date_js() -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (a, m, d, sem) = jours_civils(s.div_euclid(86400));
    let reste = s.rem_euclid(86400);
    const J: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{} {} {:02} {} {:02}:{:02}:{:02} GMT+0000 (Coordinated Universal Time)",
        J[sem as usize],
        M[(m - 1) as usize],
        d,
        a,
        reste / 3600,
        (reste / 60) % 60,
        reste % 60
    )
}

/// « Tue, 15 Nov 1994 08:12:31 GMT » -> secondes Unix.
fn parse_date_http(s: &str) -> Option<f64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 5 {
        return None;
    }
    let jour: i64 = p[1].parse().ok()?;
    let mois = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .iter()
        .position(|m| *m == p[2])? as i64
        + 1;
    let an: i64 = p[3].parse().ok()?;
    let h: Vec<i64> = p[4].split(':').filter_map(|x| x.parse().ok()).collect();
    if h.len() != 3 {
        return None;
    }
    // jours depuis 1970 (Hinnant, sens inverse)
    let y = if mois <= 2 { an - 1 } else { an };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if mois > 2 { mois - 3 } else { mois + 9 }) + 2) / 5 + jour - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let jours = era * 146097 + doe - 719468;
    Some((jours * 86400 + h[0] * 3600 + h[1] * 60 + h[2]) as f64)
}

fn xml_echapper(t: &str) -> String {
    let mut o = String::with_capacity(t.len() + 8);
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            c if (c as u32) <= 8 || (11..=12).contains(&(c as u32)) || (14..=31).contains(&(c as u32)) => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// « fr-FR-DeniseNeural » -> « Microsoft Server Speech Text to Speech Voice (fr-FR, DeniseNeural) ».
pub fn nom_voix_ssml(voix: &str) -> String {
    if voix.starts_with("Microsoft Server") || !voix.ends_with("Neural") {
        return voix.to_string();
    }
    let mut it = voix.splitn(3, '-');
    let (Some(lang), Some(region), Some(nom)) = (it.next(), it.next(), it.next()) else {
        return voix.to_string();
    };
    let (region, nom) = match nom.find('-') {
        Some(i) => (format!("{}-{}", region, &nom[..i]), &nom[i + 1..]),
        None => (region.to_string(), nom),
    };
    format!("Microsoft Server Speech Text to Speech Voice ({lang}-{region}, {nom})")
}

pub fn ssml(texte: &str, voix: &str, debit_pct: i32) -> String {
    format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'><voice name='{}'><prosody pitch='+0Hz' rate='{:+}%' volume='+0%'>{}</prosody></voice></speak>",
        nom_voix_ssml(voix),
        debit_pct,
        xml_echapper(texte)
    )
}

impl EdgeClient {
    pub fn new() -> Self {
        EdgeClient { ws: None, dernier: Instant::now(), decalage: 0.0, tls: None }
    }

    pub fn ouvert(&self) -> bool {
        self.ws.is_some()
    }

    pub fn fermer(&mut self) {
        if let Some(mut ws) = self.ws.take() {
            // fermeture d'une connexion peut-etre deja coupee par le serveur : l'echec est normal
            if let Err(e) = ws.close(None).and_then(|_| ws.flush()) {
                log::debug!("voix en ligne : fermeture : {e}");
            }
        }
    }

    /// Ferme la connexion si elle dort depuis plus de `delai` (economie de memoire).
    pub fn fermer_si_inactif(&mut self, delai: Duration) {
        if self.ws.is_some() && self.dernier.elapsed() > delai {
            self.fermer();
        }
    }

    fn config_tls(&mut self) -> Arc<rustls::ClientConfig> {
        if let Some(c) = &self.tls {
            return c.clone();
        }
        let mut racines = rustls::RootCertStore::empty();
        racines.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions TLS")
            .with_root_certificates(racines)
            .with_no_client_auth();
        let cfg = Arc::new(cfg);
        self.tls = Some(cfg.clone());
        cfg
    }

    fn ouvrir(&mut self) -> Result<(), String> {
        self.fermer();
        let mut derniere = String::new();
        for _ in 0..2 {
            match self.ouvrir_une_fois() {
                Ok(ws) => {
                    self.ws = Some(ws);
                    self.dernier = Instant::now();
                    return Ok(());
                }
                Err((m, date)) => {
                    derniere = m;
                    // 403 : l'horloge du PC est peut-etre decalee -> on recale sur la date du serveur
                    if let Some(serveur) = date.and_then(|d| parse_date_http(&d)) {
                        let local = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                        self.decalage += serveur - (local + self.decalage);
                        log::debug!("edge : horloge recalee de {:.1} s", self.decalage);
                    } else {
                        break;
                    }
                }
            }
        }
        Err(derniere)
    }

    fn ouvrir_une_fois(&mut self) -> Result<Ws, (String, Option<String>)> {
        let e = |m: String| (m, None);
        let url = format!(
            "wss://{HOTE}{CHEMIN}?TrustedClientToken={}&ConnectionId={}&Sec-MS-GEC={}&Sec-MS-GEC-Version=2-{}",
            drm::JETON_CLIENT,
            hex32(),
            drm::jeton(self.decalage),
            VERSION_CHROMIUM
        );
        let mut req = url.as_str().into_client_request().map_err(|x| e(x.to_string()))?;
        let major = VERSION_CHROMIUM.split('.').next().unwrap_or("143");
        let h = req.headers_mut();
        let mut ajouter = |k: &'static str, v: String| {
            if let Ok(v) = HeaderValue::from_str(&v) {
                h.insert(k, v);
            }
        };
        ajouter("Pragma", "no-cache".into());
        ajouter("Cache-Control", "no-cache".into());
        ajouter("Origin", ORIGINE.into());
        ajouter(
            "User-Agent",
            format!(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36 Edg/{major}.0.0.0"
            ),
        );
        ajouter("Accept-Encoding", "gzip, deflate, br, zstd".into());
        ajouter("Accept-Language", "en-US,en;q=0.9".into());
        ajouter("Cookie", format!("muid={};", hex32().to_uppercase()));

        let adresse = (HOTE, 443u16)
            .to_socket_addrs()
            .map_err(|x| e(format!("DNS : {x}")))?
            .collect::<Vec<_>>();
        let mut flux = None;
        let mut derniere = String::from("aucune adresse");
        for a in adresse {
            match TcpStream::connect_timeout(&a, Duration::from_secs(8)) {
                Ok(s) => {
                    flux = Some(s);
                    break;
                }
                Err(x) => derniere = x.to_string(),
            }
        }
        let flux = flux.ok_or_else(|| e(format!("connexion : {derniere}")))?;
        // sans ces reglages la voix en ligne marche quand meme, mais un blocage reseau durerait plus longtemps
        if let Err(e) = flux.set_nodelay(true).and(flux.set_read_timeout(Some(Duration::from_secs(8)))).and(flux.set_write_timeout(Some(Duration::from_secs(8)))) {
            log::warn!("voix en ligne : reglage de la connexion impossible : {e}");
        }
        let connecteur = Connector::Rustls(self.config_tls());
        match tungstenite::client_tls_with_config(req, flux, None, Some(connecteur)) {
            Ok((mut ws, _)) => {
                let cfg = format!("X-Timestamp:{}\r\n{}", date_js(), CONFIG);
                ws.send(Message::text(cfg)).map_err(|x| e(format!("envoi config : {x}")))?;
                Ok(ws)
            }
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(rep))) => {
                let date = rep.headers().get("Date").and_then(|v| v.to_str().ok()).map(String::from);
                Err((format!("HTTP {}", rep.status()), date))
            }
            Err(x) => Err(e(format!("poignee de main : {x}"))),
        }
    }

    /// Prechauffe la connexion (sans rien dire).
    pub fn prechauffer(&mut self) -> Result<(), String> {
        if self.ouvert() && self.dernier.elapsed() < REPOS_MAX {
            return Ok(());
        }
        self.ouvrir()
    }

    /// Synthetise `texte` : appelle `sortie` avec du PCM mono f32 24 kHz des qu'il est decode.
    /// `continuer` est interroge entre deux paquets ; s'il renvoie faux, on abandonne (connexion fermee).
    pub fn synthese(
        &mut self,
        texte: &str,
        voix: &str,
        debit_pct: i32,
        continuer: &dyn Fn() -> bool,
        sortie: &mut dyn FnMut(&[f32]),
    ) -> Result<(), ErreurEdge> {
        let mut donne = false;
        for essai in 0..2 {
            let neuve = essai > 0;
            if neuve || self.ws.is_none() || self.dernier.elapsed() >= REPOS_MAX {
                if let Err(m) = self.ouvrir() {
                    if essai == 1 {
                        return Err(ErreurEdge { message: m, donne });
                    }
                    continue;
                }
            }
            match self.une_synthese(texte, voix, debit_pct, continuer, sortie, &mut donne) {
                Ok(()) => {
                    self.dernier = Instant::now();
                    return Ok(());
                }
                Err(m) => {
                    self.fermer();
                    if donne || essai == 1 || !continuer() {
                        return Err(ErreurEdge { message: m, donne });
                    }
                }
            }
        }
        Err(ErreurEdge { message: "echec".into(), donne })
    }

    fn une_synthese(
        &mut self,
        texte: &str,
        voix: &str,
        debit_pct: i32,
        continuer: &dyn Fn() -> bool,
        sortie: &mut dyn FnMut(&[f32]),
        donne: &mut bool,
    ) -> Result<(), String> {
        let ws = self.ws.as_mut().ok_or("pas de connexion")?;
        let requete = format!(
            "X-RequestId:{}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{}Z\r\nPath:ssml\r\n\r\n{}",
            hex32(),
            date_js(),
            ssml(texte, voix, debit_pct)
        );
        ws.send(Message::text(requete)).map_err(|x| format!("envoi : {x}"))?;

        let mut decodeur = Decodeur::new();
        loop {
            if !continuer() {
                return Err("interrompu".into());
            }
            let m = ws.read().map_err(|x| format!("reception : {x}"))?;
            match m {
                Message::Binary(b) => {
                    if b.len() < 2 {
                        continue;
                    }
                    let taille = u16::from_be_bytes([b[0], b[1]]) as usize;
                    if b.len() > taille + 2 {
                        decodeur.ajouter(&b[taille + 2..], false, &mut |pcm| {
                            *donne = true;
                            sortie(pcm)
                        });
                    }
                }
                Message::Text(t) => {
                    if t.contains("Path:turn.end") {
                        decodeur.ajouter(&[], true, &mut |pcm| {
                            *donne = true;
                            sortie(pcm)
                        });
                        return if *donne { Ok(()) } else { Err("aucun son recu".into()) };
                    }
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(_) => return Err("connexion fermee par le service".into()),
            }
        }
    }
}

/// Decodage MP3 progressif : on garde un peu d'avance (le decodeur a besoin de plusieurs trames pour se caler).
struct Decodeur {
    dec: Decoder,
    tampon: Vec<u8>,
    pcm: Box<[f32; MAX_SAMPLES_PER_FRAME]>,
}

impl Decodeur {
    fn new() -> Self {
        Decodeur { dec: Decoder::new(), tampon: Vec::with_capacity(8192), pcm: Box::new([0.0; MAX_SAMPLES_PER_FRAME]) }
    }

    fn ajouter(&mut self, mp3: &[u8], fin: bool, sortie: &mut dyn FnMut(&[f32])) {
        self.tampon.extend_from_slice(mp3);
        let reserve = if fin { 0 } else { 2304 };
        let mut debut = 0;
        let mut mono: Vec<f32> = Vec::new();
        while self.tampon.len() - debut > reserve {
            let (consomme, res) = self.dec.decode(&self.tampon[debut..], &mut self.pcm[..]);
            if consomme == 0 {
                break;
            }
            debut += consomme;
            if let Ok(info) = res {
                let n = info.samples_produced;
                if n > 0 {
                    if matches!(info.channels, nanomp3_core::Channels::Mono) {
                        mono.extend_from_slice(&self.pcm[..n]);
                    } else {
                        for i in 0..n {
                            mono.push((self.pcm[2 * i] + self.pcm[2 * i + 1]) * 0.5);
                        }
                    }
                }
            }
        }
        self.tampon.drain(..debut);
        if !mono.is_empty() {
            sortie(&mono);
        }
    }
}
