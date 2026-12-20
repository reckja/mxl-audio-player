//! Fader Start over NMOS IS-07 or TSL UMD tally (Event & Tally): a player listens to one boolean (or number) event
//! source, for example the fader of an audio mixer channel, and starts, pauses or stops when it
//! opens or closes.
//!
//! The player is the WebSocket client of the IS-07 sender: it subscribes to the source, answers with
//! the health command and reconnects when the connection drops. The state it finds right after a
//! connect is only the starting point; it never starts or stops a player. Plain `ws://` only.
//!
//! With the source `tsl` the player listens on a UDP and TCP port for TSL UMD 3.1 and 5.0 packets and
//! follows one tally lamp of one display. Players may share a port. The first state that arrives
//! is the starting point, like the first IS-07 value.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

/// What happens when the fader opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnOpen {
    /// Continue when paused, else play the standby cue (the standby stays).
    #[default]
    Start,
    /// Continue when paused, else Go (start the standby cue and move on).
    Go,
    None,
}

/// What happens when the fader closes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnClose {
    #[default]
    Stop,
    Pause,
    None,
    /// Cartwall pads only: fade the pad out with its own fade-out time.
    Fade,
}

/// Where the fader state comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// NMOS IS-07 event source (the player is the WebSocket client).
    #[default]
    Is07,
    /// TSL UMD tally packets (the player listens).
    Tsl,
}

/// The Fader Start setting of one player.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FaderCfg {
    #[serde(default)]
    pub enabled: bool,
    /// WebSocket address of the IS-07 sender (`ws://192.0.2.10:3002/x-nmos/events/v1.0/…`).
    #[serde(default)]
    pub url: String,
    /// Id (UUID) of the event source, for example «fader 1 open».
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub on_open: OnOpen,
    #[serde(default)]
    pub on_close: OnClose,
    /// Number events: the fader counts as open above this value.
    #[serde(default)]
    pub threshold: f64,
    #[serde(default)]
    pub source: Source,
    /// TSL: UDP and TCP port to listen on.
    #[serde(default)]
    pub tsl_port: u16,
    /// TSL 5.0 screen (3.1 has none).
    #[serde(default)]
    pub tsl_screen: u16,
    /// TSL: display index (5.0) or address (3.1).
    #[serde(default)]
    pub tsl_index: u16,
    /// TSL: the lamp that means «open»: 0 any, 1 to 4 (3.1: tally 1 to 4; 5.0: 1 right hand, 2 left hand, 3 text).
    #[serde(default)]
    pub tsl_lamp: u8,
    /// TSL 5.0: the colours that count as lit.
    #[serde(default)]
    pub tsl_colour: crate::tsl::Colour,
}

impl FaderCfg {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Checked and tidied (lower-case id, trimmed address); an error says what is wrong.
    pub fn checked(mut self) -> Result<Self, String> {
        self.url = self.url.trim().to_string();
        self.source_id = self.source_id.trim().to_ascii_lowercase();
        if !self.threshold.is_finite() {
            return Err("the threshold must be a number".into());
        }
        if !self.enabled {
            return Ok(self);
        }
        if self.source == Source::Tsl {
            if self.tsl_port == 0 {
                return Err("the TSL port must be 1 to 65535".into());
            }
            if self.tsl_screen == 0xFFFF || self.tsl_index == 0xFFFF {
                return Err("the TSL screen and index are 0 to 65534".into());
            }
            if self.tsl_lamp > 4 {
                return Err("the TSL lamp is 0 (any) or 1 to 4".into());
            }
            return Ok(self);
        }
        let rest = self.url.strip_prefix("ws://").ok_or_else(|| {
            "the address must start with ws:// (wss:// is not supported)".to_string()
        })?;
        if self.url.len() > 300
            || rest.is_empty()
            || rest.starts_with('/')
            || self.url.contains(char::is_whitespace)
        {
            return Err("the address is not valid".into());
        }
        if uuid::Uuid::parse_str(&self.source_id).is_err() {
            return Err("the source id must be a UUID".into());
        }
        Ok(self)
    }
}

