//! RTP-MIDI and OSC as input for the browser's control mappings («Learn»).
//!
//! Both receivers are off by default (`RTPMIDI_ENABLED`, `OSC_ENABLED`). The server only parses
//! what arrives and relays it to the open web pages as a `control` message over the WebSocket;
//! the pages turn it into API calls with the mappings of their own browser, exactly like Web MIDI
//! and the keyboard. Nothing here touches the audio thread or the session.
//!
//! - **RTP-MIDI** (RFC 6295) with the AppleMIDI session protocol: a control port `N` and a data
//!   port `N + 1`. A peer (macOS Network MIDI, rtpMIDI on Windows, rtpmidid on Linux) connects to
//!   the host and port; the player answers `IN`, `CK` and `BY` and reads note, controller and
//!   pitch-bend messages. System exclusive, realtime and the recovery journal are ignored.
//!   Bonjour announcement is not done: add the player by address.
//! - **OSC 1.0** messages and bundles over UDP: the address and the first numeric argument
//!   (`i`, `f`, `h`, `d`, `T` = 1, `F` = 0); no argument means a trigger.
//!
//! Both are unauthenticated control inputs: expose them on the control network only.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::net::UdpSocket;

/// Most peers that may have an RTP-MIDI session at the same time.
const MAX_PEERS: usize = 16;
/// A peer that was silent this long loses its session (peers send `CK` every 10 s or so).
const PEER_IDLE: Duration = Duration::from_secs(120);
/// Events per second that are passed on (a fader sweep is far below this).
const EVENTS_PER_SECOND: f64 = 2000.0;
const BURST: f64 = 400.0;
const MAX_OSC_ADDRESS: usize = 200;

// ---- the hub ------------------------------------------------------------------------

/// Where the events go to, and which inputs are listening (for the Controls dialog).
pub struct ControlHub {
    /// Messages for the WebSocket clients (already JSON, type `control`).
    pub tx: tokio::sync::broadcast::Sender<String>,
    ports: Mutex<(Option<u16>, Option<u16>)>,
}

impl Default for ControlHub {
    fn default() -> Self {
        Self {
            tx: tokio::sync::broadcast::channel(256).0,
            ports: Mutex::new((None, None)),
        }
    }
}

impl ControlHub {
    /// A MIDI message (status, data 1, data 2) from the peer `device`.
    pub fn midi(&self, device: &str, m: [u8; 3]) {
        if self.tx.receiver_count() == 0 {
            return;
        }
        let msg = json!({ "type": "control", "source": "rtpmidi", "device": device,
            "status": m[0], "data1": m[1], "data2": m[2] });
        let _ = self.tx.send(msg.to_string());
    }

    /// An OSC message; `value` is `None` for a message without a number (a trigger).
    pub fn osc(&self, address: &str, value: Option<f64>) {
        if self.tx.receiver_count() == 0 {
            return;
        }
        let msg = json!({ "type": "control", "source": "osc", "device": "OSC",
            "address": address, "value": value });
        let _ = self.tx.send(msg.to_string());
    }

    fn set_port(&self, rtpmidi: Option<Option<u16>>, osc: Option<Option<u16>>) {
        let mut p = self.ports.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = rtpmidi {
            p.0 = r;
        }
        if let Some(o) = osc {
            p.1 = o;
        }
    }

    /// `{rtpmidi: port | null, osc: port | null}` for the state.
    pub fn info(&self) -> Value {
        let p = self.ports.lock().unwrap_or_else(|e| e.into_inner());
        json!({ "rtpmidi": p.0, "osc": p.1 })
    }
}

/// A token bucket: at most `EVENTS_PER_SECOND` events, bursts up to `BURST`.
pub struct Limiter {
    tokens: f64,
    last: Instant,
}

