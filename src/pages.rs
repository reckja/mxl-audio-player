//! Own web page per player (`/player/<id>`, optionally on its own port).
//!
//! The page is the normal web UI in a single-field mode (the server only injects the player id).
//! A page can be switched off (404), can have a password (one per page, no users) and can have its
//! own port. A page on its own port only reaches its own player: the listener lets through the
//! transport calls of that player, the state and the WebSocket (both reduced to that player) and
//! the monitor, nothing else. On the main port the password only protects the page itself, the
//! open API stays as it is (see `API_TOKEN`).

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pbkdf2::pbkdf2_hmac;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;

use crate::server::AppState;
use crate::session::WebCfg;

const ITERATIONS: u32 = 120_000;
const COOKIE: &str = "mxlp";

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// `pbkdf2-sha256$<iterations>$<salt>$<hash>`, with a random salt.
pub fn hash_password(password: &str) -> String {
    let salt = *uuid::Uuid::new_v4().as_bytes();
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, ITERATIONS, &mut out);
    format!("pbkdf2-sha256${ITERATIONS}${}${}", hex(&salt), hex(&out))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some("pbkdf2-sha256"), Some(iters), Some(salt), Some(want), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    let (Ok(iters), Some(salt), Some(want)) = (iters.parse::<u32>(), unhex(salt), unhex(want))
    else {
        return false;
    };
    if iters == 0 || iters > 5_000_000 || want.len() != 32 {
        return false;
    }
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt, iters, &mut out);
    same(&out, &want)
}

/// Secret of this process that signs the login cookies. It is random, never leaves the
/// process and is not stored, so a restart logs everyone out.
fn cookie_key() -> &'static [u8; 32] {
    static KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let mut k = [0u8; 32];
        k[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        k[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        k
    })
}

/// Value of the login cookie: an HMAC with the server secret over the player and the stored
/// hash. Without the secret it cannot be made, and a new password logs everyone out.
fn session_value(id: &str, stored: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(cookie_key()).expect("any key length");
    m.update(b"mxl-audio-player page login|");
    m.update(id.as_bytes());
    m.update(b"|");
    m.update(stored.as_bytes());
    hex(&m.finalize().into_bytes())
}

fn cookie_ok(headers: &HeaderMap, id: &str, stored: &str) -> bool {
    let want = session_value(id, stored);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| {
            kv.trim()
                .strip_prefix(&format!("{COOKIE}="))
                .map(str::to_owned)
        })
        .any(|v| same(v.as_bytes(), want.as_bytes()))
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found\n").into_response()
}

fn html(body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

/// The web UI with the page data of this player. `own_port`: the page is on its own port, which
/// lets through less than the main port (no waveform, no cue changes).
fn page_html(id: &str, own_port: bool) -> String {
    let data = json!({ "id": id, "own_port": own_port })
        .to_string()
        .replace('<', "\\u003c");
    include_str!("../web/index.html").replacen(
        "window.MXL_PAGE=null;",
        &format!("window.MXL_PAGE={data};"),
        1,
    )
}

const LOGIN: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Login</title>
<style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#14171c;color:#e6e9ee;font:16px system-ui,sans-serif}
form{display:grid;gap:12px;width:min(320px,90vw)}h1{font-size:18px;margin:0}
input,button{font:inherit;padding:10px 12px;border-radius:6px;border:1px solid #3a4250;background:#1d222a;color:inherit}
button{background:#2d6cdf;border-color:#2d6cdf;cursor:pointer}p{margin:0;color:#ff8a80;min-height:1.2em}</style></head>
<body><form id="f"><h1 id="t">__NAME__</h1><input id="p" type="password" autocomplete="current-password" autofocus required>
<button id="b">Open</button><p id="e"></p></form>
<script>
var de=/^de/i.test(navigator.language||'');var $=function(i){return document.getElementById(i)};
$('p').placeholder=de?'Passwort':'Password';$('b').textContent=de?'Öffnen':'Open';
$('f').addEventListener('submit',function(ev){ev.preventDefault();
fetch('__LOGIN__',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({password:$('p').value})})
.then(function(r){if(r.ok){location.reload()}else{$('e').textContent=de?'Falsches Passwort':'Wrong password';$('p').select()}})
.catch(function(){$('e').textContent=de?'Keine Verbindung':'No connection'})});
</script></body></html>"#;

fn login_html(name: &str, login_path: &str) -> Response {
    let esc = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut res = html(
        LOGIN
            .replace("__NAME__", &esc)
            .replace("__LOGIN__", login_path),
    );
    *res.status_mut() = StatusCode::UNAUTHORIZED;
    res
}

fn name_of(app: &AppState, id: &str) -> Option<String> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    s.snapshot()
        .players
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| p.name)
}