impl FaderCfg {
    /// Checked for a cue-list player: a pad-only choice is refused.
    pub fn checked_for_player(self) -> Result<Self, String> {
        if self.on_close == OnClose::Fade {
            return Err(
                "«fade» is for cartwall pads; a player stops, pauses or does nothing".into(),
            );
        }
        self.checked()
    }

    /// Checked for a cartwall pad: «start» or «none» when it opens, «fade», «stop» or «none» when it closes.
    pub fn checked_for_pad(self) -> Result<Self, String> {
        if matches!(self.on_open, OnOpen::Go) {
            return Err("a pad starts or does nothing when the fader opens".into());
        }
        if self.on_close == OnClose::Pause {
            return Err("a pad fades out, stops or keeps playing when the fader closes".into());
        }
        self.checked()
    }

    /// The part that identifies the connection: pads and players with the same source share one.
    pub fn source_key(&self) -> String {
        if self.source == Source::Tsl {
            format!(
                "tsl|{}|{}|{}|{}|{:?}",
                self.tsl_port, self.tsl_screen, self.tsl_index, self.tsl_lamp, self.tsl_colour
            )
        } else {
            format!(
                "is07|{}|{}|{}",
                self.url,
                self.source_id,
                self.threshold.to_bits()
            )
        }
    }
}

/// What the player shows about the connection (`GET /api/v1/fader-start`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FaderStatus {
    pub connected: bool,
    /// The fader as last reported (`None`: nothing received yet).
    pub open: Option<bool>,
    /// Why there is no connection (the last error).
    pub error: Option<String>,
}

/// Kind of an event message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The current state, sent after the subscription: starting point only.
    Reboot,
    /// A change.
    State,
}

