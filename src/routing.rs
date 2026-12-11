//! Routing display (V9): which receivers are connected to our senders.
//!
//! The rule says the UI reads the registry's Query API (receivers whose
//! `subscription.sender_id` is one of our senders), not the Connection API of other
//! devices. A task polls `GET <query>/x-nmos/query/v1.3/receivers` every few
//! seconds, keeps the receivers that point at one of our senders and publishes the
//! result as the WebSocket message `routing` and as `GET /api/v1/routing`.
//!
//! The HTTP client is a few lines over a TCP stream (HTTP/1.0, plain `http://`):
//! the Query API of an NMOS registry is on the production network and the player
//! has no other use for an HTTP client, so no new dependency.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const QUERY_PATH: &str = "/x-nmos/query/v1.3";
const POLL: Duration = Duration::from_secs(3);
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BODY: usize = 16 * 1024 * 1024;
const MAX_PAGES: usize = 20;

/// A receiver that is connected to one of our senders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Peer {
    pub id: String,
    pub label: String,
}

/// What the UI shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct Snapshot {
    /// A Query API is configured (`NMOS_REGISTRY_ADDRESS` or `NMOS_QUERY_ADDRESS`).
    pub available: bool,
    /// The last poll worked.
    pub ok: bool,
    /// Why the last poll failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Output key to the receivers connected to its sender.
    pub outputs: BTreeMap<String, Vec<Peer>>,
}

#[derive(Default)]
pub struct Routing {
    snap: Mutex<Snapshot>,
}

impl Routing {
    pub fn new(available: bool) -> Self {
        Self {
            snap: Mutex::new(Snapshot {
                available,
                ..Snapshot::default()
            }),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Store a new snapshot; true when it differs from the old one.
    fn set(&self, new: Snapshot) -> bool {
        let mut cur = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        if *cur == new {
            return false;
        }
        *cur = new;
        true
    }
}

/// From the receivers the Query API returned: those whose `subscription.sender_id`
/// is one of `own` (sender id to output key), grouped by output key.
pub fn connected(
    receivers: &[Value],
    own: &HashMap<String, String>,
) -> BTreeMap<String, Vec<Peer>> {
    let mut out: BTreeMap<String, Vec<Peer>> = BTreeMap::new();
    for r in receivers {
        let Some(sender) = r.pointer("/subscription/sender_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(key) = own.get(sender) else { continue };
        let id = r.get("id").and_then(Value::as_str).unwrap_or_default();
        let label = r
            .get("label")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty())
            .unwrap_or(id);
        out.entry(key.clone()).or_default().push(Peer {
            id: id.to_string(),
            label: label.to_string(),
        });
    }
    for peers in out.values_mut() {
        peers.sort_by(|a, b| a.label.cmp(&b.label).then(a.id.cmp(&b.id)));
    }
    out
}

/// `http://host:port` or `http://host:port/...` to `(host:port, path prefix)`.
fn split_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("query address {url:?} is not an http:// URL"))?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if host.is_empty() {
        return Err(format!("query address {url:?} has no host"));
    }
    Ok((host.to_string(), path.trim_end_matches('/').to_string()))
}

/// Decode a chunked body (`Transfer-Encoding: chunked`).
fn dechunk(mut b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let eol = b
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or("bad chunked body")?;
        let size = std::str::from_utf8(&b[..eol])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok())
            .ok_or("bad chunk size")?;
        b = &b[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        if b.len() < size + 2 {
            return Err("chunked body cut off".into());
        }
        out.extend_from_slice(&b[..size]);
        b = &b[size + 2..];
    }
}

/// What one GET returned.
struct Reply {
    body: Vec<u8>,
    /// The `rel="next"` target of a `Link` header, as path and query.
    next: Option<String>,
}

