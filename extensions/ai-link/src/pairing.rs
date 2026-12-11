//! One-time SPAKE2 exchange. The host/port are taken exclusively from user input.
use crate::Config;
use ring::{aead, hmac};
use serde::Deserialize;
use serde_json::{json, Value};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};

const MAX: usize = 8192;
const TIMEOUT: Duration = Duration::from_secs(5);
const PROOF: &[u8] = b"7paws/client-proof/v1";
const PROFILE_KEY: &[u8] = b"7paws/profile-key/v1";
const AAD: &[u8] = b"7paws/profile/v1";
type Result<T> = std::result::Result<T, &'static str>;

pub fn address(input: &str) -> Result<SocketAddrV4> {
    let (ip, port) = input
        .trim()
        .split_once(':')
        .unwrap_or((input.trim(), "17654"));
    let ip = ip.parse::<Ipv4Addr>().map_err(|_| "address")?;
    if !(ip.is_private() || ip == Ipv4Addr::LOCALHOST)
        || port.is_empty()
        || !port.bytes().all(|c| c.is_ascii_digit())
    {
        return Err("address");
    }
    let port = port.parse::<u16>().map_err(|_| "address")?;
    if !(1..=65534).contains(&port) {
        return Err("address");
    }
    Ok(SocketAddrV4::new(ip, port))
}

pub fn normalize_code(input: &str) -> Result<String> {
    let code: String = input.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if code.len() != 8 || !code.bytes().all(|c| c.is_ascii_digit()) {
        return Err("code");
    }
    Ok(code)
}

fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for b in data {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}
fn unhex(field: &Value) -> Result<Vec<u8>> {
    let text = field.as_str().ok_or("protocol")?;
    if text.len() % 2 != 0
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("protocol");
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "protocol"))
        .collect()
}

fn exchange(io: &mut BufReader<TcpStream>, request: Value) -> Result<Value> {
    let deadline = Instant::now() + TIMEOUT;
    let socket = io.get_mut();
    let mut out = serde_json::to_vec(&request).map_err(|_| "protocol")?;
    out.push(b'\n');
    socket.write_all(&out).map_err(|_| "offline")?;
    let mut line = Vec::with_capacity(256);
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or("offline")?;
        io.get_ref()
            .set_read_timeout(Some(left))
            .map_err(|_| "offline")?;
        let chunk = io.fill_buf().map_err(|_| "offline")?;
        if chunk.is_empty() {
            return Err("offline");
        }
        let newline = chunk.iter().position(|b| *b == b'\n');
        let n = newline.map_or(chunk.len(), |i| i + 1);
        if line.len() + n > MAX {
            return Err("protocol");
        }
        line.extend_from_slice(&chunk[..n]);
        io.consume(n);
        if newline.is_some() {
            break;
        }
    }
    let frame: Value = serde_json::from_slice(&line).map_err(|_| "protocol")?;
    if let Some(error) = frame.get("error") {
        return Err(match error.as_str() {
            Some("invalid") => "wrong_code",
            Some("expired") => "expired",
            Some("locked") => "locked",
            Some("unavailable") => "unavailable",
            Some("used") => "used",
            _ => "protocol",
        });
    }
    Ok(frame)
}

#[derive(Deserialize)]
struct Credentials {
    v: u8,
    device_id: String,
    token: String,
    ca_pem: Option<String>,
}

fn decrypt(key: &hmac::Key, frame: &Value) -> Result<Credentials> {
    let nonce: [u8; 12] = unhex(&frame["nonce"])?.try_into().map_err(|_| "protocol")?;
    let mut ciphertext = unhex(&frame["sealed"])?;
    let derived = hmac::sign(key, PROFILE_KEY);
    let key = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, derived.as_ref())
        .map_err(|_| "protocol")?;
    let plain = aead::LessSafeKey::new(key)
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(AAD),
            &mut ciphertext,
        )
        .map_err(|_| "wrong_code")?;
    let reply = serde_json::from_slice::<Credentials>(plain).map_err(|_| "protocol")?;
    if reply.v != 1 {
        return Err("protocol");
    }
    Ok(reply)
}

pub fn pair(input: &str, code: &str) -> Result<Config> {
    let target = address(input)?;
    let code = normalize_code(code)?;
    let endpoint = SocketAddrV4::new(*target.ip(), target.port() + 1);
    let stream = TcpStream::connect_timeout(&endpoint.into(), TIMEOUT).map_err(|_| "offline")?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .map_err(|_| "offline")?;
    let mut io = BufReader::new(stream);
    let (client, a) = Spake2::<Ed25519Group>::start_a(
        &Password::new(code.as_bytes()),
        &Identity::new(b"7paws-client-v1"),
        &Identity::new(b"7paws-hub-v1"),
    );
    let challenge = exchange(&mut io, json!({"v":1,"a":hex(&a)}))?;
    let b = unhex(&challenge["b"])?;
    if challenge["v"] != 1 || b.len() != 33 || b[0] != b'B' {
        return Err("protocol");
    }
    let shared = client.finish(&b).map_err(|_| "protocol")?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, &shared);
    let response = exchange(
        &mut io,
        json!({"proof":hex(hmac::sign(&key,PROOF).as_ref())}),
    )?;
    let c = decrypt(&key, &response)?;
    let config = Config {
        format_version: 1,
        enabled: true,
        address: target.to_string(),
        device_id: c.device_id,
        token: c.token,
        ca_pem: c.ca_pem,
    };
    config.endpoint()?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_is_exactly_eight_ascii_digits_and_preserves_leading_zeros() {
        assert_eq!(normalize_code("00 12-3456").unwrap(), "00123456");
        for invalid in [
            "0012345",
            "001234567",
            "a1234567",
            "１２３４５６７８",
            "0012\t3456",
        ] {
            assert_eq!(normalize_code(invalid).err(), Some("code"));
        }
    }
    #[test]
    fn checked_hex_and_authenticated_payload() {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &[3; 32]);
        let k = hmac::sign(&key, PROFILE_KEY);
        let enc = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::CHACHA20_POLY1305, k.as_ref()).unwrap(),
        );
        let nonce = [7; 12];
        let mut buf = serde_json::to_vec(
            &json!({"v":1,"device_id":"desk","token":"x".repeat(32),"ca_pem":null}),
        )
        .unwrap();
        enc.seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(AAD),
            &mut buf,
        )
        .unwrap();
        let mut frame = json!({"nonce":hex(&nonce),"sealed":hex(&buf)});
        assert_eq!(decrypt(&key, &frame).unwrap().device_id, "desk");
        buf[0] ^= 1;
        frame["sealed"] = hex(&buf).into();
        assert_eq!(decrypt(&key, &frame).err(), Some("wrong_code"));
        frame["nonce"] = "bad".into();
        assert_eq!(decrypt(&key, &frame).err(), Some("protocol"));
        for invalid in ["AE", "ab3", "not hex", "🙂"] {
            assert!(unhex(&json!(invalid)).is_err());
        }
    }
}