impl Limiter {
    pub fn new(now: Instant) -> Self {
        Self {
            tokens: BURST,
            last: now,
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * EVENTS_PER_SECOND).min(BURST);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

// ---- OSC ----------------------------------------------------------------------------

/// One OSC message: the address and the first numeric argument.
#[derive(Debug, Clone, PartialEq)]
pub struct OscMsg {
    pub address: String,
    pub value: Option<f64>,
}

/// A NUL-terminated string padded to 4 bytes; moves `pos` behind the padding.
fn pstr<'a>(data: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let rest = data.get(*pos..)?;
    let nul = rest.iter().position(|b| *b == 0)?;
    let s = &rest[..nul];
    *pos = (*pos + nul + 1)
        .div_ceil(4)
        .saturating_mul(4)
        .min(data.len());
    Some(s)
}

fn take<const N: usize>(data: &[u8], pos: &mut usize) -> Option<[u8; N]> {
    let b: [u8; N] = data.get(*pos..*pos + N)?.try_into().ok()?;
    *pos += N;
    Some(b)
}

fn osc_message(data: &[u8]) -> Option<OscMsg> {
    let mut pos = 0;
    let address = std::str::from_utf8(pstr(data, &mut pos)?).ok()?;
    if !address.starts_with('/') || address.len() > MAX_OSC_ADDRESS {
        return None;
    }
    let mut value = None;
    // Very old senders leave the type tags out: then there are no arguments we can read.
    if data.get(pos) == Some(&b',') {
        let tags = pstr(data, &mut pos).unwrap_or(&[]);
        for tag in tags.iter().skip(1) {
            let mut num = |v: Option<f64>| {
                if value.is_none() {
                    value = v.filter(|x| x.is_finite());
                }
            };
            match tag {
                b'i' => match take::<4>(data, &mut pos) {
                    Some(b) => num(Some(f64::from(i32::from_be_bytes(b)))),
                    None => break,
                },
                b'f' => match take::<4>(data, &mut pos) {
                    Some(b) => num(Some(f64::from(f32::from_be_bytes(b)))),
                    None => break,
                },
                b'h' => match take::<8>(data, &mut pos) {
                    Some(b) => num(Some(i64::from_be_bytes(b) as f64)),
                    None => break,
                },
                b'd' => match take::<8>(data, &mut pos) {
                    Some(b) => num(Some(f64::from_be_bytes(b))),
                    None => break,
                },
                b'T' => num(Some(1.0)),
                b'F' => num(Some(0.0)),
                b'N' | b'I' => {}
                b's' | b'S' => {
                    if pstr(data, &mut pos).is_none() {
                        break;
                    }
                }
                b'c' | b'r' | b'm' => {
                    if take::<4>(data, &mut pos).is_none() {
                        break;
                    }
                }
                b't' => {
                    if take::<8>(data, &mut pos).is_none() {
                        break;
                    }
                }
                b'b' => {
                    let Some(n) = take::<4>(data, &mut pos).map(u32::from_be_bytes) else {
                        break;
                    };
                    pos = (pos.saturating_add(n as usize))
                        .div_ceil(4)
                        .saturating_mul(4);
                    if pos > data.len() {
                        break;
                    }
                }
                _ => break,
            }
        }
    }
    Some(OscMsg {
        address: address.to_string(),
        value,
    })
}

/// All messages of a datagram (a message or a bundle, bundles may nest a few levels).
/// `None`: not OSC.
pub fn parse_osc(data: &[u8]) -> Option<Vec<OscMsg>> {
    fn walk(data: &[u8], depth: u8, out: &mut Vec<OscMsg>) -> bool {
        if data.starts_with(b"#bundle\0") {
            if depth >= 4 || data.len() < 16 {
                return false;
            }
            let mut pos = 16;
            while pos < data.len() {
                let Some(size) = take::<4>(data, &mut pos).map(u32::from_be_bytes) else {
                    return false;
                };
                let end = pos.saturating_add(size as usize);
                let Some(element) = data.get(pos..end).filter(|e| !e.is_empty()) else {
                    return false;
                };
                if !walk(element, depth + 1, out) {
                    return false;
                }
                pos = end;
            }
            true
        } else {
            match osc_message(data) {
                Some(m) => {
                    out.push(m);
                    true
                }
                None => false,
            }
        }
    }
    let mut out = Vec::new();
    (walk(data, 0, &mut out) && !out.is_empty()).then_some(out)
}

// ---- RTP-MIDI -----------------------------------------------------------------------

/// The MIDI messages of one RTP-MIDI packet that the controls can use (note off and on,
/// controller, pitch bend). `running` is the running status of the session.
pub fn parse_rtp_midi(pkt: &[u8], running: &mut u8) -> Vec<[u8; 3]> {
    let mut out = Vec::new();
    if pkt.len() < 13 || pkt[0] >> 6 != 2 {
        return out;
    }
    let mut at = 12 + 4 * usize::from(pkt[0] & 0x0f);
    if pkt[0] & 0x10 != 0 {
        // header extension: 16 bits profile, 16 bits length in words
        let Some(w) = pkt.get(at + 2..at + 4) else {
            return out;
        };
        at += 4 + 4 * usize::from(u16::from_be_bytes([w[0], w[1]]));
    }
    let Some(&head) = pkt.get(at) else {
        return out;
    };
    at += 1;
    let long = head & 0x80 != 0;
    let len = if long {
        let Some(&low) = pkt.get(at) else {
            return out;
        };
        at += 1;
        (usize::from(head & 0x0f) << 8) | usize::from(low)
    } else {
        usize::from(head & 0x0f)
    };
    let Some(list) = pkt.get(at..at + len) else {
        return out;
    };
    let z = head & 0x20 != 0;
    let mut i = 0;
    let mut first = true;
    while i < list.len() {
        // delta time: 1 to 4 bytes; the first command has none unless Z is set
        if !first || z {
            let mut n = 0;
            while i < list.len() && n < 4 {
                let more = list[i] & 0x80 != 0;
                i += 1;
                n += 1;
                if !more {
                    break;
                }
            }
        }
        first = false;
        let Some(&b) = list.get(i) else {
            break;
        };
        let status = if b >= 0x80 {
            i += 1;
            b
        } else if *running >= 0x80 {
            *running
        } else {
            break;
        };
        match status {
            0xf0 => {
                // system exclusive: skip to its end
                while i < list.len() && list[i] != 0xf7 && list[i] != 0xf0 {
                    i += 1;
                }
                i += 1;
                *running = 0;
            }
            0xf1 | 0xf3 => {
                i += 1;
                *running = 0;
            }
            0xf2 => {
                i += 2;
                *running = 0;
            }
            0xf4..=0xf7 => *running = 0,
            0xf8..=0xff => {}
            _ => {
                let n = if matches!(status & 0xf0, 0xc0 | 0xd0) {
                    1
                } else {
                    2
                };
                let Some(d) = list.get(i..i + n).filter(|d| d.iter().all(|x| *x < 0x80)) else {
                    break;
                };
                i += n;
                *running = status;
                if matches!(status & 0xf0, 0x80 | 0x90 | 0xb0 | 0xe0) {
                    out.push([status, d[0], d[1]]);
                }
            }
        }
    }
    out
}

/// A packet of the AppleMIDI session protocol.
#[derive(Debug, PartialEq)]
pub enum Apple {
    Invite { token: u32, ssrc: u32, name: String },
    Clock { ssrc: u32, count: u8, ts: [u64; 3] },
    Bye { ssrc: u32 },
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

pub fn parse_apple(d: &[u8]) -> Option<Apple> {
    if d.len() < 4 || d[0] != 0xff || d[1] != 0xff {
        return None;
    }
    match &d[2..4] {
        b"IN" => {
            if be32(d, 4)? != 2 {
                return None;
            }
            let name = d.get(16..).unwrap_or(&[]);
            let name = name.split(|b| *b == 0).next().unwrap_or(&[]);
            Some(Apple::Invite {
                token: be32(d, 8)?,
                ssrc: be32(d, 12)?,
                name: String::from_utf8_lossy(name).chars().take(40).collect(),
            })
        }
        b"CK" => {
            let ts = |at: usize| Some(u64::from_be_bytes(d.get(at..at + 8)?.try_into().ok()?));
            Some(Apple::Clock {
                ssrc: be32(d, 4)?,
                count: *d.get(8)?,
                ts: [ts(12)?, ts(20)?, ts(28)?],
            })
        }
        b"BY" => Some(Apple::Bye { ssrc: be32(d, 12)? }),
        _ => None,
    }
}

/// `OK` answer to an invitation.
pub fn apple_ok(token: u32, our_ssrc: u32, name: &str) -> Vec<u8> {
    let mut p = vec![0xff, 0xff, b'O', b'K', 0, 0, 0, 2];
    p.extend_from_slice(&token.to_be_bytes());
    p.extend_from_slice(&our_ssrc.to_be_bytes());
    p.extend_from_slice(name.as_bytes());
    p.push(0);
    p
}

/// Answer to the first clock packet (count 0): count 1 with our time in 100 µs units.
pub fn apple_ck1(our_ssrc: u32, ts1: u64, now: u64) -> Vec<u8> {
    let mut p = vec![0xff, 0xff, b'C', b'K'];
    p.extend_from_slice(&our_ssrc.to_be_bytes());
    p.extend_from_slice(&[1, 0, 0, 0]);
    p.extend_from_slice(&ts1.to_be_bytes());
    p.extend_from_slice(&now.to_be_bytes());
    p.extend_from_slice(&0u64.to_be_bytes());
    p
}

struct Peer {
    ip: IpAddr,
    name: String,
    last: Instant,
    running: u8,
}

/// The peers that have an RTP-MIDI session with us (by their SSRC).
#[derive(Default)]
pub struct Sessions {
    peers: HashMap<u32, Peer>,
}

impl Sessions {
    fn prune(&mut self, now: Instant) {
        self.peers
            .retain(|_, p| now.saturating_duration_since(p.last) < PEER_IDLE);
    }

