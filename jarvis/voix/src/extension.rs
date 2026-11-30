//! Le WebSocket de l'extension Chrome (GET /extension) : meme protocole que core/pont.py. La connexion est
//! reprise au serveur HTTP apres la poignee de main, puis geree par `tungstenite`. Un seul fil par connexion :
//! il lit (avec un court delai) et envoie ce que `Pont::commande` met dans sa file ; un ping toutes les 20 s
//! empeche Chrome d'endormir l'extension.

use crate::moteur::Moteur;
use crate::{avert, info};
use jarvis_registre::Sortie;
use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{TryRecvError, channel};
use std::time::{Duration, Instant};
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Error, Message, WebSocket};

pub fn servir(mut s: TcpStream, cle: &str, moteur: Arc<Moteur>) {
    let accept = tungstenite::handshake::derive_accept_key(cle.as_bytes());
    let rep = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
    if s.write_all(rep.as_bytes()).is_err() {
        return;
    }
    let _ = s.set_read_timeout(Some(Duration::from_millis(20)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_nodelay(true);
    let config = WebSocketConfig::default().max_message_size(Some(1024 * 1024));
    let mut ws = WebSocket::from_raw_socket(s, Role::Server, Some(config));
    let (tx, rx) = channel();
    let id = moteur.pont.connecter(tx);
    info!("Extension Chrome connectée");
    let mut dernier_ping = Instant::now();
    'vie: loop {
        loop {
            match rx.try_recv() {
                Ok(Sortie::Texte(t)) => {
                    if ws.send(Message::text(t)).is_err() {
                        break 'vie;
                    }
                }
                Ok(Sortie::Fermer) => {
                    let _ = ws.close(None);
                    break 'vie;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'vie,
            }
        }
        if dernier_ping.elapsed() >= Duration::from_secs(20) {
            dernier_ping = Instant::now();
            if ws.send(Message::text("{\"type\":\"ping\"}")).is_err() {
                break;
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                if t.as_str().contains("\"bonjour\"") {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t.as_str()) {
                        if v["type"] == "bonjour" {
                            info!("Extension version {}", v["version"]);
                        }
                    }
                }
                if let Some(evenement) = moteur.pont.recevoir(t.as_str()) {
                    moteur.evenement_extension(evenement); // aucun abonne Rust : le Python de secours
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {} // binaire, ping, pong : ignores (tungstenite repond aux pings)
            Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => break,
            Err(e) => {
                avert!("extension : {e}");
                break;
            }
        }
    }
    moteur.pont.deconnecter(id);
    info!("Extension Chrome déconnectée");
}