fn parse_reply(raw: &[u8]) -> Result<Reply, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no HTTP header in the answer")?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| "bad HTTP header")?;
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let code: u16 = status
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| format!("bad status line {status:?}"))?;
    if code != 200 {
        return Err(format!("the Query API answered {code}"));
    }
    let mut chunked = false;
    let mut next = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "transfer-encoding" if value.to_ascii_lowercase().contains("chunked") => {
                chunked = true;
            }
            "link" => {
                for part in value.split(',') {
                    if part.contains("rel=\"next\"") {
                        let url = part.split('<').nth(1).and_then(|s| s.split('>').next());
                        next = url.map(|u| {
                            let u = u.trim();
                            match u.strip_prefix("http://") {
                                Some(rest) => rest
                                    .find('/')
                                    .map(|i| rest[i..].to_string())
                                    .unwrap_or_else(|| "/".into()),
                                None => u.to_string(),
                            }
                        });
                    }
                }
            }
            _ => {}
        }
    }
    let body = &raw[split + 4..];
    let body = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Ok(Reply { body, next })
}

async fn get(host: &str, path: &str) -> Result<Reply, String> {
    let io = async {
        let mut stream = tokio::net::TcpStream::connect(host)
            .await
            .map_err(|e| format!("connect {host}: {e}"))?;
        let req =
            format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nAccept: application/json\r\n\r\n");
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| format!("send: {e}"))?;
        let mut raw = Vec::new();
        let mut limited = stream.take(MAX_BODY as u64);
        limited
            .read_to_end(&mut raw)
            .await
            .map_err(|e| format!("read: {e}"))?;
        Ok::<_, String>(raw)
    };
    let raw = tokio::time::timeout(TIMEOUT, io)
        .await
        .map_err(|_| format!("{host}: timeout"))??;
    parse_reply(&raw)
}

/// All receivers of the registry (follows the paging links).
pub async fn fetch_receivers(base: &str) -> Result<Vec<Value>, String> {
    let (host, prefix) = split_url(base)?;
    let mut path = format!("{prefix}{QUERY_PATH}/receivers?paging.limit=1000");
    let mut all = Vec::new();
    for _ in 0..MAX_PAGES {
        let reply = get(&host, &path).await?;
        let page: Vec<Value> = serde_json::from_slice(&reply.body)
            .map_err(|e| format!("the Query API answer is not a JSON list: {e}"))?;
        let empty = page.is_empty();
        all.extend(page);
        match reply.next {
            Some(next) if !empty && next != path => path = next,
            _ => break,
        }
    }
    Ok(all)
}

/// One poll: the new snapshot for `base` and our senders.
pub async fn poll_once(base: &str, own: &HashMap<String, String>) -> Snapshot {
    match fetch_receivers(base).await {
        Ok(receivers) => Snapshot {
            available: true,
            ok: true,
            error: None,
            outputs: connected(&receivers, own),
        },
        Err(e) => Snapshot {
            available: true,
            ok: false,
            error: Some(e),
            outputs: BTreeMap::new(),
        },
    }
}