/// The events of one WebSocket message for `source_id`: (kind, fader open).
/// IS-07 state and reboot messages (also several in an array) and the older grain form are understood.
pub fn parse_events(text: &str, source_id: &str, threshold: f64) -> Vec<(Kind, bool)> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let list = match v {
        Value::Array(a) => a,
        o => vec![o],
    };
    let open = |x: &Value| match x {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|n| n > threshold),
        _ => None,
    };
    let mut out = Vec::new();
    for m in &list {
        let id = |p: &str| {
            m.pointer(p)
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(source_id))
        };
        match m.get("message_type").and_then(Value::as_str) {
            Some(t @ ("state" | "reboot")) if id("/identity/source_id") => {
                if let Some(b) = m.pointer("/payload/value").and_then(open) {
                    let kind = if t == "reboot" {
                        Kind::Reboot
                    } else {
                        Kind::State
                    };
                    out.push((kind, b));
                }
            }
            _ => {
                // the older grain form: {"grain_type":"event","source_id":…,"grain":{"data":[{"post":true}]}}
                if m.get("grain_type").and_then(Value::as_str) == Some("event") && id("/source_id")
                {
                    for d in m
                        .pointer("/grain/data")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(b) = d.get("post").and_then(open) {
                            out.push((Kind::State, b));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Turns what arrives into the changes to act on: the first value after a connect and every
/// reboot message only set the starting point.
#[derive(Debug, Default)]
pub struct Edge {
    last: Option<bool>,
}

impl Edge {
    pub fn reset(&mut self) {
        self.last = None;
    }

    pub fn last(&self) -> Option<bool> {
        self.last
    }

    /// `Some(open)` when the player must act.
    pub fn feed(&mut self, kind: Kind, open: bool) -> Option<bool> {
        let before = self.last.replace(open);
        match (kind, before) {
            (Kind::State, Some(b)) if b != open => Some(open),
            _ => None,
        }
    }
}

/// Called for every change: player id, its setting, fader open.
pub type Sink = Arc<dyn Fn(&str, &FaderCfg, bool) + Send + Sync>;

type StatusMap = Arc<Mutex<HashMap<String, FaderStatus>>>;
type Ports = Arc<Mutex<HashMap<u16, tokio::sync::broadcast::Sender<crate::tsl::Display>>>>;

/// One connection to a source and the players and pads that follow it.
struct Group {
    members: Members,
    handle: JoinHandle<()>,
}

type Members = Arc<Mutex<Vec<(String, FaderCfg)>>>;

/// The connections of all players and pads with Fader Start. Followers with the same source share
/// one connection; each follower keeps its own on-open and on-close setting.
pub struct FaderHub {
    tasks: Mutex<HashMap<String, Group>>,
    /// Follower id -> key of its connection.
    member_of: Mutex<HashMap<String, String>>,
    status: StatusMap,
    sink: OnceLock<Sink>,
    ports: Ports,
}

impl Default for FaderHub {
    fn default() -> Self {
        Self::new()
    }
}

impl FaderHub {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(HashMap::new()),
            member_of: Mutex::new(HashMap::new()),
            status: Arc::new(Mutex::new(HashMap::new())),
            sink: OnceLock::new(),
            ports: Arc::default(),
        }
    }

    /// Where the changes go (set once, after the application state exists).
    pub fn set_sink(&self, sink: Sink) {
        let _ = self.sink.set(sink);
    }

    /// The status of the connection of every follower (by its id).
    pub fn status(&self) -> HashMap<String, FaderStatus> {
        let st = self.status.lock().unwrap_or_else(|e| e.into_inner());
        self.member_of
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(id, key)| st.get(key).map(|s| (id.clone(), s.clone())))
            .collect()
    }

    /// How many connections are open (one per distinct source).
    pub fn connections(&self) -> usize {
        self.tasks.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Make the connections match the settings: start new ones, end the rest. A follower whose
    /// source did not change keeps its connection. Needs a running tokio runtime.
    pub fn sync(&self, wanted: Vec<(String, FaderCfg)>) {
        let Some(sink) = self.sink.get().cloned() else {
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut groups: HashMap<String, Vec<(String, FaderCfg)>> = HashMap::new();
        let mut member_of = HashMap::new();
        for (id, cfg) in wanted {
            let key = cfg.source_key();
            member_of.insert(id.clone(), key.clone());
            groups.entry(key).or_default().push((id, cfg));
        }
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        tasks.retain(|key, g| {
            let k = groups.contains_key(key);
            if !k {
                g.handle.abort();
            }
            k
        });
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, _| groups.contains_key(key));
        *self.member_of.lock().unwrap_or_else(|e| e.into_inner()) = member_of;
        for (key, members) in groups {
            if let Some(g) = tasks.get(&key) {
                if !g.handle.is_finished() {
                    *g.members.lock().unwrap_or_else(|e| e.into_inner()) = members;
                    continue;
                }
            }
            let cfg = members[0].1.clone();
            let members: Members = Arc::new(Mutex::new(members));
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key.clone(), FaderStatus::default());
            let fan: Sink = {
                let members = members.clone();
                let sink = sink.clone();
                Arc::new(move |_key, _cfg, open| {
                    let list = members.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    for (id, cfg) in &list {
                        sink(id, cfg, open);
                    }
                })
            };
            let handle = if cfg.source == Source::Tsl {
                rt.spawn(run_tsl(
                    key.clone(),
                    cfg,
                    self.status.clone(),
                    fan,
                    self.ports.clone(),
                ))
            } else {
                rt.spawn(run(key.clone(), cfg, self.status.clone(), fan))
            };
            tasks.insert(key, Group { members, handle });
        }
    }
}

/// The IS-07 health command: the sender drops a client that stays silent.
fn health_command() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    serde_json::json!({
        "command": "health",
        "timing": { "creation_timestamp": format!("{}:{}", now.as_secs(), now.subsec_nanos()) }
    })
    .to_string()
}

fn set_status(map: &StatusMap, id: &str, f: impl FnOnce(&mut FaderStatus)) {
    let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
    f(m.entry(id.to_string()).or_default());
}