    /// An invitation: `false` when there is no room.
    pub fn join(&mut self, ssrc: u32, ip: IpAddr, name: &str, now: Instant) -> bool {
        self.prune(now);
        if !self.peers.contains_key(&ssrc) && self.peers.len() >= MAX_PEERS {
            return false;
        }
        let keep = self.peers.get(&ssrc).filter(|p| p.ip == ip);
        let running = keep.map_or(0, |p| p.running);
        self.peers.insert(
            ssrc,
            Peer {
                ip,
                name: name.to_string(),
                last: now,
                running,
            },
        );
        true
    }

    pub fn leave(&mut self, ssrc: u32, ip: IpAddr) {
        if self.peers.get(&ssrc).is_some_and(|p| p.ip == ip) {
            self.peers.remove(&ssrc);
        }
    }

    /// Mark a peer as alive (clock packets); `false` when we do not know it.
    pub fn touch(&mut self, ssrc: u32, ip: IpAddr, now: Instant) -> bool {
        match self.peers.get_mut(&ssrc).filter(|p| p.ip == ip) {
            Some(p) => {
                p.last = now;
                true
            }
            None => false,
        }
    }

    /// The MIDI messages of a data packet from a peer with a session; the device name
    /// is the name the peer gave. Packets of unknown peers are dropped.
    pub fn midi(&mut self, pkt: &[u8], ip: IpAddr, now: Instant) -> Option<(String, Vec<[u8; 3]>)> {
        let ssrc = be32(pkt, 8)?;
        let p = self.peers.get_mut(&ssrc).filter(|p| p.ip == ip)?;
        p.last = now;
        let msgs = parse_rtp_midi(pkt, &mut p.running);
        Some((format!("RTP-MIDI {}", p.name), msgs))
    }
}

// ---- the sockets --------------------------------------------------------------------

fn our_ssrc() -> u32 {
    uuid::Uuid::new_v4().as_u128() as u32
}

/// The control port of RTP-MIDI: invitations and goodbyes.
pub async fn serve_rtp_control(
    sock: UdpSocket,
    sessions: Arc<Mutex<Sessions>>,
    name: String,
    ssrc: u32,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut buf = [0u8; 1500];
    loop {
        let (n, from) = tokio::select! {
            r = sock.recv_from(&mut buf) => match r { Ok(x) => x, Err(_) => continue },
            _ = stop.wait_for(|s| *s) => return,
        };
        match parse_apple(&buf[..n]) {
            Some(Apple::Invite {
                token,
                ssrc: peer,
                name: peer_name,
            }) => {
                let ok = sessions.lock().unwrap_or_else(|e| e.into_inner()).join(
                    peer,
                    from.ip(),
                    &peer_name,
                    Instant::now(),
                );
                if ok {
                    let _ = sock.send_to(&apple_ok(token, ssrc, &name), from).await;
                }
            }
            Some(Apple::Bye { ssrc: peer }) => sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .leave(peer, from.ip()),
            _ => {}
        }
    }
}

/// The data port of RTP-MIDI: invitations, clock and the MIDI itself.
pub async fn serve_rtp_data(
    sock: UdpSocket,
    sessions: Arc<Mutex<Sessions>>,
    hub: Arc<ControlHub>,
    name: String,
    ssrc: u32,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut buf = [0u8; 4096];
    let started = Instant::now();
    let mut limit = Limiter::new(started);
    loop {
        let (n, from) = tokio::select! {
            r = sock.recv_from(&mut buf) => match r { Ok(x) => x, Err(_) => continue },
            _ = stop.wait_for(|s| *s) => return,
        };
        let data = &buf[..n];
        let now = Instant::now();
        if data.starts_with(&[0xff, 0xff]) {
            match parse_apple(data) {
                Some(Apple::Invite {
                    token,
                    ssrc: peer,
                    name: peer_name,
                }) => {
                    let ok = sessions.lock().unwrap_or_else(|e| e.into_inner()).join(
                        peer,
                        from.ip(),
                        &peer_name,
                        now,
                    );
                    if ok {
                        let _ = sock.send_to(&apple_ok(token, ssrc, &name), from).await;
                    }
                }
                Some(Apple::Clock {
                    ssrc: peer,
                    count: 0,
                    ts,
                }) => {
                    let known = sessions.lock().unwrap_or_else(|e| e.into_inner()).touch(
                        peer,
                        from.ip(),
                        now,
                    );
                    if known {
                        let t = now.duration_since(started).as_micros() as u64 / 100;
                        let _ = sock.send_to(&apple_ck1(ssrc, ts[0], t), from).await;
                    }
                }
                Some(Apple::Clock { ssrc: peer, .. }) => {
                    sessions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .touch(peer, from.ip(), now);
                }
                Some(Apple::Bye { ssrc: peer }) => sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .leave(peer, from.ip()),
                None => {}
            }
            continue;
        }
        let got = sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .midi(data, from.ip(), now);
        if let Some((device, msgs)) = got {
            for m in msgs {
                if limit.allow(now) {
                    hub.midi(&device, m);
                }
            }
        }
    }
}

/// The OSC port.
pub async fn serve_osc(
    sock: UdpSocket,
    hub: Arc<ControlHub>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut buf = [0u8; 8192];
    let mut limit = Limiter::new(Instant::now());
    loop {
        let (n, _from) = tokio::select! {
            r = sock.recv_from(&mut buf) => match r { Ok(x) => x, Err(_) => continue },
            _ = stop.wait_for(|s| *s) => return,
        };
        let Some(msgs) = parse_osc(&buf[..n]) else {
            continue;
        };
        let now = Instant::now();
        for m in msgs {
            if limit.allow(now) {
                hub.osc(&m.address, m.value);
            }
        }
    }
}

/// Open the sockets that are switched on and start the receivers. A port that cannot be
/// opened is logged and left out; the player runs on.
pub async fn start(
    hub: Arc<ControlHub>,
    bind: std::net::Ipv4Addr,
    rtpmidi: Option<u16>,
    osc: Option<u16>,
    label: &str,
    stop: tokio::sync::watch::Receiver<bool>,
) {
    if let Some(port) = rtpmidi {
        let ctl = UdpSocket::bind(SocketAddr::from((bind, port))).await;
        let data = match port.checked_add(1) {
            Some(p) => UdpSocket::bind(SocketAddr::from((bind, p))).await,
            None => Err(std::io::Error::other("RTPMIDI_PORT must be below 65535")),
        };
        match (ctl, data) {
            (Ok(ctl), Ok(data)) => {
                let sessions = Arc::new(Mutex::new(Sessions::default()));
                let ssrc = our_ssrc();
                let name: String = label.chars().take(40).collect();
                tokio::spawn(serve_rtp_control(
                    ctl,
                    sessions.clone(),
                    name.clone(),
                    ssrc,
                    stop.clone(),
                ));
                tokio::spawn(serve_rtp_data(
                    data,
                    sessions,
                    hub.clone(),
                    name,
                    ssrc,
                    stop.clone(),
                ));
                hub.set_port(Some(Some(port)), None);
                tracing::info!(
                    port,
                    data_port = port + 1,
                    "RTP-MIDI input listening (unauthenticated: control network only)"
                );
            }
            (a, b) => {
                let e = a.err().or(b.err()).map(|e| e.to_string());
                tracing::error!(
                    "RTP-MIDI input not started (ports {port} and {}): {e:?}",
                    port.saturating_add(1)
                );
            }
        }
    }
    if let Some(port) = osc {
        match UdpSocket::bind(SocketAddr::from((bind, port))).await {
            Ok(sock) => {
                tokio::spawn(serve_osc(sock, hub.clone(), stop));
                hub.set_port(None, Some(Some(port)));
                tracing::info!(
                    port,
                    "OSC input listening (unauthenticated: control network only)"
                );
            }
            Err(e) => tracing::error!("OSC input not started (port {port}): {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn osc(addr: &str, tags: &str, args: &[u8]) -> Vec<u8> {
        let mut v = pad(addr);
        v.extend(pad(tags));
        v.extend_from_slice(args);
        v
    }

    #[test]
    fn osc_message_with_a_float() {
        let m = osc("/cue/1/level", ",f", &0.5f32.to_be_bytes());
        let r = parse_osc(&m).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].address, "/cue/1/level");
        assert_eq!(r[0].value, Some(0.5));
    }

    #[test]
    fn osc_int_true_false_and_no_argument() {
        assert_eq!(
            parse_osc(&osc("/go", ",i", &7i32.to_be_bytes())).unwrap()[0].value,
            Some(7.0)
        );
        assert_eq!(
            parse_osc(&osc("/x", ",T", &[])).unwrap()[0].value,
            Some(1.0)
        );
        assert_eq!(
            parse_osc(&osc("/x", ",F", &[])).unwrap()[0].value,
            Some(0.0)
        );
        assert_eq!(parse_osc(&osc("/x", ",", &[])).unwrap()[0].value, None);
        // no type tag string at all (old senders)
        assert_eq!(parse_osc(&pad("/go")).unwrap()[0].value, None);
    }

    #[test]
    fn osc_first_number_wins_and_strings_are_skipped() {
        let mut args = pad("hello");
        args.extend_from_slice(&3i32.to_be_bytes());
        args.extend_from_slice(&9i32.to_be_bytes());
        let r = parse_osc(&osc("/s", ",sii", &args)).unwrap();
        assert_eq!(r[0].value, Some(3.0));
    }

    #[test]
    fn osc_bundles_nest_and_hold_several_messages() {
        let a = osc("/a", ",i", &1i32.to_be_bytes());
        let b = osc("/b", ",f", &0.25f32.to_be_bytes());
        let mut inner = b"#bundle\0".to_vec();
        inner.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        inner.extend_from_slice(&(b.len() as u32).to_be_bytes());
        inner.extend_from_slice(&b);
        let mut outer = b"#bundle\0".to_vec();
        outer.extend_from_slice(&[0; 8]);
        outer.extend_from_slice(&(a.len() as u32).to_be_bytes());
        outer.extend_from_slice(&a);
        outer.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        outer.extend_from_slice(&inner);
        let r = parse_osc(&outer).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].address, "/a");
        assert_eq!(r[1].address, "/b");
        assert_eq!(r[1].value, Some(0.25));
    }

