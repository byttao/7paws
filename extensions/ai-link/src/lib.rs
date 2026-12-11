//! Window-system independent, receive-only Hub client.
pub mod queue;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};
use tungstenite::{
    client_tls_with_config, protocol::WebSocketConfig, stream::MaybeTlsStream, Message, WebSocket,
};
use url::{Host, Url};

#[derive(Deserialize, Serialize, PartialEq, Clone)]
pub struct Config {
    pub enabled: bool,
    pub url: String,
    pub device_id: String,
    pub token: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, &'static str> {
        let info = path.symlink_metadata().map_err(|_| "missing")?;
        if !info.is_file() || info.len() > 8192 {
            return Err("invalid");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if info.permissions().mode() & 0o077 != 0 {
                return Err("permissions");
            }
        }
        let bytes = std::fs::read(path).map_err(|_| "invalid")?;
        serde_json::from_slice::<Self>(&bytes).map_err(|_| "invalid")
    }

    pub fn endpoint(&self) -> Result<Url, &'static str> {
        let url = Url::parse(&self.url).map_err(|_| "invalid")?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/v1/events"
            || url.host().is_none()
            || url.port() == Some(0)
            || self.device_id.trim().is_empty()
            || self.device_id.len() > 64
            || !self
                .device_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || !(32..=512).contains(&self.token.len())
            || !self.token.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("invalid");
        }
        match (url.scheme(), url.host()) {
            ("wss", _) => Ok(url),
            ("ws", Some(Host::Ipv4(a))) if a.is_loopback() => Ok(url),
            ("ws", Some(Host::Ipv6(a))) if a.is_loopback() => Ok(url),
            _ => Err("tls_required"),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Codex,
    Dsh,
    Hub,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    WaitingApproval,
    WaitingQuestion,
    Completed,
    Failed,
    Interrupted,
    Resolved,
}

#[derive(Deserialize, Clone)]
pub struct Event {
    pub v: u8,
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub source: Source,
    pub session_id: String,
    pub turn_id: String,
    pub state: State,
    #[serde(default)]
    pub summary: String,
    pub ts: u64,
}

pub fn decode(payload: &str) -> Option<Event> {
    let mut e = serde_json::from_str::<Event>(payload).ok()?;
    if e.v != 1
        || e.kind != "event"
        || e.id.is_empty()
        || [&e.id, &e.session_id, &e.turn_id]
            .iter()
            .any(|s| s.len() > 512)
    {
        return None;
    }
    e.summary = e
        .summary
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(100)
        .collect();
    Some(e)
}

pub struct Connection {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    last_frame: Instant,
    last_ping: Instant,
}