/// One connection, with reconnects, until the task is aborted.
async fn run(id: String, cfg: FaderCfg, status: StatusMap, sink: Sink) {
    let mut wait = 1u64;
    loop {
        let began = Instant::now();
        let err = session(&id, &cfg, &status, &sink).await.err();
        set_status(&status, &id, |s| {
            s.connected = false;
            s.error = Some(err.unwrap_or_else(|| "connection closed".into()));
        });
        // a connection that lasted starts the backoff again
        wait = if began.elapsed() > Duration::from_secs(30) {
            1
        } else {
            (wait * 2).min(10)
        };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

/// Listens on `port` (UDP and TCP) as long as someone follows it; returns a receiver of the displays.
async fn ensure_port(
    ports: &Ports,
    port: u16,
) -> Result<tokio::sync::broadcast::Receiver<crate::tsl::Display>, String> {
    use tokio::net::{TcpListener, UdpSocket};
    if let Some(tx) = ports.lock().unwrap_or_else(|e| e.into_inner()).get(&port) {
        return Ok(tx.subscribe());
    }
    let udp = UdpSocket::bind(("0.0.0.0", port))
        .await
        .map_err(|e| format!("cannot listen on UDP port {port}: {e}"))?;
    let tcp = TcpListener::bind(("0.0.0.0", port))
        .await
        .map_err(|e| format!("cannot listen on TCP port {port}: {e}"))?;
    let (tx, rx) = tokio::sync::broadcast::channel(256);
    {
        let mut m = ports.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(other) = m.get(&port) {
            return Ok(other.subscribe());
        }
        m.insert(port, tx.clone());
    }
    let ports = ports.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                r = udp.recv_from(&mut buf) => {
                    if let Ok((n, _)) = r {
                        for d in crate::tsl::parse_packet(&buf[..n]) {
                            let _ = tx.send(d);
                        }
                    }
                }
                r = tcp.accept() => {
                    if let Ok((conn, _)) = r {
                        tokio::spawn(tsl_connection(conn, tx.clone()));
                    }
                }
                _ = tick.tick() => {
                    let mut m = ports.lock().unwrap_or_else(|e| e.into_inner());
                    if tx.receiver_count() == 0 {
                        m.remove(&port);
                        return;
                    }
                }
            }
        }
    });
    Ok(rx)
}

async fn tsl_connection(
    mut conn: tokio::net::TcpStream,
    tx: tokio::sync::broadcast::Sender<crate::tsl::Display>,
) {
    use tokio::io::AsyncReadExt;
    let mut dec = crate::tsl::StreamDecoder::default();
    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout(Duration::from_secs(1), conn.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => return,
            Ok(Ok(n)) => {
                for p in dec.feed(&buf[..n]) {
                    for d in crate::tsl::parse_packet(&p) {
                        let _ = tx.send(d);
                    }
                }
            }
            Err(_) => {
                if tx.receiver_count() == 0 {
                    return;
                }
            }
        }
    }
}

