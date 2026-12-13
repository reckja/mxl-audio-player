//! Fader Start over NMOS IS-07 (Event & Tally): a player listens to one boolean (or number) event
//! source, for example the fader of an audio mixer channel, and starts, pauses or stops when it
//! opens or closes.
//!
//! The player is the WebSocket client of the IS-07 sender: it subscribes to the source, answers with
//! the health command and reconnects when the connection drops. The state it finds right after a
//! connect is only the starting point; it never starts or stops a player. Plain `ws://` only.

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

/// The connections of all players with Fader Start.
pub struct FaderHub {
    tasks: Mutex<HashMap<String, (FaderCfg, JoinHandle<()>)>>,
    status: StatusMap,
    sink: OnceLock<Sink>,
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
            status: Arc::new(Mutex::new(HashMap::new())),
            sink: OnceLock::new(),
        }
    }

    /// Where the changes go (set once, after the application state exists).
    pub fn set_sink(&self, sink: Sink) {
        let _ = self.sink.set(sink);
    }

    pub fn status(&self) -> HashMap<String, FaderStatus> {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Make the connections match the settings: start new ones, restart changed ones, end the rest.
    /// Needs a running tokio runtime.
    pub fn sync(&self, wanted: Vec<(String, FaderCfg)>) {
        let Some(sink) = self.sink.get().cloned() else {
            return;
        };
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        let keep: Vec<&String> = wanted.iter().map(|(id, _)| id).collect();
        tasks.retain(|id, (_, h)| {
            let k = keep.contains(&id);
            if !k {
                h.abort();
            }
            k
        });
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.retain(|id, _| keep.contains(&id));
        drop(status);
        for (id, cfg) in wanted {
            if let Some((old, h)) = tasks.get(&id) {
                if *old == cfg && !h.is_finished() {
                    continue;
                }
                h.abort();
            }
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.clone(), FaderStatus::default());
            let h = rt.spawn(run(
                id.clone(),
                cfg.clone(),
                self.status.clone(),
                sink.clone(),
            ));
            tasks.insert(id, (cfg, h));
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
}