fn cfg_of(app: &AppState, id: &str) -> Option<WebCfg> {
    app.session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .web_cfg(id)
}

/// The page, or the login, or 404 (unknown player, page switched off).
fn serve_page(app: &AppState, id: &str, headers: &HeaderMap, own_port: bool) -> Response {
    let Some(cfg) = cfg_of(app, id).filter(|c| c.enabled) else {
        return not_found();
    };
    if let Some(h) = &cfg.password_hash {
        if !cookie_ok(headers, id, h) {
            let login_path = if own_port {
                "/login".to_string()
            } else {
                format!("/player/{}/login", urlenc(id))
            };
            return login_html(&name_of(app, id).unwrap_or_default(), &login_path);
        }
    }
    html(page_html(id, own_port))
}

#[derive(Deserialize)]
pub struct LoginBody {
    password: String,
}

async fn do_login(app: &AppState, id: &str, body: LoginBody, cookie_path: &str) -> Response {
    let Some(cfg) = cfg_of(app, id).filter(|c| c.enabled) else {
        return not_found();
    };
    let Some(stored) = cfg.password_hash else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let password = body.password;
    let check = stored.clone();
    let good = tokio::task::spawn_blocking(move || verify_password(&password, &check))
        .await
        .unwrap_or(false);
    if !good {
        // Slows down guessing.
        tokio::time::sleep(Duration::from_millis(700)).await;
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "wrong password" })),
        )
            .into_response();
    }
    let cookie = format!(
        "{COOKIE}={}; Path={cookie_path}; HttpOnly; SameSite=Strict; Max-Age=31536000",
        session_value(id, &stored)
    );
    let mut res = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

// ---- main port ----------------------------------------------------------------

/// `GET /player/<id>`
pub async fn page(
    State(app): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    serve_page(&app, &id, &headers, false)
}

/// `POST /player/<id>/login`
pub async fn login(
    State(app): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(b): Json<LoginBody>,
) -> Response {
    let path = format!("/player/{}", urlenc(&id));
    do_login(&app, &id, b, &path).await
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ---- own port ------------------------------------------------------------------

/// Is this call one the page of `id` may make? `rest` is the path after `/api/v1`.
fn allowed(method: &Method, rest: &str, id: &str) -> bool {
    let seg: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
    let get = method == Method::GET;
    match seg.as_slice() {
        ["state"] | ["ws"] | ["monitor"] | ["library"] => get,
        ["monitor", _] => method == Method::PUT || method == Method::DELETE,
        ["preview", _, "keepalive"] => method == Method::POST,
        ["whep", ..] => method == Method::POST,
        ["players", pid, act] if *pid == id => match *act {
            "go" | "play" | "pause" | "resume" | "stop" | "seek" | "select" | "next" | "prev" => {
                method == Method::POST
            }
            "live-mute" | "cue-point" => method == Method::PUT,
            _ => false,
        },
        ["players", pid, "cues", _, "stop"] if *pid == id => method == Method::POST,
        ["players", pid, "stream", "level"] if *pid == id => method == Method::PUT,
        ["players", pid, "pads", _, _, act] if *pid == id => {
            method == Method::POST && matches!(*act, "press" | "release")
        }
        _ => false,
    }
}

/// Keep only the player `id` in a `state` or `tick` message; drop what belongs to others.
fn reduce(text: &str, id: &str) -> Option<String> {
    let mut v: Value = serde_json::from_str(text).ok()?;
    match v.get("type").and_then(Value::as_str) {
        Some("state") => {
            let players = v.pointer_mut("/state/players")?.as_array_mut()?;
            players.retain(|p| p.get("id").and_then(Value::as_str) == Some(id));
        }
        Some("tick") => {
            v.get_mut("players")?
                .as_array_mut()?
                .retain(|p| p.get("id").and_then(Value::as_str) == Some(id));
        }
        Some("routing") => return None,
        _ => {}
    }
    Some(v.to_string())
}

fn reduced_state(app: &AppState, id: &str) -> Value {
    let mut v = app.state_json();
    if let Some(p) = v.get_mut("players").and_then(Value::as_array_mut) {
        p.retain(|p| p.get("id").and_then(Value::as_str) == Some(id));
    }
    v
}

async fn own_state(State((app, id)): State<(Arc<AppState>, String)>) -> Json<Value> {
    Json(reduced_state(&app, &id))
}

async fn own_ws(
    State((app, id)): State<(Arc<AppState>, String)>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| own_client(app, id, socket))
}