    #[test]
    fn osc_garbage_is_refused_without_panic() {
        assert!(parse_osc(&[]).is_none());
        assert!(parse_osc(b"hello").is_none());
        assert!(parse_osc(b"no slash\0\0\0\0").is_none());
        assert!(parse_osc(&[0xff; 64]).is_none());
        assert!(parse_osc(b"#bundle\0").is_none());
        // element longer than the packet
        let mut bad = b"#bundle\0".to_vec();
        bad.extend_from_slice(&[0; 8]);
        bad.extend_from_slice(&1000u32.to_be_bytes());
        bad.extend_from_slice(b"/a\0\0");
        assert!(parse_osc(&bad).is_none());
        // truncated argument: the message stays, without a value
        let r = parse_osc(&osc("/t", ",f", &[0, 1])).unwrap();
        assert_eq!(r[0].value, None);
        // NaN is no value
        let r = parse_osc(&osc("/n", ",f", &f32::NAN.to_be_bytes())).unwrap();
        assert_eq!(r[0].value, None);
        // a very long address
        let long = format!("/{}", "a".repeat(300));
        assert!(parse_osc(&osc(&long, ",", &[])).is_none());
        // deep nesting stops
        let mut nested = osc("/a", ",", &[]);
        for _ in 0..10 {
            let mut b = b"#bundle\0".to_vec();
            b.extend_from_slice(&[0; 8]);
            b.extend_from_slice(&(nested.len() as u32).to_be_bytes());
            b.extend_from_slice(&nested);
            nested = b;
        }
        assert!(parse_osc(&nested).is_none());
    }

