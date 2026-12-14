//! Window-system independent, receive-only Hub client.
pub mod pairing;
pub mod queue;
use rustls::{
    pki_types::{pem::PemObject, CertificateDer},
    ClientConfig, RootCertStore,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};
use tungstenite::{
    client_tls_with_config, protocol::WebSocketConfig, stream::MaybeTlsStream, Connector, Message,
    WebSocket,
};
use url::{Host, Url};
use x509_cert::{
    der::Decode,
    ext::pkix::{BasicConstraints, KeyUsage},
    Certificate,
};

#[derive(Deserialize, Serialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Config {
    format_version: u8,
    pub enabled: bool,
    address: String,
    device_id: String,
    token: String,
    ca_pem: Option<String>,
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
        let config = serde_json::from_slice::<Self>(&bytes).map_err(|_| "invalid")?;
        config.endpoint()?;
        Ok(config)
    }

    fn connector(&self) -> Result<Option<Connector>, &'static str> {
        let Some(pem) = self.ca_pem.as_deref() else {
            return Ok(Some(Connector::Plain));
        };
        let pem = pem.trim();
        if !pem.starts_with("-----BEGIN CERTIFICATE-----")
            || !pem.ends_with("-----END CERTIFICATE-----")
            || pem.matches("-----BEGIN ").count() != 1
            || pem.matches("-----END ").count() != 1
        {
            return Err("ca_invalid");
        }
        let cert = CertificateDer::from_pem_slice(pem.as_bytes()).map_err(|_| "ca_invalid")?;
        // WebPKI checks the leaf and intermediates. A trust anchor itself is
        // normally exempt, so reject expired and non-CA anchors explicitly.
        let ca = Certificate::from_der(cert.as_ref())
            .map_err(|_| "ca_invalid")?
            .tbs_certificate;
        let now = std::time::SystemTime::now();
        if now < ca.validity.not_before.to_system_time()
            || now > ca.validity.not_after.to_system_time()
        {
            return Err("ca_expired");
        }
        if !ca
            .get::<BasicConstraints>()
            .map_err(|_| "ca_invalid")?
            .is_some_and(|(_, bc)| bc.ca)
            || ca
                .get::<KeyUsage>()
                .map_err(|_| "ca_invalid")?
                .is_some_and(|(_, ku)| !ku.key_cert_sign())
        {
            return Err("ca_invalid");
        }
        let mut roots = RootCertStore::empty();
        roots.add(cert).map_err(|_| "ca_invalid")?;
        let tls = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        // Explicit connector: no public roots, no redirect and no native TLS fallback.
        Ok(Some(Connector::Rustls(tls.into())))
    }

    /// Verify the candidate before committing it. Reuse the authenticated
    /// stream for an unchanged address, and return the already-open stream
    /// when switching hosts so there is no second login or token race.
    pub fn pair<T>(
        &self,
        connected: Option<&Config>,
        authenticate: impl FnOnce(&Self) -> Result<T, &'static str>,
        save: impl FnOnce(&[u8]) -> Result<(), &'static str>,
    ) -> Result<Option<T>, &'static str> {
        self.endpoint()?;
        if !self.enabled {
            return Err("disabled");
        }
        let bytes = self.bytes()?;
        if Some(self) == connected {
            return Ok(None);
        }
        let stream = authenticate(self)?;
        save(&bytes)?;
        Ok(Some(stream))
    }

    pub fn bytes(&self) -> Result<Vec<u8>, &'static str> {
        let bytes = serde_json::to_vec(self).map_err(|_| "invalid")?;
        if bytes.len() > 8192 {
            return Err("invalid");
        }
        Ok(bytes)
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn relocated(&self, input: &str) -> Result<Self, &'static str> {
        let target = pairing::address(input)?;
        let mut next = self.clone();
        next.address = target.to_string();
        next.enabled = true;
        next.endpoint()?;
        Ok(next)
    }

    pub fn endpoint(&self) -> Result<Url, &'static str> {
        let target = pairing::address(&self.address)?;
        if self.format_version != 1
            || self.device_id.is_empty()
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
        let scheme = match self.ca_pem.as_deref() {
            Some(ca) if !ca.trim().is_empty() => "wss",
            None if target.ip().is_loopback() => "ws",
            _ => return Err("tls_required"),
        };
        Url::parse(&format!("{scheme}://{target}/v1/events")).map_err(|_| "address")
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
    #[serde(default)]
    pub needs_attention: bool,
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
        let connector = config.connector()?;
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
        let (mut socket, _) = client_tls_with_config(url.as_str(), tcp, Some(limits), connector)
            .map_err(|_| {
                if config.ca_pem.is_some() {
                    "pinned_handshake"
                } else {
                    "handshake"
                }
            })?;
        let request = json!({"v":1,"type":"hello","pair_version":1,"device_id":config.device_id,"token":config.token});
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
            needs_attention: false,
            ts: 1,
        }
    }
    #[test]
    fn strict_endpoint() {
        let mut config = test_connection();
        assert_eq!(
            config.endpoint().unwrap().as_str(),
            "ws://127.0.0.1:17654/v1/events"
        );
        for address in [
            "ws://127.0.0.1:17654/v1/events",
            "127.0.0.2",
            "localhost",
            "192.168.1.2:0",
            "10.1.2.3:65535",
            "172.32.0.1",
            "198.51.100.2",
            "10.1.2.3:80?token=bad",
            "::1",
            "192.168.1.2:",
            "192.168.010.3",
        ] {
            assert!(pairing::address(address).is_err());
        }
        assert_eq!(pairing::address(" 10.1.2.3 ").unwrap().port(), 17654);
        assert_eq!(
            pairing::address("172.31.255.1:65000").unwrap().port(),
            65000
        );
        assert_eq!(config.relocated("10.0.0.1").err(), Some("tls_required"));
        config.ca_pem = Some("mock CA".into());
        let moved = config.relocated("192.168.10.1:18000").unwrap();
        assert_eq!(
            moved.endpoint().unwrap().as_str(),
            "wss://192.168.10.1:18000/v1/events"
        );
        assert!(
            config.token == moved.token
                && config.ca_pem == moved.ca_pem
                && config.device_id == moved.device_id
        );
        config.device_id = "other user".into();
        assert!(config.endpoint().is_err());
    }

    #[test]
    fn connection_state_is_versioned_and_rejects_old_or_remote_unpinned_credentials() {
        let legacy = json!({"enabled":true,"url":"ws://127.0.0.1:17654/v1/events","device_id":"desk","token":"x".repeat(32)});
        assert!(serde_json::from_value::<Config>(legacy).is_err());
        let mut state = test_connection();
        state.format_version = 2;
        assert!(state.endpoint().is_err());
        state.format_version = 1;
        state.address = "192.168.1.3".into();
        assert_eq!(state.endpoint().err(), Some("tls_required"));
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

    #[test]
    fn attention_stacks_survive_disconnect_and_each_card_can_be_acknowledged() {
        let mut q = Alerts::default();
        let now = Instant::now();
        for (id, turn) in [("first", "a"), ("second", "b")] {
            let mut flagged = e(id, turn, State::Completed);
            flagged.needs_attention = true;
            q.observe(flagged);
        }
        assert!(matches!(q.advance(now), Change::ShowAttention(events)
            if events.iter().map(|e| e.id.as_str()).eq(["first", "second"])));
        q.observe(e("ordinary", "c", State::Completed));
        q.observe(e("late-interrupt", "a", State::Interrupted));
        assert!(matches!(q.advance(now + Duration::from_secs(120)), Change::None));
        q.disconnected();
        assert!(q.acknowledge("second"));
        assert!(matches!(q.advance(now), Change::ShowAttention(events)
            if events.len()==1 && events[0].id=="first"));
        assert!(!q.acknowledge("second"));
        assert!(q.acknowledge("first"));
        assert!(matches!(q.advance(now), Change::Hide));
    }

    fn test_connection() -> Config {
        Config {
            enabled: true,
            format_version: 1,
            address: "127.0.0.1:17654".into(),
            device_id: "desk".into(),
            token: "x".repeat(32),
            ca_pem: None,
        }
    }

    #[test]
    fn pin_cannot_downgrade_or_extend_system_roots() {
        let mut cfg = test_connection();
        assert!(matches!(cfg.connector(), Ok(Some(Connector::Plain))));
        for pem in ["", "bad", "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----", "-----BEGIN CERTIFICATE-----\nAQ==\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nAQ==\n-----END CERTIFICATE-----"] {
            cfg.ca_pem = Some(pem.to_string());
            assert!(matches!(cfg.connector(), Err("ca_invalid")));
        }
        cfg.address = "192.168.10.2".into();
        cfg.ca_pem = None;
        assert_eq!(cfg.endpoint().err(), Some("tls_required"));
    }

    #[test]
    fn failed_pairing_never_persists_and_active_connections_do_not_relogin() {
        let current = test_connection();
        let mut next = current.clone();
        next.token = "y".repeat(32);
        let result = next.pair::<()>(
            Some(&current),
            |_| Err("auth"),
            |_| panic!("saved invalid credentials"),
        );
        assert_eq!(result, Err("auth"));
        let same = current.pair::<()>(
            Some(&current),
            |_| panic!("duplicate login"),
            |_| panic!("unnecessary write"),
        );
        assert_eq!(same, Ok(None));
        let stream = next.pair(
            Some(&current),
            |_| Ok(42),
            |bytes| {
                let parsed = serde_json::from_slice::<Config>(bytes).unwrap();
                assert!(parsed == next);
                Ok(())
            },
        );
        assert_eq!(stream, Ok(Some(42)));
    }
}