async fn own_client(app: Arc<AppState>, id: String, mut socket: WebSocket) {
    let _viewer = ViewerGuard::new(&app, &id);
    let mut events = app.events.subscribe();
    let mut control = app.control.tx.subscribe();
    let hello = json!({ "type": "state", "state": reduced_state(&app, &id) }).to_string();
    if socket.send(Message::text(hello)).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let out = match event {
                    Ok(t) => reduce(&t, &id),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) =>
                        Some(json!({ "type": "state", "state": reduced_state(&app, &id) }).to_string()),
                    Err(_) => return,
                };
                if let Some(t) = out {
                    if socket.send(Message::text(t)).await.is_err() {
                        return;
                    }
                }
            }
            input = control.recv() => if let Ok(text) = input {
                if socket.send(Message::text(text)).await.is_err() {
                    return;
                }
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// Every call on an own port: page switched off → 404, only the allowed calls, password.
async fn guard(
    State((app, id)): State<(Arc<AppState>, String)>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(cfg) = cfg_of(&app, &id).filter(|c| c.enabled) else {
        return not_found();
    };
    let path = req.uri().path().to_string();
    let open = path == "/" || path == "/login";
    let api = path.strip_prefix("/api/v1");
    if !open && !api.is_some_and(|r| allowed(req.method(), r, &id)) {
        return not_found();
    }
    if path == "/" && req.method() != Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if open {
        return next.run(req).await;
    }
    if let Some(h) = &cfg.password_hash {
        if !cookie_ok(req.headers(), &id, h) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "login required" })),
            )
                .into_response();
        }
        // Logged in to this page: that replaces the API token for the calls it may make.
        if req.method() != Method::GET && !req.headers().contains_key(header::AUTHORIZATION) {
            if let Some(t) = app.api_token.as_deref() {
                if let Ok(v) = HeaderValue::from_str(&format!("Bearer {t}")) {
                    req.headers_mut().insert(header::AUTHORIZATION, v);
                }
            }
        }
    }
    next.run(req).await
}

/// The router of the own port of the player `id`.
pub fn own_router(app: Arc<AppState>, id: String) -> Router {
    let ctx = (app.clone(), id.clone());
    let page_ctx = ctx.clone();
    let login_ctx = ctx.clone();
    // The state and the WebSocket are answered here (reduced to the player), every other
    // call goes on to the API (the guard has checked it).
    let api = Router::new().nest("/api/v1", crate::api::router(app.clone()).with_state(app));
    Router::new()
        .route("/api/v1/state", get(own_state))
        .route("/api/v1/ws", get(own_ws))
        .with_state(ctx.clone())
        .route(
            "/",
            get(move |headers: HeaderMap| {
                let (app, id) = page_ctx.clone();
                async move { serve_page(&app, &id, &headers, true) }
            }),
        )
        .route(
            "/login",
            post(move |Json(b): Json<LoginBody>| {
                let (app, id) = login_ctx.clone();
                async move { do_login(&app, &id, b, "/").await }
            }),
        )
        .fallback_service(api)
        .layer(middleware::from_fn_with_state(ctx, guard))
}

// ---- listeners ------------------------------------------------------------------

struct Running {
    id: String,
    stop: tokio::sync::oneshot::Sender<()>,
}