    fn rtp(ssrc: u32, list: &[u8], flags: u8) -> Vec<u8> {
        let mut p = vec![0x80, 0x61, 0, 1, 0, 0, 0, 0];
        p.extend_from_slice(&ssrc.to_be_bytes());
        p.push(flags | list.len() as u8);
        p.extend_from_slice(list);
        p
    }

    #[test]
    fn rtp_midi_single_commands() {
        let mut run = 0;
        // note on, controller, pitch bend, each with a delta time before all but the first
        let list = [0x90, 60, 100, 0x00, 0xb1, 7, 64, 0x00, 0xe2, 0x00, 0x40];
        let r = parse_rtp_midi(&rtp(1, &list, 0), &mut run);
        assert_eq!(r, vec![[0x90, 60, 100], [0xb1, 7, 64], [0xe2, 0, 0x40]]);
    }

    #[test]
    fn rtp_midi_running_status_and_z_flag() {
        let mut run = 0;
        // Z set: the first command has a delta time; the second uses running status
        let list = [0x00, 0xb0, 7, 10, 0x05, 7, 20];
        let r = parse_rtp_midi(&rtp(1, &list, 0x20), &mut run);
        assert_eq!(r, vec![[0xb0, 7, 10], [0xb0, 7, 20]]);
        assert_eq!(run, 0xb0);
        // the running status carries into the next packet of the session
        let r = parse_rtp_midi(&rtp(1, &[7, 30], 0), &mut run);
        assert_eq!(r, vec![[0xb0, 7, 30]]);
    }