impl Connection {
    pub fn open(config: &Config) -> Result<Self, &'static str> {
        if !config.enabled {
            return Err("disabled");
        }
        let url = config.endpoint()?;
        let host = match url.host().ok_or("invalid")? {
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => ip.to_string(),
            Host::Domain(name) => name.to_string(),
        };
        let mut addresses = (host.as_str(), url.port_or_known_default().ok_or("invalid")?)
            .to_socket_addrs()
            .map_err(|_| "offline")?;
        let tcp = addresses
            .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(4)).ok())
            .ok_or("offline")?;
        let timeout = Some(Duration::from_secs(6));
        tcp.set_read_timeout(timeout).map_err(|_| "offline")?;
        tcp.set_write_timeout(timeout).map_err(|_| "offline")?;
        let control = tcp.try_clone().map_err(|_| "offline")?;
        let limits = WebSocketConfig::default()
            .max_message_size(Some(16384))
            .max_frame_size(Some(16384))
            .read_buffer_size(8192)
            .write_buffer_size(4096);
        // One handshake, no redirects. Only send credentials after TLS and hostname verification.
        let (mut socket, _) = client_tls_with_config(url.as_str(), tcp, Some(limits), None)
            .map_err(|_| "handshake")?;
        let request =
            json!({"v":1,"type":"hello","device_id":config.device_id,"token":config.token});
        socket
            .send(Message::text(request.to_string()))
            .map_err(|_| "offline")?;
        let frame = socket.read().map_err(|_| "auth")?;
        let reply: serde_json::Value =
            serde_json::from_str(frame.to_text().map_err(|_| "auth")?).map_err(|_| "auth")?;
        if reply["v"] != 1 || reply["type"] != "ready" {
            return Err("auth");
        }
        control
            .set_read_timeout(Some(Duration::from_secs(1)))
            .map_err(|_| "offline")?;
        Ok(Self {
            socket,
            last_frame: Instant::now(),
            last_ping: Instant::now(),
        })
    }

    /// A timeout is a chance for the caller to notice configuration changes.
    pub fn next_event(&mut self) -> Result<Option<Event>, &'static str> {
        if self.last_frame.elapsed() > Duration::from_secs(55) {
            return Err("offline");
        }
        if self.last_ping.elapsed() > Duration::from_secs(20) {
            self.socket
                .send(Message::Ping(vec![].into()))
                .map_err(|_| "offline")?;
            self.last_ping = Instant::now();
        }
        match self.socket.read() {
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(_) | Ok(Message::Close(_)) => Err("offline"),
            Ok(frame) => {
                self.last_frame = Instant::now();
                if let Message::Text(t) = frame {
                    Ok(decode(&t))
                } else {
                    Ok(None)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use queue::{Alerts, Change};
    fn e(id: &str, turn: &str, state: State) -> Event {
        Event {
            v: 1,
            kind: "event".into(),
            id: id.into(),
            source: Source::Dsh,
            session_id: "s".into(),
            turn_id: turn.into(),
            state,
            summary: String::new(),
            ts: 1,
        }
    }
    #[test]
    fn strict_endpoint() {
        let mut config = Config {
            enabled: true,
            url: "ws://127.0.0.1:17654/v1/events".into(),
            device_id: "mac.1".into(),
            token: "x".repeat(32),
        };
        assert!(config.endpoint().is_ok());
        for url in [
            "ws://192.168.1.1/v1/events",
            "ws://localhost/v1/events",
            "http://127.0.0.1/v1/events",
            "wss://foo:bar@chat/v1/events",
            "wss://chat/v1/events?secret=bad",
            "wss://localhost/other",
        ] {
            config.url = url.into();
            assert!(config.endpoint().is_err());
        }
        config.url = "wss://chat.local/v1/events".into();
        assert!(config.endpoint().is_ok());
        config.device_id = "other user".into();
        assert!(config.endpoint().is_err());
    }
    #[test]
    fn discard_non_protocol_input() {
        assert!(decode(r#"{"v":1,"type":"command","state":"completed"}"#).is_none());
        let mut frame = json!({"v":1,"type":"event","source":"codex","state":"completed","id":"a","session_id":"s","turn_id":"t","ts":1,"summary":" ok\n   🐈 ","raw":"private"});
        let event = decode(&frame.to_string()).unwrap();
        assert_eq!(event.summary, "ok 🐈");
        assert!(!event.bubble().contains("private"));
        frame["v"] = 2.into();
        assert!(decode(&frame.to_string()).is_none());
    }
    #[test]
    fn hold_wait_for_resolution_and_dedupe() {
        let mut q = Alerts::default();
        let t = Instant::now();
        q.observe(e("1", "a", State::WaitingApproval));
        q.observe(e("2", "b", State::Completed));
        for i in [0, 9] {
            assert!(
                matches!(q.advance(t+Duration::from_secs(i)), Change::Show(event) if event.id=="1")
            );
        }
        q.observe(e("3", "a", State::Resolved));
        assert!(
            matches!(q.advance(t+Duration::from_secs(10)), Change::Show(event) if event.id=="2")
        );
        q.observe(e("2", "b", State::Completed));
        assert!(matches!(
            q.advance(t + Duration::from_secs(20)),
            Change::Hide
        ));
    }
    #[test]
    fn interruptions_cancel_work_and_never_show_success() {
        let mut q = Alerts::default();
        let t = Instant::now();
        q.observe(e("1", "a", State::Working));
        let _ = q.advance(t);
        q.observe(e("2", "a", State::Interrupted));
        assert!(matches!(q.advance(t), Change::Hide));
        q.observe(e("3", "a", State::Failed));
        assert!(matches!(q.advance(t),Change::Show(event) if event.state==State::Failed));
    }
    #[test]
    fn keep_local_and_concurrent_alerts_separate() {
        let mut q = Alerts::default();
        let t = Instant::now();
        q.observe(e("1", "a", State::WaitingQuestion));
        let _ = q.advance(t);
        q.local_reminder(t);
        q.observe(e("2", "b", State::Resolved));
        assert!(matches!(
            q.advance(t + Duration::from_secs(8)),
            Change::None
        ));
        assert!(
            matches!(q.advance(t+Duration::from_secs(11)),Change::Show(event) if event.id=="1")
        );
    }

    #[test]
    fn timing_is_bounded_and_long_alerts_survive_the_old_timer() {
        use crate::queue::BubbleTiming;
        let mut q = Alerts::default();
        let now = Instant::now();
        q.set_timing(BubbleTiming {
            task: 61,
            reminder: 0,
        });
        assert_eq!(q.timing(), BubbleTiming::default());
        for seconds in [3, 8, 12, 30, 60] {
            q.set_timing(BubbleTiming {
                task: seconds,
                reminder: 4,
            });
            q.observe(e(&format!("notify-{seconds}"), "A", State::Completed));
            assert!(matches!(q.advance(now), Change::Show(_)));
            assert!(matches!(
                q.advance(now + Duration::from_secs(seconds - 1)),
                Change::None
            ));
            assert!(matches!(
                q.advance(now + Duration::from_secs(seconds)),
                Change::Hide
            ));
        }
        q.local_reminder(now);
        q.observe(e("pending", "B", State::Failed));
        assert!(matches!(
            q.advance(now + Duration::from_secs(4)),
            Change::None
        ));
        assert!(matches!(
            q.advance(now + Duration::from_secs(5)),
            Change::Show(_)
        ));
        q.observe(e("wait", "C", State::WaitingApproval));
        assert!(matches!(
            q.advance(now + Duration::from_secs(6)),
            Change::Show(_)
        ));
        assert!(
            matches!(q.advance(now + Duration::from_secs(14)), Change::Show(event) if event.id=="wait")
        );
    }
}