/// Opens and closes the listeners of the own ports as the show changes (checked every second).
/// A port that cannot be bound is reported per player in the state (`web.port_error`).
pub async fn run(app: Arc<AppState>, mut stop: tokio::sync::watch::Receiver<bool>) {
    let mut running: HashMap<u16, Running> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stop.wait_for(|s| *s) => break,
        }
        let wanted: HashMap<u16, String> = app
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .web_cfgs()
            .into_iter()
            .filter(|(_, c)| c.enabled)
            .filter_map(|(id, c)| c.port.map(|p| (p, id)))
            .collect();
        running.retain(|port, r| wanted.get(port) == Some(&r.id));
        let mut errors: HashMap<String, String> = HashMap::new();
        for (port, id) in wanted {
            if running.contains_key(&port) {
                continue;
            }
            let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
            match tokio::net::TcpListener::bind(addr).await {
                Ok(listener) => {
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    let router = own_router(app.clone(), id.clone());
                    tokio::spawn(async move {
                        let _ = axum::serve(listener, router)
                            .with_graceful_shutdown(async move {
                                let _ = rx.await;
                            })
                            .await;
                    });
                    tracing::info!(player = %id, port, "player page listening");
                    running.insert(port, Running { id, stop: tx });
                }
                Err(e) => {
                    tracing::warn!(player = %id, port, error = %e, "player page port cannot be bound");
                    errors.insert(id, format!("port {port}: {e}"));
                }
            }
        }
        *app.page_errors.lock().unwrap_or_else(|e| e.into_inner()) = errors;
    }
    for (_, r) in running.drain() {
        let _ = r.stop.send(());
    }
}

/// Open own web pages per player id; counted while their WebSocket is connected.
pub type Viewers = Mutex<HashMap<String, usize>>;

/// Counts one open page for as long as it lives.
pub struct ViewerGuard {
    app: Arc<AppState>,
    id: String,
}

impl ViewerGuard {
    pub fn new(app: &Arc<AppState>, id: &str) -> Self {
        *app.viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(id.to_string())
            .or_default() += 1;
        Self {
            app: app.clone(),
            id: id.to_string(),
        }
    }
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        let mut v = self.app.viewers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = v.get_mut(&self.id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                v.remove(&self.id);
            }
        }
    }
}