    #[test]
    fn rtp_midi_multi_byte_delta_and_long_header() {
        let mut run = 0;
        let list = [0x90, 1, 1, 0x81, 0x00, 0x80, 2, 0];
        let mut p = vec![0x80, 0x61, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1];
        p.push(0x80); // B: 12-bit length
        p.push(list.len() as u8);
        p.extend_from_slice(&list);
        assert_eq!(
            parse_rtp_midi(&p, &mut run),
            vec![[0x90, 1, 1], [0x80, 2, 0]]
        );
    }

    #[test]
    fn rtp_midi_ignores_sysex_realtime_and_program_change() {
        let mut run = 0;
        let list = [
            0x00, 0xf0, 0x7e, 0x01, 0xf7, // sysex
            0x00, 0xf8, // clock
            0x00, 0xc0, 5, // program change: no event
            0x00, 0x90, 64, 1,
        ];
        let r = parse_rtp_midi(&rtp(1, &list, 0x20), &mut run);
        assert_eq!(r, vec![[0x90, 64, 1]]);
    }

    #[test]
    fn rtp_midi_broken_packets_do_not_panic() {
        let mut run = 0;
        assert!(parse_rtp_midi(&[], &mut run).is_empty());
        assert!(parse_rtp_midi(&[0x80; 5], &mut run).is_empty());
        assert!(parse_rtp_midi(&[0x00; 20], &mut run).is_empty());
        // length longer than the packet
        let mut p = rtp(1, &[0x90, 1, 1], 0);
        p[12] = 0x0f;
        assert!(parse_rtp_midi(&p, &mut run).is_empty());
        // data byte without a status and no running status
        assert!(parse_rtp_midi(&rtp(1, &[0x10, 0x20], 0), &mut run).is_empty());
        // truncated command
        assert!(parse_rtp_midi(&rtp(1, &[0x90, 1], 0), &mut run).is_empty());
        for n in 0..40u8 {
            let junk: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37)).collect();
            let _ = parse_rtp_midi(&junk, &mut run);
            let _ = parse_apple(&junk);
            let _ = parse_osc(&junk);
        }
    }

    fn invite(token: u32, ssrc: u32, name: &str) -> Vec<u8> {
        let mut p = vec![0xff, 0xff, b'I', b'N', 0, 0, 0, 2];
        p.extend_from_slice(&token.to_be_bytes());
        p.extend_from_slice(&ssrc.to_be_bytes());
        p.extend_from_slice(name.as_bytes());
        p.push(0);
        p
    }

    #[test]
    fn applemidi_invitation_clock_and_bye() {
        assert_eq!(
            parse_apple(&invite(5, 9, "MacBook")),
            Some(Apple::Invite {
                token: 5,
                ssrc: 9,
                name: "MacBook".into()
            })
        );
        let ok = apple_ok(5, 77, "aPlay");
        assert_eq!(&ok[..4], &[0xff, 0xff, b'O', b'K']);
        assert_eq!(&ok[8..12], &5u32.to_be_bytes());
        assert_eq!(&ok[12..16], &77u32.to_be_bytes());
        assert_eq!(&ok[16..], b"aPlay\0");

        let mut ck = vec![0xff, 0xff, b'C', b'K'];
        ck.extend_from_slice(&9u32.to_be_bytes());
        ck.extend_from_slice(&[0, 0, 0, 0]);
        ck.extend_from_slice(&1234u64.to_be_bytes());
        ck.extend_from_slice(&0u64.to_be_bytes());
        ck.extend_from_slice(&0u64.to_be_bytes());
        assert_eq!(
            parse_apple(&ck),
            Some(Apple::Clock {
                ssrc: 9,
                count: 0,
                ts: [1234, 0, 0]
            })
        );
        let reply = apple_ck1(77, 1234, 99);
        assert_eq!(reply.len(), 36);
        assert_eq!(reply[8], 1);
        assert_eq!(&reply[12..20], &1234u64.to_be_bytes());
        assert_eq!(&reply[20..28], &99u64.to_be_bytes());

        let mut by = vec![0xff, 0xff, b'B', b'Y', 0, 0, 0, 2];
        by.extend_from_slice(&5u32.to_be_bytes());
        by.extend_from_slice(&9u32.to_be_bytes());
        assert_eq!(parse_apple(&by), Some(Apple::Bye { ssrc: 9 }));

        // protocol version 3 and short packets are not ours
        let mut v3 = invite(1, 2, "x");
        v3[7] = 3;
        assert_eq!(parse_apple(&v3), None);
        assert_eq!(parse_apple(&[0xff, 0xff, b'I']), None);
        assert_eq!(parse_apple(b"hello world"), None);
    }

    #[test]
    fn sessions_accept_midi_only_from_a_joined_peer() {
        let now = Instant::now();
        let ip: IpAddr = "192.0.2.5".parse().unwrap();
        let other: IpAddr = "192.0.2.6".parse().unwrap();
        let mut s = Sessions::default();
        let pkt = rtp(9, &[0x90, 60, 1], 0);
        assert!(s.midi(&pkt, ip, now).is_none());
        assert!(s.join(9, ip, "Mac", now));
        assert!(s.midi(&pkt, other, now).is_none(), "another address");
        let (dev, msgs) = s.midi(&pkt, ip, now).unwrap();
        assert_eq!(dev, "RTP-MIDI Mac");
        assert_eq!(msgs, vec![[0x90, 60, 1]]);
        s.leave(9, other);
        assert!(s.midi(&pkt, ip, now).is_some());
        s.leave(9, ip);
        assert!(s.midi(&pkt, ip, now).is_none());
    }

    #[test]
    fn sessions_are_limited_and_expire() {
        let now = Instant::now();
        let ip: IpAddr = "192.0.2.5".parse().unwrap();
        let mut s = Sessions::default();
        for i in 0..MAX_PEERS as u32 {
            assert!(s.join(i, ip, "p", now));
        }
        assert!(!s.join(1000, ip, "late", now));
        assert!(s.join(3, ip, "again", now), "a known peer may join again");
        assert!(s.join(1000, ip, "late", now + PEER_IDLE + Duration::from_secs(1)));
    }

    #[test]
    fn the_limiter_stops_a_flood_and_recovers() {
        let t0 = Instant::now();
        let mut l = Limiter::new(t0);
        let passed = (0..5000).filter(|_| l.allow(t0)).count();
        assert_eq!(passed, BURST as usize);
        assert!(!l.allow(t0));
        assert!(l.allow(t0 + Duration::from_millis(10)));
    }

    #[tokio::test]
    async fn osc_over_udp_reaches_the_hub() {
        let hub = Arc::new(ControlHub::default());
        let mut rx = hub.tx.subscribe();
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(serve_osc(sock, hub.clone(), stop_rx));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.send_to(b"junk", addr).await.unwrap();
        client
            .send_to(&osc("/player/1/go", ",f", &1.0f32.to_be_bytes()), addr)
            .await
            .unwrap();
        let text = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["type"], "control");
        assert_eq!(v["source"], "osc");
        assert_eq!(v["address"], "/player/1/go");
        assert_eq!(v["value"], 1.0);
        let _ = stop_tx.send(true);
    }

    #[tokio::test]
    async fn rtp_midi_session_and_notes_over_udp() {
        let hub = Arc::new(ControlHub::default());
        let mut rx = hub.tx.subscribe();
        let ctl = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let data = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (ctl_addr, data_addr) = (ctl.local_addr().unwrap(), data.local_addr().unwrap());
        let sessions = Arc::new(Mutex::new(Sessions::default()));
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(serve_rtp_control(
            ctl,
            sessions.clone(),
            "aPlay".into(),
            4242,
            stop_rx.clone(),
        ));
        tokio::spawn(serve_rtp_data(
            data,
            sessions,
            hub,
            "aPlay".into(),
            4242,
            stop_rx,
        ));
        // the peer uses one socket for both, which is enough here (same address)
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buf = [0u8; 256];

        // MIDI before the session is dropped
        peer.send_to(&rtp(77, &[0x90, 1, 1], 0), data_addr)
            .await
            .unwrap();

        peer.send_to(&invite(11, 77, "Laptop"), ctl_addr)
            .await
            .unwrap();
        let (n, _) = tokio::time::timeout(Duration::from_secs(3), peer.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[2..4], b"OK");
        assert_eq!(&buf[12..16], &4242u32.to_be_bytes());
        assert!(n > 16);

        peer.send_to(&invite(12, 77, "Laptop"), data_addr)
            .await
            .unwrap();
        let (_, _) = tokio::time::timeout(Duration::from_secs(3), peer.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[2..4], b"OK");

        // clock sync: the answer has count 1
        let mut ck = vec![0xff, 0xff, b'C', b'K'];
        ck.extend_from_slice(&77u32.to_be_bytes());
        ck.extend_from_slice(&[0, 0, 0, 0]);
        ck.extend_from_slice(&555u64.to_be_bytes());
        ck.extend_from_slice(&[0; 16]);
        peer.send_to(&ck, data_addr).await.unwrap();
        let (n, _) = tokio::time::timeout(Duration::from_secs(3), peer.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 36);
        assert_eq!(&buf[2..4], b"CK");
        assert_eq!(buf[8], 1);

        peer.send_to(&rtp(77, &[0xb0, 7, 100], 0), data_addr)
            .await
            .unwrap();
        let text = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["source"], "rtpmidi");
        assert_eq!(v["device"], "RTP-MIDI Laptop");
        assert_eq!(
            (
                v["status"].as_u64(),
                v["data1"].as_u64(),
                v["data2"].as_u64()
            ),
            (Some(0xb0), Some(7), Some(100))
        );
        // nothing else was relayed: the packet before the session was dropped
        assert!(rx.try_recv().is_err());
        let _ = stop_tx.send(true);
    }
}