/// A player that follows a TSL tally lamp, until the task is aborted.
async fn run_tsl(id: String, cfg: FaderCfg, status: StatusMap, sink: Sink, ports: Ports) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let mut rx = match ensure_port(&ports, cfg.tsl_port).await {
            Ok(rx) => rx,
            Err(e) => {
                set_status(&status, &id, |s| {
                    s.connected = false;
                    s.error = Some(e);
                });
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        set_status(&status, &id, |s| {
            s.connected = true;
            s.error = None;
            s.open = None;
        });
        let mut edge = Edge::default();
        loop {
            match rx.recv().await {
                Ok(d) => {
                    let Some(open) =
                        d.open_for(cfg.tsl_screen, cfg.tsl_index, cfg.tsl_lamp, cfg.tsl_colour)
                    else {
                        continue;
                    };
                    let act = edge.feed(Kind::State, open);
                    set_status(&status, &id, |s| s.open = edge.last());
                    if let Some(open) = act {
                        sink(&id, &cfg, open);
                    }
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    }
}

async fn session(id: &str, cfg: &FaderCfg, status: &StatusMap, sink: &Sink) -> Result<(), String> {
    let (mut ws, _) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(cfg.url.as_str()),
    )
    .await
    .map_err(|_| "no answer from the address".to_string())?
    .map_err(|e| format!("cannot connect: {e}"))?;
    let sub = serde_json::json!({ "command": "subscription", "sources": [cfg.source_id] });
    ws.send(Message::text(sub.to_string()))
        .await
        .map_err(|e| e.to_string())?;
    ws.send(Message::text(health_command()))
        .await
        .map_err(|e| e.to_string())?;
    set_status(status, id, |s| {
        s.connected = true;
        s.error = None;
        s.open = None;
    });
    let mut edge = Edge::default();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.tick().await;
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if heard.elapsed() > Duration::from_secs(15) {
                    return Err("the sender does not answer".into());
                }
                ws.send(Message::text(health_command())).await.map_err(|e| e.to_string())?;
            }
            msg = ws.next() => {
                let msg = match msg {
                    None => return Err("connection closed".into()),
                    Some(Err(e)) => return Err(e.to_string()),
                    Some(Ok(m)) => m,
                };
                heard = Instant::now();
                match msg {
                    Message::Text(t) => {
                        for (kind, open) in parse_events(t.as_str(), &cfg.source_id, cfg.threshold) {
                            let act = edge.feed(kind, open);
                            set_status(status, id, |s| s.open = edge.last());
                            if let Some(open) = act {
                                sink(id, cfg, open);
                            }
                        }
                    }
                    Message::Ping(p) => ws.send(Message::Pong(p)).await.map_err(|e| e.to_string())?,
                    Message::Close(_) => return Err("connection closed".into()),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0f6b2f0a-6c3c-4f5e-8f55-1f6a1b2c3d4e";

    fn state(kind: &str, id: &str, value: Value) -> String {
        serde_json::json!({
            "message_type": kind, "event_type": "boolean",
            "identity": { "source_id": id, "flow_id": "ffffffff-6c3c-4f5e-8f55-1f6a1b2c3d4e" },
            "timing": { "creation_timestamp": "1:0" },
            "payload": { "value": value }
        })
        .to_string()
    }

    #[test]
    fn state_and_reboot_messages_of_the_source_are_read() {
        assert_eq!(
            parse_events(&state("state", ID, true.into()), ID, 0.0),
            [(Kind::State, true)]
        );
        assert_eq!(
            parse_events(&state("reboot", ID, false.into()), ID, 0.0),
            [(Kind::Reboot, false)]
        );
        let upper = ID.to_ascii_uppercase();
        assert_eq!(
            parse_events(&state("state", &upper, true.into()), ID, 0.0).len(),
            1
        );
        assert!(parse_events(&state("state", "other", true.into()), ID, 0.0).is_empty());
        assert!(parse_events(&state("health", ID, true.into()), ID, 0.0).is_empty());
        assert!(parse_events("no json", ID, 0.0).is_empty());
        assert!(parse_events(&state("state", ID, "text".into()), ID, 0.0).is_empty());
    }

    #[test]
    fn number_events_open_above_the_threshold_and_arrays_and_grains_work() {
        assert_eq!(
            parse_events(&state("state", ID, (-20.0).into()), ID, -30.0),
            [(Kind::State, true)]
        );
        assert_eq!(
            parse_events(&state("state", ID, (-60.0).into()), ID, -30.0),
            [(Kind::State, false)]
        );
        let two = format!(
            "[{},{}]",
            state("state", ID, true.into()),
            state("state", ID, false.into())
        );
        assert_eq!(
            parse_events(&two, ID, 0.0),
            [(Kind::State, true), (Kind::State, false)]
        );
        let grain = serde_json::json!({ "grain_type": "event", "source_id": ID,
            "grain": { "type": "urn:x-nmos:event:boolean/v1.0", "data": [{ "path": "", "pre": false, "post": true }] } })
        .to_string();
        assert_eq!(parse_events(&grain, ID, 0.0), [(Kind::State, true)]);
    }

    #[test]
    fn the_first_value_and_reboot_messages_never_act() {
        let mut e = Edge::default();
        assert_eq!(
            e.feed(Kind::State, true),
            None,
            "the first value is the starting point"
        );
        assert_eq!(e.feed(Kind::State, true), None, "no change");
        assert_eq!(e.feed(Kind::State, false), Some(false));
        assert_eq!(
            e.feed(Kind::Reboot, true),
            None,
            "a reboot only sets the point"
        );
        assert_eq!(e.feed(Kind::State, false), Some(false));
        assert_eq!(e.last(), Some(false));
        e.reset();
        assert_eq!(e.feed(Kind::State, true), None);
    }

    #[test]
    fn the_setting_is_checked() {
        let ok = |url: &str, id: &str| {
            FaderCfg {
                enabled: true,
                url: url.into(),
                source_id: id.into(),
                ..Default::default()
            }
            .checked()
        };
        assert!(ok("ws://192.0.2.10:3002/x", ID).is_ok());
        assert_eq!(
            ok(" ws://192.0.2.10:3002/x ", &ID.to_ascii_uppercase())
                .unwrap()
                .source_id,
            ID
        );
        assert!(ok("wss://192.0.2.10/x", ID).is_err());
        assert!(ok("http://192.0.2.10/x", ID).is_err());
        assert!(ok("ws://", ID).is_err());
        assert!(ok("ws://192.0.2.10/x", "not-a-uuid").is_err());
        // switched off: nothing is checked
        assert!(FaderCfg::default().checked().is_ok());
        let bad = FaderCfg {
            threshold: f64::NAN,
            ..Default::default()
        };
        assert!(bad.checked().is_err());
    }

    /// A small IS-07 sender: sends the state after the subscription, then the changes the test gives.
    async fn fake_sender(
        mut changes: tokio::sync::mpsc::UnboundedReceiver<bool>,
        got: Arc<Mutex<Vec<String>>>,
    ) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            loop {
                tokio::select! {
                    m = ws.next() => match m {
                        Some(Ok(Message::Text(t))) => got.lock().unwrap().push(t.as_str().to_string()),
                        _ => break,
                    },
                    c = changes.recv() => match c {
                        Some(v) => ws.send(Message::text(state("state", ID, v.into()))).await.unwrap(),
                        None => break,
                    },
                }
            }
        });
        addr
    }

    #[tokio::test]
    async fn a_player_follows_the_fader_over_a_real_connection() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let got = Arc::new(Mutex::new(Vec::new()));
        let addr = fake_sender(rx, got.clone()).await;
        let seen: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let hub = FaderHub::new();
        let s = seen.clone();
        hub.set_sink(Arc::new(move |id, _cfg, open| {
            s.lock().unwrap().push((id.into(), open))
        }));
        let cfg = FaderCfg {
            enabled: true,
            url: format!("ws://{addr}/x-nmos/events/v1.0/"),
            source_id: ID.into(),
            ..Default::default()
        };
        hub.sync(vec![("p1".into(), cfg.clone())]);
        // the subscription and the health command arrive
        for _ in 0..250 {
            if got.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let first = got.lock().unwrap()[0].clone();
        assert!(
            first.contains("subscription") && first.contains(ID),
            "{first}"
        );
        assert!(got.lock().unwrap()[1].contains("health"));
        // first value: the starting point, no action
        tx.send(false).unwrap();
        for _ in 0..250 {
            if hub
                .status()
                .get("p1")
                .is_some_and(|s| s.open == Some(false))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(seen.lock().unwrap().is_empty());
        assert!(hub.status()["p1"].connected);
        // open and close: two actions
        tx.send(true).unwrap();
        tx.send(false).unwrap();
        for _ in 0..250 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(seen.lock().unwrap().len(), 2, "timeout");
        assert_eq!(
            *seen.lock().unwrap(),
            [("p1".to_string(), true), ("p1".to_string(), false)]
        );
        // the player leaves the list: the connection ends and the status goes
        hub.sync(Vec::new());
        assert!(hub.status().is_empty());
    }

    #[test]
    fn the_tsl_setting_is_checked() {
        let tsl = |f: fn(&mut FaderCfg)| {
            let mut c = FaderCfg {
                enabled: true,
                source: Source::Tsl,
                tsl_port: 20000,
                ..Default::default()
            };
            f(&mut c);
            c.checked()
        };
        assert!(tsl(|_| {}).is_ok(), "no address or source id needed");
        assert!(tsl(|c| c.tsl_port = 0).is_err());
        assert!(tsl(|c| c.tsl_index = 0xFFFF).is_err());
        assert!(tsl(|c| c.tsl_screen = 0xFFFF).is_err());
        assert!(tsl(|c| c.tsl_lamp = 5).is_err());
    }

    #[tokio::test]
    async fn two_players_follow_their_displays_on_one_tsl_port() {
        use tokio::io::AsyncWriteExt;
        let port = {
            let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            s.local_addr().unwrap().port()
        };
        let seen: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
        let hub = FaderHub::new();
        let s = seen.clone();
        hub.set_sink(Arc::new(move |id, _cfg, open| {
            s.lock().unwrap().push((id.into(), open))
        }));
        let cfg = |index: u16| FaderCfg {
            enabled: true,
            source: Source::Tsl,
            tsl_port: port,
            tsl_screen: 1,
            tsl_index: index,
            tsl_lamp: 1,
            ..Default::default()
        };
        hub.sync(vec![("a".into(), cfg(3)), ("b".into(), cfg(4))]);
        let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let to = format!("127.0.0.1:{port}");
        let send = |lamp_a: u8, lamp_b: u8| {
            crate::tsl::build_v50(1, &[(3, lamp_a, 0, 0), (4, lamp_b, 0, 0)])
        };
        // wait until both players listen, then the first packet is only the starting point
        for _ in 0..250 {
            udp.send_to(&send(0, 0), &to).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            let st = hub.status();
            if st.get("a").is_some_and(|s| s.open == Some(false))
                && st.get("b").is_some_and(|s| s.open == Some(false))
            {
                break;
            }
        }
        assert!(
            seen.lock().unwrap().is_empty(),
            "the starting point never acts"
        );
        assert!(hub.status()["a"].connected);
        // fader 3 opens (red), then closes; fader 4 stays
        udp.send_to(&send(1, 0), &to).await.unwrap();
        udp.send_to(&send(0, 0), &to).await.unwrap();
        // fader 4 opens (green) over TCP with a framed 5.0 packet
        for _ in 0..250 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut tcp = tokio::net::TcpStream::connect(&to).await.unwrap();
        tcp.write_all(&crate::tsl::frame_v50(&send(0, 2)))
            .await
            .unwrap();
        for _ in 0..250 {
            if seen.lock().unwrap().len() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            *seen.lock().unwrap(),
            [
                ("a".to_string(), true),
                ("a".to_string(), false),
                ("b".to_string(), true)
            ]
        );
        hub.sync(Vec::new());
        assert!(hub.status().is_empty());
    }

    #[tokio::test]
    async fn followers_with_the_same_source_share_one_connection_and_all_are_told() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let got = Arc::new(Mutex::new(Vec::new()));
        // the fake sender accepts exactly one connection
        let addr = fake_sender(rx, got.clone()).await;
        let seen: Arc<Mutex<Vec<(String, OnClose, bool)>>> = Arc::default();
        let hub = FaderHub::new();
        let s = seen.clone();
        hub.set_sink(Arc::new(move |id, cfg, open| {
            s.lock().unwrap().push((id.into(), cfg.on_close, open))
        }));
        let cfg = |on_close| FaderCfg {
            enabled: true,
            url: format!("ws://{addr}/x"),
            source_id: ID.into(),
            on_close,
            ..Default::default()
        };
        hub.sync(vec![
            ("p1".into(), cfg(OnClose::Stop)),
            ("pad:p2:0:3".into(), cfg(OnClose::Fade)),
        ]);
        assert_eq!(hub.connections(), 1, "one source, one connection");
        for _ in 0..250 {
            let st = hub.status();
            if st.get("p1").is_some_and(|s| s.connected) && st.contains_key("pad:p2:0:3") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(hub.status()["pad:p2:0:3"].connected);
        // the starting point first, then the fader opens
        tx.send(false).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        tx.send(true).unwrap();
        for _ in 0..250 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut got = seen.lock().unwrap().clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            got,
            [
                ("p1".to_string(), OnClose::Stop, true),
                ("pad:p2:0:3".to_string(), OnClose::Fade, true)
            ],
            "each follower gets its own setting"
        );
        // a changed on-close keeps the connection; a different source makes a second one
        hub.sync(vec![
            ("p1".into(), cfg(OnClose::None)),
            ("pad:p2:0:3".into(), cfg(OnClose::Fade)),
        ]);
        assert_eq!(hub.connections(), 1);
        let mut other = cfg(OnClose::Fade);
        other.threshold = -30.0;
        hub.sync(vec![
            ("p1".into(), cfg(OnClose::None)),
            ("pad:p2:0:3".into(), other),
        ]);
        assert_eq!(hub.connections(), 2);
        hub.sync(Vec::new());
        assert_eq!(hub.connections(), 0);
        assert!(hub.status().is_empty());
    }
}
