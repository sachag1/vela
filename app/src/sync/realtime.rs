//! Le canal par lequel le service prévient qu'une chose a changé sur le
//! compte : une connexion WebSocket au service Realtime de Supabase, sur le
//! canal privé « vela:<compte> ».
//!
//! Il n'y passe que des signaux (« les onglets de tel appareil ont changé ») :
//! les données sont ensuite relues par les demandes ordinaires. Tout est
//! bloquant, avec une lecture qui rend la main après un cinquième de seconde.

use std::{
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

use serde_json::{json, Value};
use tungstenite::{stream::MaybeTlsStream, Message, WebSocket};

const CONNECT: Duration = Duration::from_secs(10);
const READ: Duration = Duration::from_millis(200);
/// Le service ferme un canal qui ne donne pas signe de vie.
const BEAT_EVERY: Duration = Duration::from_secs(25);
/// Sans rien entendre aussi longtemps (pas même la réponse à nos signes de
/// vie), la connexion est tenue pour morte.
const SILENCE: Duration = Duration::from_secs(70);

pub struct Channel {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    topic: String,
    sent: u64,
    last_beat: Instant,
    last_heard: Instant,
}

impl Channel {
    /// Ouvre la connexion et entre dans le canal du compte. Ne rend la main
    /// qu'une fois l'entrée acceptée par le service.
    pub fn open(service: &str, key: &str, user: &str, token: &str) -> Result<Self, String> {
        // https://… devient wss://…, http://… (les essais) devient ws://….
        let address = format!("ws{}/realtime/v1/websocket?apikey={key}&vsn=1.0.0", service.strip_prefix("http").ok_or("adresse du service")?);
        let rest = address.split_once("://").map_or("", |(_, rest)| rest);
        let host = rest.split(['/', '?']).next().unwrap_or_default();
        let target = if host.contains(':') { host.to_string() } else { format!("{host}:{}", if address.starts_with("wss") { 443 } else { 80 }) };
        let stream = target
            .to_socket_addrs()
            .map_err(|_| "service injoignable".to_string())?
            .find_map(|address| TcpStream::connect_timeout(&address, CONNECT).ok())
            .ok_or("service injoignable")?;
        let _ = stream.set_read_timeout(Some(CONNECT));
        let _ = stream.set_write_timeout(Some(CONNECT));
        let _ = stream.set_nodelay(true);
        let (socket, _) = tungstenite::client_tls(address.as_str(), stream).map_err(|error| format!("canal en direct : {error}"))?;

        let mut channel = Self { socket, topic: format!("realtime:vela:{user}"), sent: 0, last_beat: Instant::now(), last_heard: Instant::now() };
        let join = json!({
            "config": { "broadcast": { "ack": false, "self": false }, "presence": { "key": "" }, "postgres_changes": [], "private": true },
            "access_token": token,
        });
        let topic = channel.topic.clone();
        channel.send(&topic, "phx_join", join)?;
        let started = Instant::now();
        loop {
            if started.elapsed() > CONNECT {
                return Err("canal en direct : pas de réponse".to_string());
            }
            let Some(message) = channel.read()? else { continue };
            if message["event"] == "phx_reply" && message["topic"] == channel.topic.as_str() {
                if message["payload"]["status"] == "ok" {
                    break;
                }
                return Err(format!("canal en direct refusé : {}", reason(&message)));
            }
            channel.check(&message)?;
        }
        channel.set_read_timeout(READ);
        Ok(channel)
    }

    fn set_read_timeout(&mut self, timeout: Duration) {
        let stream = match self.socket.get_mut() {
            MaybeTlsStream::Plain(stream) => Some(&*stream),
            MaybeTlsStream::Rustls(stream) => Some(stream.get_ref()),
            _ => None,
        };
        if let Some(stream) = stream {
            let _ = stream.set_read_timeout(Some(timeout));
        }
    }

    fn send(&mut self, topic: &str, event: &str, payload: Value) -> Result<(), String> {
        self.sent += 1;
        let message = json!({ "topic": topic, "event": event, "payload": payload, "ref": self.sent.to_string() });
        self.socket.send(Message::text(message.to_string())).map_err(|error| format!("canal en direct : {error}"))
    }

    /// Un message, ou rien si la lecture a attendu pour rien.
    fn read(&mut self) -> Result<Option<Value>, String> {
        match self.socket.read() {
            Ok(Message::Text(text)) => {
                self.last_heard = Instant::now();
                Ok(serde_json::from_str(text.as_str()).ok())
            }
            Ok(Message::Close(_)) => Err("canal en direct fermé".to_string()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error)) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(error) => Err(format!("canal en direct : {error}")),
        }
    }

    /// Le service a-t-il fermé le canal ou refusé quelque chose ?
    fn check(&self, message: &Value) -> Result<(), String> {
        if message["topic"] != self.topic.as_str() {
            return Ok(());
        }
        let event = message["event"].as_str().unwrap_or_default();
        let refused = event == "phx_error"
            || event == "phx_close"
            || (event == "system" && message["payload"]["status"] == "error")
            || (event == "phx_reply" && message["payload"]["status"] == "error");
        if refused { Err(format!("canal en direct fermé : {}", reason(message))) } else { Ok(()) }
    }

    /// Ce que le service a annoncé depuis la dernière fois (au plus un
    /// cinquième de seconde d'attente). Une erreur : la connexion est perdue.
    pub fn poll(&mut self) -> Result<Vec<Value>, String> {
        let mut changes = Vec::new();
        while changes.len() < 64 {
            let Some(message) = self.read()? else { break };
            self.check(&message)?;
            if message["event"] == "broadcast" && message["topic"] == self.topic.as_str() && message["payload"]["event"] == "change" {
                changes.push(message["payload"]["payload"].clone());
            }
        }
        if self.last_beat.elapsed() > BEAT_EVERY {
            self.last_beat = Instant::now();
            self.send("phoenix", "heartbeat", json!({}))?;
        }
        if self.last_heard.elapsed() > SILENCE {
            return Err("canal en direct : plus de nouvelles du service".to_string());
        }
        Ok(changes)
    }

    /// Donne au canal le jeton renouvelé : sans lui, le service le ferme
    /// quand l'ancien arrive à sa fin.
    pub fn token(&mut self, token: &str) -> Result<(), String> {
        let topic = self.topic.clone();
        self.send(&topic, "access_token", json!({ "access_token": token }))
    }

    pub fn close(mut self) {
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}

fn reason(message: &Value) -> String {
    let response = &message["payload"]["response"];
    response["reason"]
        .as_str()
        .or(response.as_str())
        .or(message["payload"]["message"].as_str())
        .unwrap_or("sans explication")
        .chars()
        .take(160)
        .collect()
}