/// The poller. `own` returns the current senders (sender id to output key), since
/// Apply changes them. `changed` is called when the snapshot changed.
pub async fn run(
    routing: Arc<Routing>,
    base: String,
    own: impl Fn() -> HashMap<String, String> + Send + 'static,
    changed: impl Fn() + Send + 'static,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut last_error = String::new();
    loop {
        let snap = poll_once(&base, &own()).await;
        match &snap.error {
            Some(e) if *e != last_error => {
                tracing::warn!("routing display: {e}");
                last_error = e.clone();
            }
            None => last_error.clear(),
            _ => {}
        }
        if routing.set(snap) {
            changed();
        }
        tokio::select! {
            _ = tokio::time::sleep(POLL) => {}
            _ = stop.wait_for(|s| *s) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn own() -> HashMap<String, String> {
        HashMap::from([
            ("s-main".to_string(), "p1/main".to_string()),
            ("s-mon".to_string(), "p1/mon".to_string()),
        ])
    }

    #[test]
    fn only_receivers_of_our_senders_are_kept_and_grouped_by_output() {
        let receivers = vec![
            json!({"id": "r2", "label": "Mixer In 2", "subscription": {"sender_id": "s-main", "active": true}}),
            json!({"id": "r1", "label": "Crosspoint 1", "subscription": {"sender_id": "s-main", "active": true}}),
            json!({"id": "r3", "label": "Other", "subscription": {"sender_id": "somebody-else", "active": true}}),
            json!({"id": "r4", "label": "Idle", "subscription": {"sender_id": null, "active": false}}),
            json!({"id": "r5", "label": "", "subscription": {"sender_id": "s-mon"}}),
            json!({"id": "r6"}),
        ];
        let got = connected(&receivers, &own());
        assert_eq!(got.len(), 2);
        let main: Vec<&str> = got["p1/main"].iter().map(|p| p.label.as_str()).collect();
        assert_eq!(main, ["Crosspoint 1", "Mixer In 2"]);
        // An empty label falls back to the id.
        assert_eq!(got["p1/mon"][0].label, "r5");
    }

    #[test]
    fn the_query_address_is_split_and_other_schemes_are_refused() {
        assert_eq!(
            split_url("http://192.0.2.10:8011").unwrap(),
            ("192.0.2.10:8011".into(), String::new())
        );
        assert_eq!(
            split_url("http://192.0.2.10:8011/").unwrap().1,
            String::new()
        );
        assert!(split_url("https://192.0.2.10").is_err());
        assert!(split_url("http://").is_err());
    }

    #[test]
    fn replies_with_content_length_chunks_paging_and_errors_parse() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n[1,2]";
        assert_eq!(parse_reply(plain).unwrap().body, b"[1,2]");
        let chunked =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n[1,\r\n2\r\n2]\r\n0\r\n\r\n";
        assert_eq!(parse_reply(chunked).unwrap().body, b"[1,2]");
        let paged = b"HTTP/1.1 200 OK\r\nLink: <http://192.0.2.10:8011/x-nmos/query/v1.3/receivers?paging.since=1:2&paging.limit=1000>; rel=\"next\", <x>; rel=\"prev\"\r\n\r\n[]";
        assert_eq!(
            parse_reply(paged).unwrap().next.as_deref(),
            Some("/x-nmos/query/v1.3/receivers?paging.since=1:2&paging.limit=1000")
        );
        assert!(parse_reply(b"HTTP/1.1 404 Not Found\r\n\r\n").is_err());
        assert!(parse_reply(b"garbage").is_err());
    }

    /// A tiny Query API on a local port: two pages of receivers.
    async fn serve_pages() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let second = req.contains("paging.since");
                    let (body, link) = if second {
                        (
                            r#"[{"id":"r2","label":"B","subscription":{"sender_id":"s-mon"}}]"#,
                            String::new(),
                        )
                    } else {
                        (
                            r#"[{"id":"r1","label":"A","subscription":{"sender_id":"s-main"}}]"#,
                            format!("Link: <http://127.0.0.1:{port}/x-nmos/query/v1.3/receivers?paging.since=1:1&paging.limit=1000>; rel=\"next\"\r\n"),
                        )
                    };
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{link}Connection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(reply.as_bytes()).await;
                });
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn a_poll_follows_the_paging_link_and_reports_a_dead_registry() {
        let base = serve_pages().await;
        let snap = poll_once(&base, &own()).await;
        assert!(snap.ok, "{:?}", snap.error);
        assert_eq!(snap.outputs["p1/main"][0].label, "A");
        assert_eq!(snap.outputs["p1/mon"][0].label, "B");
        // Nothing listens on this port.
        let dead = {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let snap = poll_once(&dead, &own()).await;
        assert!(snap.available && !snap.ok && snap.outputs.is_empty());
        assert!(snap.error.unwrap().contains("connect"));
    }

    #[test]
    fn a_snapshot_is_stored_only_when_it_changed() {
        let r = Routing::new(true);
        let mut s = Snapshot {
            available: true,
            ok: true,
            ..Snapshot::default()
        };
        assert!(r.set(s.clone()));
        assert!(!r.set(s.clone()));
        s.outputs.insert(
            "p1/main".into(),
            vec![Peer {
                id: "r".into(),
                label: "R".into(),
            }],
        );
        assert!(r.set(s));
    }
}