/// Shared with [`AppState`]: player id → why the own port is not open.
pub type PageErrors = Mutex<HashMap<String, String>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_verifies_and_rejects() {
        let h = hash_password("geheim");
        assert!(h.starts_with("pbkdf2-sha256$"));
        assert!(verify_password("geheim", &h));
        assert!(!verify_password("Geheim", &h));
        assert!(!verify_password("geheim", "pbkdf2-sha256$1$zz$00"));
        assert!(!verify_password("geheim", "plain"));
        assert_ne!(hash_password("geheim"), h, "random salt");
    }

    #[test]
    fn own_port_lets_through_only_the_transport_of_its_player() {
        let post = Method::POST;
        for act in [
            "go", "play", "pause", "resume", "stop", "seek", "select", "next", "prev",
        ] {
            assert!(allowed(&post, &format!("/players/a/{act}"), "a"), "{act}");
            assert!(
                !allowed(&post, &format!("/players/b/{act}"), "a"),
                "{act} of b"
            );
        }
        assert!(allowed(&Method::PUT, "/players/a/cue-point", "a"));
        assert!(!allowed(&Method::PUT, "/players/b/cue-point", "a"));
        assert!(allowed(&Method::POST, "/players/a/cues/2/stop", "a"));
        assert!(!allowed(&Method::POST, "/players/b/cues/2/stop", "a"));
        assert!(!allowed(&Method::GET, "/players/a/cues/2/stop", "a"));
        assert!(allowed(&Method::PUT, "/players/a/stream/level", "a"));
        assert!(!allowed(&Method::PUT, "/players/b/stream/level", "a"));
        assert!(!allowed(&Method::PUT, "/players/a/stream", "a"));
        assert!(allowed(&post, "/players/a/pads/0/3/press", "a"));
        assert!(allowed(&post, "/players/a/pads/0/3/release", "a"));
        assert!(allowed(&Method::GET, "/state", "a"));
        assert!(
            allowed(&Method::GET, "/library", "a"),
            "lengths of the cues"
        );
        assert!(allowed(&Method::PUT, "/monitor/s1", "a"));
        for (m, p) in [
            (Method::POST, "/panic"),
            (Method::PUT, "/mode"),
            (Method::PUT, "/players/a/cues"),
            (Method::POST, "/players/a/import-zip"),
            (Method::PUT, "/players/a/web"),
            (Method::POST, "/players/a"),
            (Method::DELETE, "/players/a"),
            (Method::GET, "/config/export"),
            (Method::GET, "/show"),
            (Method::POST, "/state"),
        ] {
            assert!(!allowed(&m, p, "a"), "{m} {p}");
        }
    }

    #[test]
    fn messages_are_reduced_to_the_player() {
        let st = json!({"type":"state","state":{"mode":"show","players":[{"id":"a"},{"id":"b"}]}})
            .to_string();
        let v: Value = serde_json::from_str(&reduce(&st, "a").unwrap()).unwrap();
        assert_eq!(v["state"]["players"], json!([{"id":"a"}]));
        let tick = json!({"type":"tick","players":[{"id":"a"},{"id":"b"}],"meters":{}}).to_string();
        let v: Value = serde_json::from_str(&reduce(&tick, "b").unwrap()).unwrap();
        assert_eq!(v["players"], json!([{"id":"b"}]));
        assert!(reduce(&json!({"type":"routing"}).to_string(), "a").is_none());
    }

    #[test]
    fn ui_points_out_layers_longer_than_the_master() {
        // The hint, the button and the German texts are in the UI (the behaviour itself is checked in the browser).
        let ui = include_str!("../web/index.html");
        for s in [
            "This layer is longer than the master",
            "Set Out to master end",
            "Out an Master anpassen",
            "Dieser Layer ist länger als der Master",
        ] {
            assert!(ui.contains(s), "{s}");
        }
    }

    #[test]
    fn ui_has_the_read_only_view() {
        // The option, the badge, the gates and the German texts are in the UI (the behaviour is checked in the browser).
        let ui = include_str!("../web/index.html");
        for s in [
            "id=\"roPage\"",
            "body.ro #players",
            "if (method !== 'GET' && RO.active())",
            "if (RO.active()) return;   // Read-only view",
            "Nur-Lesen-Ansicht",
            "NUR LESEN",
        ] {
            assert!(ui.contains(s), "{s}");
        }
    }

    #[test]
    fn editor_keys_also_work_in_the_cue_popup() {
        // The editor inside the cue popup is no overlay itself: its keys must look at the overlay that contains it.
        let ui = include_str!("../web/index.html");
        assert!(ui.contains("top.contains(m.root)"));
        assert!(!ui.contains("m.root !== $$('.overlay').pop()"));
    }

    #[test]
    fn deleting_a_layer_or_cue_needs_a_second_press() {
        let ui = include_str!("../web/index.html");
        for s in [
            "function armedDelete(btn, key)",
            "armedDelete(btn, `dellayer:",
            "armedDelete(btn, `delcue:",
            "\"Press again\": \"Nochmal drücken\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
    }

    #[test]
    fn ui_writes_times_as_audio_ui_does() {
        // m:ss.mmm with hours only past an hour, and the 1-2-5 ruler (checked in the browser as well).
        let ui = include_str!("../web/index.html");
        for s in [
            "function fmtPrecise(sec)",
            "`${h ? h + ':' + pad2(m) : m}:${pad2(s)}.",
            "function rulerStep(spanS, w)",
            "function fmtRuler(t, step)",
            "Times as m:ss.mmm or seconds.",
            "Zeiten als m:ss.mmm oder Sekunden.",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        assert!(!ui.contains("fmtHMS"));
        assert!(!ui.contains("hh:mm:ss.mmm"));
    }

    #[test]
    fn normalize_has_quick_buttons_per_mode_and_measures_only_on_a_click() {
        let ui = include_str!("../web/index.html");
        for s in [
            // peak presets and loudness presets, one set per mode
            r#"id="edNPreP""#,
            r#"id="edNPreL""#,
            r#"data-v="-6""#,
            r#"data-v="-9""#,
            "R128 −23",
            "EBU R128: −23 LUFS",
            // the one that equals the value is shown pressed (accent)
            ".edbox .presets button[aria-pressed=true]",
            // a failed measurement says so and is repeated only by a click
            "statState",
            "const measure = async () =>",
            r#"id="edNMeasure""#,
            "\"Measure first\": \"Erst messen\"",
            "\"Measure\": \"Messen\"",
            "\"Measurement failed\": \"Messung fehlgeschlagen\"",
            "\"Measure again\": \"Erneut messen\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        assert!(!ui.contains("R('edNPre')"));
        // the measurement (stats=1) is asked for in one place only, never when the editor opens
        assert_eq!(ui.matches("&stats=1").count(), 1);
        assert!(ui.contains("`buckets=400&stats=1`"));
    }

    #[test]
    fn waveform_draws_the_range_as_an_accent_area() {
        // audio/ui waveform: selection bg-primary/15, playhead in the accent, inverted marker chips, no extra hues.
        let ui = include_str!("../web/index.html");
        for s in [
            "--cv-sel:",
            "g.fillStyle = CC.sel;",
            "g.fillStyle = CC.playhead;",
            "--cv-chip:",
            "const chip = (x, y, lab, right) =>",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        for s in [
            "CC.dim",
            "CC.out",
            "'#ff5a3c'",
            "'#3b9bd6'",
            "'#8a63d2'",
            "--cv-master",
        ] {
            assert!(!ui.contains(s), "{s}");
        }
    }

    #[test]
    fn number_fields_behave_as_audio_ui_parameter_fields() {
        // Keys, scrubbing on the name and the unit, reset by double-click, no wheel (behaviour checked in the browser).
        let ui = include_str!("../web/index.html");
        for s in [
            "function pfSet(pf, v, commit)",
            "const dir = { ArrowUp: 1, ArrowDown: -1, PageUp: 1, PageDown: -1 }[e.key];",
            "e.target.closest('.pf-l,.pf-u')",
            "id=\"edFi\"",
            "data-f=\"after-wait\"",
            "\"Start delay\": \"Startverzögerung\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        assert!(!ui.contains("R('edGainN').addEventListener('wheel'"));
        for id in ["edFi", "edBpb", "edNVal", "pdFi", "pdFo"] {
            assert!(
                !ui.contains(&format!("type=\"number\" id=\"{id}\"")),
                "{id}"
            );
            // the field stands in a parameter box, right after its name
            let at = ui.find(&format!("id=\"{id}\" class=\"mono\"")).unwrap();
            let from = ui[..at].rfind("<label").unwrap();
            assert!(ui[from..at].starts_with("<label class=\"pf\""), "{id}");
        }
        assert!(ui.contains("const pfTidy = inp => pfPut(pfOf(inp), pfGet(pfOf(inp)));"));
        // Beats per bar typed before the tempo are kept for the new grid.
        assert!(ui.contains("(g ? g.beats_per_bar : +R('edBpb').value || 4)"));
        // Faders: double-click, Alt + click and Delete reset to data-def.
        assert!(ui.contains("function faderReset(sl)"));
        assert!(ui.contains("id=\"pdGain\" min=\"-60\" max=\"12\" step=\"0.5\" data-def=\"0\""));
    }

    #[test]
    fn meters_hold_a_clip_and_name_the_channels_readably() {
        // audio/ui: 10 px is the smallest print; a clip is held until a click (behaviour checked in the browser).
        let ui = include_str!("../web/index.html");
        for s in [
            ".mch span{width:16px;display:flex;justify-content:center;font-size:10px;",
            ".mbar[data-clipped]{box-shadow:0 0 0 1.5px var(--audio-clip)}",
            "if (db >= 0) { const h = clipHold.get(key) || [];",
            "meterBox.addEventListener('click', resetClip);",
            "Übersteuert (0 dBFS oder mehr): $1. Klicken setzt zurück.",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        for s in ["font-size:8px", "font-size:9px", "font:9px"] {
            assert!(!ui.contains(s), "{s}");
        }
    }

    #[test]
    fn the_fade_row_shows_only_with_a_fade_or_a_selected_handle() {
        // The row is a flex box, so the hidden attribute needs its own rule (behaviour checked in the browser).
        let ui = include_str!("../web/index.html");
        for s in [
            ".edfade[hidden]{display:none}",
            "<div class=\"edfade\" id=\"edFadeRow\" hidden>",
            "fr.hidden = !(E.fi > 0 || E.fo > 0 || fadeSel || f);",
            "R('edFadeRow').addEventListener('focusin', () => { fadeSel = true; });",
        ] {
            assert!(ui.contains(s), "{s}");
        }
    }

    #[test]
    fn the_editor_loops_a_marked_part_only_for_listening() {
        // Switch, key and «Selection to In/Out» (behaviour checked in the browser); the marked part is
        // not in what Save writes.
        let ui = include_str!("../web/index.html");
        for s in [
            "id=\"edLoop\" class=\"lpbtn\" aria-pressed=\"false\"",
            "['loop', 'Loop on or off', 'KeyL']",
            "if (E.loop) PFL.setRange(playRange());",
            "`/preview/${session}/range`",
            "\"Selection to In/Out\": \"Auswahl als In/Out übernehmen\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        let from = ui.find("const collectUpd = () => {").unwrap();
        let save = &ui[from..from + ui[from..].find("return upd;").unwrap()];
        assert!(!save.contains("E.reg") && !save.contains("E.loop"));
    }

    #[test]
    fn a_double_click_between_in_and_out_switches_the_loop_of_the_cue() {
        // Position bar and editor, Edit mode only (behaviour checked in the browser).
        let ui = include_str!("../web/index.html");
        let from = ui.find("async function toggleCueLoop(pid, i) {").unwrap();
        assert!(ui[from..from + 200].contains("if (!canLoop()"));
        assert!(ui.contains("toggleCueLoop(p.id, a ? a.cue : p.standby)"));
        assert!(ui.contains("toggleCueLoop(t.pid, t.i)"));
        assert!(ui.contains("data-r=\"loop\" role=\"img\" aria-label=\"Loop\" hidden"));
        assert!(ui.contains("\"Loop on for this cue\": \"Loop für diesen Cue ein\""));
    }

    #[test]
    fn a_server_that_is_down_gives_one_clear_message() {
        // Behaviour checked in the browser: same toast text merges into a counter, 502/503/504 and a failed fetch say
        // "not reachable" instead of a bare status, and the waveform editor offers one manual retry (no loop).
        let ui = include_str!("../web/index.html");
        for s in [
            "function httpErrorText(status, data)",
            "status === 502 || status === 504 || (status === 503 && !(data && data.error))",
            "Server not reachable (${status}). It may be restarting.",
            "throw Object.assign(new Error(httpErrorText(res.status, data))",
            "const dup = [...box.children].find(c => c.dataset.key === key);",
            "'×' + dup._n",
            "el.setAttribute('role', kind === 'err' ? 'alert' : 'status');",
            "b.textContent = 'Try again';",
            "await loadAll();",
            "\"Server not reachable. It may be restarting.\": \"Server nicht erreichbar. Er startet vielleicht gerade neu.\"",
            "Server nicht erreichbar ($1). Er startet vielleicht gerade neu.",
            "\"Try again\": \"Erneut versuchen\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        assert!(ui.contains("id=\"toasts\" aria-live=\"polite\""));
    }

    #[test]
    fn the_own_page_shows_the_waveform_and_switches_the_loop() {
        // The own port lets no cue changes and no waveform through: the page is told where it is.
        assert!(page_html("a", false).contains(r#"window.MXL_PAGE={"id":"a","own_port":false};"#));
        assert!(page_html("a", true).contains(r#"window.MXL_PAGE={"id":"a","own_port":true};"#));
        assert!(!allowed(&Method::PUT, "/players/a/cues", "a"));
        assert!(!allowed(&Method::GET, "/analysis", "a"));
        // Behaviour checked in the browser: Edit mode of the server, never on an own port or with Read-only on.
        let ui = include_str!("../web/index.html");
        for s in [
            "PAGE ? S.mode === 'edit' && !PAGE.own_port && !RO.on : isEdit()",
            "const isEdit = () => S.mode === 'edit' && !PAGE;",
            "PAGE && !PAGE.own_port ? '<canvas class=\"poswf\"",
            "paintPosWave(r.wave, p, a.cue, a.length)",
            "paintPosWave(r.wave, p, p.standby, d || 0)",
        ] {
            assert!(ui.contains(s), "{s}");
        }
    }

    #[test]
    fn a_pad_is_dragged_to_another_tile_only_in_edit_mode() {
        // Behaviour checked in the browser; one request with the whole layout, never in Show mode.
        let ui = include_str!("../web/index.html");
        assert!(ui.contains("tile.draggable = isEdit() && e.pointerType === 'mouse' && !!e.target.closest('.tgrip')"));
        assert!(ui.contains("if (!pad || !isEdit()) return false;"));
        assert!(ui.contains("class=\"tgrip edit-only\""));
        let from = ui.find("async function movePad(pid, from, to) {").unwrap();
        let body = &ui[from..from + ui[from..].find("\n}\n").unwrap()];
        assert_eq!(body.matches("tryBanks(").count(), 1);
        assert!(!body.contains("api("));
        assert!(body.contains("if (other) { other.index = from.idx; a.pads.push(other); }"));
        assert!(ui.contains("Es wurde nichts verschoben."));
    }

    #[test]
    fn the_channels_dialog_listens_groups_and_stores_with_the_file() {
        // Behaviour checked in the browser: matrix of channels and groups, one scan per file, preview of the
        // chosen channels, never in Show mode.
        let ui = include_str!("../web/index.html");
        for s in [
            "async function channelsDialog(file, { create = false } = {}) {\n  if (!isEdit())",
            "api('GET', '/analysis/channels?file=' + encodeURIComponent(file))",
            "PFL.start({ file, channels: heard(), offset: Math.round(pos) })",
            "`/preview/${session}/channels`",
            "api('PUT', '/channels?file=' + encodeURIComponent(file), { layout: { names: L.names, groups: L.groups } })",
            "m.close = v => { PFL.onstate = null; PFL.stop();",
            "fmtPrecise(pos / SR)",
            "const needsLayout = f => !!f && (f.channels > 2 || (f.channels === 2 && !!f.layout",
            "f.playable && f.channels >= 2 ? '<button class=\"lock\" data-act=\"fchan\"",
            "\"Detect\": \"Erkennen\"",
            "[\"^Channels: (.*?)$\", \"Kanäle: $1\", \"\"]",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        // typing a name does not leave the dialog's own copy before Save
        let from = ui.find("async function channelsDialog(").unwrap();
        let body = &ui[from..from + ui[from..].find("\n}\n").unwrap()];
        assert_eq!(body.matches("api('PUT'").count(), 1);
        // touch targets of at least 40 px
        assert!(ui.contains(".cht td button.cell{width:44px;height:44px}"));
    }

    #[test]
    fn a_multichannel_file_is_assigned_by_its_channel_layout() {
        // Behaviour checked in the browser: a layer per group, a warning instead of a refusal, one group on a pad.
        let ui = include_str!("../web/index.html");
        for s in [
            "if (needsLayout(f)) { if (!(made = await fileLayers(pid, file))) return; }",
            "outs.filter(o => o.kind === g.kind), fit = same.length ? same : outs.filter(o => o.channels === n)",
            "`No ${kindText(g.kind)} output in this player for «${g.name}». It plays on ${ownLabel(o)}${how}; set the channels in the editor.`",
            "\"Assigned from the channel layout of the file\": \"Zugeordnet nach Kanalbelegung der Datei\"",
            "...(l.name ? { name: l.name } : {})",
            "!(one = await oneLayer(pid, file))",
            ".toast.warn{",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        // the old dialog, which asked again for every cue, is gone
        assert!(!ui.contains("splitDialog") && !ui.contains("Assign tracks"));
    }

    #[test]
    fn a_stereo_file_gets_its_layout_only_when_somebody_stored_one() {
        // Behaviour checked in the browser: the button «Channels» is also there for two channels; a stereo file keeps
        // the old behaviour (one stereo layer) until a layout other than «1-2 stereo» is stored for it.
        let ui = include_str!("../web/index.html");
        for s in [
            "const plainStereo = l => l.groups.length === 1 && l.groups[0].kind === 'stereo' && l.groups[0].channels.join() === '1,2';",
            "f.channels === 2 && !!f.layout && f.layout.groups.length > 0 && !plainStereo(f.layout)",
            "f.playable && f.channels >= 2 ? '<button class=\"lock\" data-act=\"fchan\"",
        ] {
            assert!(ui.contains(s), "{s}");
        }
        assert!(!ui
            .contains("f.playable && f.channels > 2 ? '<button class=\"lock\" data-act=\"fchan\""));
    }

    #[test]
    fn no_colours_of_the_old_look_are_left() {
        // Zinc palette, one accent, the danger tokens for errors (docs/DESIGN.md).
        let ui = include_str!("../web/index.html");
        for s in [
            "#4c8dff",
            "#0e1116",
            "#eceff4",
            "#d3342b",
            "#ff7a70",
            "rgba(110,168,220",
            "#232b36",
        ] {
            assert!(!ui.contains(s), "{s}");
        }
        assert!(ui.contains("--faint:#93939b;"));
        assert!(ui.contains("--faint:#62626a;"));
    }

    #[test]
    fn page_data_is_escaped() {
        // The marker exists in the UI and the id cannot close the script.
        assert!(include_str!("../web/index.html").contains("window.MXL_PAGE=null;"));
        let data = json!({ "id": "</script>" })
            .to_string()
            .replace('<', "\\u003c");
        assert!(!data.contains('<'));
    }

    /// Blocked storage (a sandboxed frame, strict privacy settings) must not stop the page from starting: the token
    /// goes through a guarded store, and the slug regex does not depend on how the file is decoded.
    #[test]
    fn the_page_starts_where_storage_is_blocked() {
        let html = include_str!("../web/index.html");
        assert!(html.contains("const tokenStore = {"));
        assert!(
            !html.contains("= sessionStorage.getItem("),
            "unguarded sessionStorage read at start"
        );
        assert!(html.contains(r".replace(/[\u0300-\u036f]/g, '')"));
    }
}
