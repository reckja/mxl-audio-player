//! The open REST and WebSocket API under `/api/v1` (V4). The web UI uses nothing
//! else. With `API_TOKEN` set, every call that changes something needs
//! `Authorization: Bearer <token>`; reading stays open.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::outputs::OutputDef;
use crate::server::AppState;
use crate::session::{CueDef, Error, Mode};

type Shared = State<Arc<AppState>>;
type Reply = Result<Json<Value>, ApiError>;

#[derive(Debug)]
pub struct ApiError(pub Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        Self(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Conflict(_) => StatusCode::CONFLICT,
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::Engine(_) => StatusCode::SERVICE_UNAVAILABLE,
        };
        (status, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}

pub fn router(state: Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .route("/state", get(get_state))
        .route("/openapi.json", get(openapi))
        .route("/ws", get(ws))
        .route("/show", get(get_show).put(put_show))
        .route("/analysis", get(get_analysis))
        .route("/preview", get(preview_info).post(preview_start))
        .route(
            "/preview/{session}",
            get(preview_status).delete(preview_stop),
        )
        .route("/preview/{session}/keepalive", post(preview_keepalive))
        .route("/preview/{session}/pause", post(preview_pause))
        .route("/preview/{session}/resume", post(preview_resume))
        .route("/preview/{session}/seek", post(preview_seek))
        .route("/monitor", get(monitor_info))
        .route("/monitor/{session}", put(monitor_put).delete(preview_stop))
        .route("/players/{id}/live-mute", put(put_live_mute))
        .route("/players/{id}/panning", put(put_panning))
        .route(
            "/downmix",
            get(get_downmix).put(put_downmix).delete(delete_downmix),
        )
        .route("/library", get(get_library))
        .route(
            "/library/{*name}",
            put(put_library)
                .delete(delete_library)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/panic", post(panic))
        .route("/mode", get(get_mode).put(set_mode))
        .route("/preload", get(get_preload))
        .route("/outputs", get(get_outputs).put(put_outputs))
        .route("/players", get(get_players).post(create_player))
        .route("/players/{id}", put(rename_player).delete(delete_player))
        .route("/players/{id}/cues", put(put_cues))
        .route("/players/{id}/banks", put(put_banks))
        .route(
            "/players/{id}/timecode",
            put(put_timecode).delete(delete_timecode),
        )
        .route("/players/{id}/timecode/start", post(tc_start))
        .route("/players/{id}/timecode/stop", post(tc_stop))
        .route("/players/{id}/pads/{bank}/{index}/press", post(press_pad))
        .route(
            "/players/{id}/pads/{bank}/{index}/release",
            post(release_pad),
        )
        .route("/players/{id}/go", post(go))
        .route("/players/{id}/play", post(play))
        .route("/players/{id}/pause", post(pause))
        .route("/players/{id}/resume", post(resume))
        .route("/players/{id}/stop", post(stop))
        .route("/players/{id}/seek", post(seek))
        .route("/players/{id}/select", post(select))
        .route("/players/{id}/next", post(next))
        .route("/players/{id}/prev", post(prev))
        .route("/players/{id}/cues/{cue}/layers/{layer}", put(set_layer))
        .layer(middleware::from_fn_with_state(state, auth))
}

/// Constant-time comparison, so the token does not leak through timing.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

async fn auth(State(app): Shared, req: Request, next: Next) -> Response {
    let Some(token) = app.api_token.as_deref() else {
        return next.run(req).await;
    };
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let given = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if given.is_some_and(|g| same(g.as_bytes(), token.as_bytes())) {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({ "error": "missing or wrong API token" })),
        )
            .into_response()
    }
}

/// Run `f` on the session; afterwards tell the WebSocket clients.
fn with_session<T>(
    app: &AppState,
    f: impl FnOnce(&mut crate::session::Session) -> Result<T, Error>,
) -> Result<T, ApiError> {
    let r = {
        let mut s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut s)
    };
    if r.is_ok() {
        app.save_show();
        app.publish_state();
    }
    Ok(r?)
}

fn ok() -> Reply {
    Ok(Json(json!({ "ok": true })))
}

async fn get_state(State(app): Shared) -> Json<Value> {
    Json(app.state_json())
}

async fn get_mode(State(app): Shared) -> Json<Value> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    Json(json!({ "mode": s.mode() }))
}

#[derive(Deserialize)]
struct ModeBody {
    mode: Mode,
}

/// Switch the mode. Show mode first runs the preload check (missing and
/// unsupported files, memory against the container limit) and decodes what is not
/// in memory yet; a failed check answers 409 with the details and changes nothing.
async fn set_mode(State(app): Shared, Json(b): Json<ModeBody>) -> Result<Json<Value>, Response> {
    let to_show = b.mode == Mode::Show;
    if to_show && get_mode_now(&app) == Mode::Edit {
        let (clips, files) = preload_input(&app);
        let report =
            tokio::task::spawn_blocking(move || crate::preload::check_and_load(&clips, &files))
                .await
                .map_err(|e| ApiError(Error::Engine(e.to_string())).into_response())?;
        if let Some(body) = report.refusal() {
            app.shared
                .preload_refused
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::warn!(
                missing = report.missing.len(),
                unsupported = report.unsupported.len(),
                "show mode refused by the preload check"
            );
            return Err((StatusCode::CONFLICT, Json(body)).into_response());
        }
    }
    with_session(&app, |s| {
        s.set_mode(b.mode);
        Ok(())
    })
    .map_err(IntoResponse::into_response)?;
    Ok(Json(json!({ "ok": true })))
}

fn get_mode_now(app: &AppState) -> Mode {
    app.session.lock().unwrap_or_else(|e| e.into_inner()).mode()
}

fn preload_input(app: &AppState) -> (Arc<crate::session::ClipCache>, Vec<String>) {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    (s.clips().clone(), s.files_in_use())
}

/// The preload estimate for the current cues and pads (read-only, edit and show mode).
async fn get_preload(State(app): Shared) -> Result<Json<Value>, ApiError> {
    let (clips, files) = preload_input(&app);
    let report =
        tokio::task::spawn_blocking(move || crate::preload::Report::estimate(&clips, &files))
            .await
            .map_err(|e| Error::Engine(e.to_string()))?;
    Ok(Json(report.to_json(50)))
}

async fn panic(State(app): Shared) -> Reply {
    with_session(&app, |s| s.panic())?;
    ok()
}

async fn get_outputs(State(app): Shared) -> Json<Value> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    Json(json!({ "outputs": s.outputs() }))
}

#[derive(Deserialize)]
struct OutputsBody {
    outputs: Vec<OutputDef>,
}

/// Apply: replaces the set of outputs. New outputs get a flow and an NMOS sender,
/// removed ones lose both.
async fn put_outputs(State(app): Shared, Json(b): Json<OutputsBody>) -> Reply {
    let wanted = b.outputs.clone();
    let worker = app.clone();
    // Apply sleeps while the engine hands writers back: keep it off the async workers.
    let report =
        tokio::task::spawn_blocking(move || with_session(&worker, |s| s.apply_outputs(&wanted)))
            .await
            .map_err(|e| Error::Engine(e.to_string()))??;
    app.outputs
        .store(b.outputs.len(), std::sync::atomic::Ordering::Relaxed);
    Ok(Json(json!({
        "added": report.added,
        "removed": report.removed,
        "relabelled": report.relabelled,
    })))
}

async fn get_players(State(app): Shared) -> Json<Value> {
    Json(app.state_json()["players"].clone())
}

#[derive(Deserialize)]
struct NewPlayer {
    id: String,
    name: String,
    /// `cuelist` (default) or `cartwall`.
    #[serde(default)]
    kind: crate::session::PlayerKind,
}

async fn create_player(State(app): Shared, Json(b): Json<NewPlayer>) -> Reply {
    with_session(&app, |s| s.create_player_of(&b.id, &b.name, b.kind))?;
    ok()
}

#[derive(Deserialize)]
struct Rename {
    name: String,
}

async fn rename_player(State(app): Shared, Path(id): Path<String>, Json(b): Json<Rename>) -> Reply {
    with_session(&app, |s| s.rename_player(&id, &b.name))?;
    ok()
}

async fn delete_player(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.delete_player(&id))?;
    ok()
}

#[derive(Deserialize)]
struct CuesBody {
    cues: Vec<CueDef>,
}

/// Replace the cue list. The files are decoded first, outside the session lock.
async fn put_cues(State(app): Shared, Path(id): Path<String>, Json(b): Json<CuesBody>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let files: Vec<String> = b
        .cues
        .iter()
        .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
        .collect();
    tokio::task::spawn_blocking(move || files.iter().try_for_each(|f| clips.load(f).map(|_| ())))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    with_session(&app, |s| s.set_cues(&id, b.cues))?;
    ok()
}

/// Set the timecode (generator, LTC output, frame rate, start label, mode) of a player.
async fn put_timecode(
    State(app): Shared,
    Path(id): Path<String>,
    Json(cfg): Json<crate::session::TimecodeCfg>,
) -> Reply {
    with_session(&app, |s| s.set_timecode(&id, Some(cfg)))?;
    ok()
}

async fn delete_timecode(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.set_timecode(&id, None))?;
    ok()
}

#[derive(Deserialize, Default)]
struct TcStartBody {
    /// Label to start at, `HH:MM:SS:FF` (default: the player's start label).
    from: Option<String>,
}

/// Start a free-run timecode (also in show mode).
async fn tc_start(
    State(app): Shared,
    Path(id): Path<String>,
    body: Option<Json<TcStartBody>>,
) -> Reply {
    let from = body.and_then(|Json(b)| b.from);
    with_session(&app, |s| s.tc_start(&id, from.as_deref()))?;
    ok()
}

async fn tc_stop(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.tc_stop(&id))?;
    ok()
}

#[derive(Deserialize)]
struct BanksBody {
    banks: Vec<crate::session::Bank>,
}

/// Replace the banks and pads of a cartwall player.
async fn put_banks(State(app): Shared, Path(id): Path<String>, Json(b): Json<BanksBody>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let files: Vec<String> = b
        .banks
        .iter()
        .flat_map(|bank| bank.pads.iter())
        .flat_map(|p| p.cue.layers.iter().map(|l| l.file.clone()))
        .collect();
    tokio::task::spawn_blocking(move || files.iter().try_for_each(|f| clips.load(f).map(|_| ())))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    with_session(&app, |s| s.set_banks(&id, b.banks))?;
    ok()
}

/// A pad is pressed (starts at the tap, not at the release).
async fn press_pad(
    State(app): Shared,
    Path((id, bank, index)): Path<(String, usize, usize)>,
) -> Reply {
    let voice = with_session(&app, |s| s.press(&id, bank, index))?;
    Ok(Json(json!({ "voice": voice })))
}

/// A pad is released (only gate pads react).
async fn release_pad(
    State(app): Shared,
    Path((id, bank, index)): Path<(String, usize, usize)>,
) -> Reply {
    with_session(&app, |s| s.release(&id, bank, index))?;
    ok()
}

#[derive(Deserialize, Default)]
struct CueRef {
    cue: Option<usize>,
}

async fn body_or_default(body: Option<Json<CueRef>>) -> CueRef {
    body.map(|Json(b)| b).unwrap_or_default()
}

/// Go: start the standby cue and move the standby to the next one.
async fn go(State(app): Shared, Path(id): Path<String>) -> Reply {
    let voice = with_session(&app, |s| s.start(&id, None, true))?;
    Ok(Json(json!({ "voice": voice })))
}

/// Play: start cue `cue` (or the standby cue) without moving the standby.
async fn play(State(app): Shared, Path(id): Path<String>, body: Option<Json<CueRef>>) -> Reply {
    let cue = body_or_default(body).await.cue;
    let voice = with_session(&app, |s| s.start(&id, cue, false))?;
    Ok(Json(json!({ "voice": voice })))
}

async fn pause(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.pause(&id))?;
    ok()
}

async fn resume(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.resume(&id))?;
    ok()
}

async fn stop(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.stop(&id))?;
    ok()
}

#[derive(Deserialize)]
struct SeekBody {
    /// Position in frames (48 kHz).
    position: u64,
}

async fn seek(State(app): Shared, Path(id): Path<String>, Json(b): Json<SeekBody>) -> Reply {
    with_session(&app, |s| s.seek(&id, b.position))?;
    ok()
}

#[derive(Deserialize)]
struct SelectBody {
    cue: usize,
}

async fn select(State(app): Shared, Path(id): Path<String>, Json(b): Json<SelectBody>) -> Reply {
    with_session(&app, |s| s.select(&id, b.cue))?;
    ok()
}

async fn next(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.step(&id, 1))?;
    ok()
}

async fn prev(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.step(&id, -1))?;
    ok()
}

#[derive(Deserialize)]
struct LayerBody {
    gain: f32,
    #[serde(default)]
    mute: bool,
}

async fn set_layer(
    State(app): Shared,
    Path((id, cue, layer)): Path<(String, usize, usize)>,
    Json(b): Json<LayerBody>,
) -> Reply {
    with_session(&app, |s| s.set_layer(&id, cue, layer, b.gain, b.mute))?;
    ok()
}

// ---- Show -----------------------------------------------------------------------

/// The show as JSON: the export, and the format `PUT /api/v1/show` loads.
async fn get_show(State(app): Shared) -> Json<Value> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    Json(serde_json::to_value(s.export_show()).unwrap_or_default())
}

/// Load a show (edit mode, nothing playing). The files must be in the library.
async fn put_show(State(app): Shared, Json(show): Json<crate::session::ShowFile>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let files = show.files();
    tokio::task::spawn_blocking(move || files.iter().try_for_each(|f| clips.load(f).map(|_| ())))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    let wanted = show.outputs.clone();
    let worker = app.clone();
    let report = tokio::task::spawn_blocking(move || with_session(&worker, |s| s.load_show(show)))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    app.outputs
        .store(wanted.len(), std::sync::atomic::Ordering::Relaxed);
    Ok(Json(json!({
        "added": report.added,
        "removed": report.removed,
        "relabelled": report.relabelled,
    })))
}

// ---- Preview listening (PFL) -----------------------------------------------------

/// What the browser needs to know before it asks for a preview.
async fn preview_info(State(app): Shared) -> Json<Value> {
    Json(json!({
        "builtin_mediamtx": app.mediamtx_builtin,
        "mediamtx_running": !app.mediamtx_builtin || app.mediamtx.running.load(std::sync::atomic::Ordering::Relaxed),
        "streams": app.previews.count(),
    }))
}

#[derive(Deserialize)]
struct PreviewBody {
    /// The browser session (random, kept in the browser): one stream each.
    session: String,
    file: String,
    in_frame: Option<usize>,
    out_frame: Option<usize>,
    gain: Option<f32>,
    #[serde(default)]
    fade_in_ms: u32,
    #[serde(default)]
    fade_out_ms: u32,
    #[serde(default)]
    curve: crate::model::Curve,
    /// Listen to one channel (0-based) on both ears instead of the downmix.
    channel: Option<usize>,
    /// Start this many frames into the range.
    #[serde(default)]
    offset: usize,
}

/// Start (or restart) the preview of a browser session. Allowed in show mode: the
/// preview never reaches an output.
async fn preview_start(State(app): Shared, Json(b): Json<PreviewBody>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let file = b.file.clone();
    let clip = tokio::task::spawn_blocking(move || clips.load(&file))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    let gain = b.gain.unwrap_or(1.0);
    if !gain.is_finite() || !(0.0..=16.0).contains(&gain) {
        return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()).into());
    }
    if b.fade_in_ms > crate::session::MAX_FADE_MS || b.fade_out_ms > crate::session::MAX_FADE_MS {
        return Err(Error::Invalid("fades are at most 10000 ms".into()).into());
    }
    let (a, z) = (b.in_frame.unwrap_or(0), b.out_frame.unwrap_or(clip.frames));
    if a >= z || z > clip.frames {
        return Err(Error::Invalid(format!(
            "range {a}..{z} does not fit {} frames",
            clip.frames
        ))
        .into());
    }
    let spec = crate::preview::PreviewSpec {
        clip,
        in_frame: a,
        out_frame: z,
        gain,
        fade_in: b.fade_in_ms * 48,
        fade_out: b.fade_out_ms * 48,
        curve: b.curve,
        channel: b.channel,
        offset: b.offset,
    };
    let endpoint = app.previews.start(&b.session, spec)?;
    Ok(Json(serde_json::to_value(endpoint).unwrap_or_default()))
}

// ---- monitor (listening to the live playback) ------------------------------------

#[derive(Deserialize, Default)]
struct MonitorBody {
    /// Every player, also those added later.
    #[serde(default)]
    all: bool,
    /// Or these players.
    #[serde(default)]
    players: Vec<String>,
}

/// Who listens: browsers now, and per player how many.
async fn monitor_info(State(app): Shared) -> Json<Value> {
    let (n, per) = app.previews.listeners();
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    let players: serde_json::Map<String, Value> = s
        .groups()
        .into_iter()
        .map(|(id, g)| (id, json!(per[usize::from(g)])))
        .collect();
    Json(json!({ "listeners": n, "players": players }))
}

/// Start the monitor of a browser session, or change what it listens to. With nothing selected the
/// stream ends. The browser connects by WHEP to what the answer names (same as the preview), and
/// sends the preview keepalive for the session id.
async fn monitor_put(
    State(app): Shared,
    Path(session): Path<String>,
    Json(b): Json<MonitorBody>,
) -> Reply {
    let mut wanted = crate::preview::monitor::Wanted::none();
    wanted.all = b.all;
    {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        for id in &b.players {
            wanted.groups[usize::from(s.group_of(id)?)] = true;
        }
    }
    if wanted.is_empty() {
        let _ = app.previews.stop(&session);
        return ok();
    }
    let hub = app.previews.hub(&app.shared)?;
    if hub.set_wanted(&session, wanted) {
        return Ok(Json(
            serde_json::to_value(app.previews.endpoint(&session)).unwrap_or_default(),
        ));
    }
    let feed = crate::preview::monitor::Feed::new(wanted);
    hub.register(&session, feed.clone());
    let endpoint = app.previews.start_live(&session, feed)?;
    Ok(Json(serde_json::to_value(endpoint).unwrap_or_default()))
}

#[derive(Deserialize)]
struct PanningBody {
    mode: crate::session::PanMode,
}

/// Panning of a player: `off`, `static` or `timed` (edit mode).
async fn put_panning(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<PanningBody>,
) -> Reply {
    with_session(&app, |s| s.set_panning(&id, b.mode))?;
    ok()
}

#[derive(Deserialize)]
struct LiveMuteBody {
    on: bool,
}

/// «Live stumm» of a player (also in show mode).
async fn put_live_mute(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<LiveMuteBody>,
) -> Reply {
    with_session(&app, |s| s.set_live_mute(&id, b.on))?;
    app.publish_state();
    ok()
}

fn stored_downmix(app: &AppState) -> crate::downmix::Downmix {
    app.state_dir
        .as_ref()
        .and_then(|d| crate::state::load_downmix(d))
        .unwrap_or_else(crate::downmix::defaults)
}

async fn get_downmix(State(app): Shared) -> Json<Value> {
    Json(serde_json::to_value(stored_downmix(&app)).unwrap_or_default())
}

async fn put_downmix(State(app): Shared, Json(v): Json<Value>) -> Reply {
    let d = crate::downmix::Downmix::from_json(v).map_err(Error::Invalid)?;
    if let Some(dir) = &app.state_dir {
        crate::state::save_downmix(dir, &d).map_err(Error::Engine)?;
    }
    d.apply(&app.shared);
    ok()
}

async fn delete_downmix(State(app): Shared) -> Reply {
    if let Some(dir) = &app.state_dir {
        let _ = std::fs::remove_file(dir.join("downmix.json"));
    }
    crate::downmix::defaults().apply(&app.shared);
    ok()
}

async fn preview_status(State(app): Shared, Path(session): Path<String>) -> Reply {
    Ok(Json(
        serde_json::to_value(app.previews.status(&session)?).unwrap_or_default(),
    ))
}

async fn preview_keepalive(State(app): Shared, Path(session): Path<String>) -> Reply {
    Ok(Json(
        serde_json::to_value(app.previews.keepalive(&session)?).unwrap_or_default(),
    ))
}

async fn preview_stop(State(app): Shared, Path(session): Path<String>) -> Reply {
    app.previews.stop(&session)?;
    ok()
}

async fn preview_pause(State(app): Shared, Path(session): Path<String>) -> Reply {
    app.previews.set_paused(&session, true)?;
    ok()
}

async fn preview_resume(State(app): Shared, Path(session): Path<String>) -> Reply {
    app.previews.set_paused(&session, false)?;
    ok()
}

async fn preview_seek(
    State(app): Shared,
    Path(session): Path<String>,
    Json(b): Json<SeekBody>,
) -> Reply {
    app.previews.seek(&session, b.position)?;
    ok()
}

// ---- Analysis for the editor -------------------------------------------------------

#[derive(Deserialize)]
struct AnalysisQuery {
    file: String,
    /// First frame of the envelope (default 0).
    from: Option<usize>,
    /// End frame of the envelope (default: the end of the file).
    to: Option<usize>,
    /// Number of envelope buckets (default 1000, at most 20000).
    buckets: Option<usize>,
    /// `1`: also peak and loudness (needs a pass over the whole file).
    stats: Option<u8>,
}

/// Waveform envelope of a library file (min and max per bucket, all channels
/// together) and, on request, peak and integrated loudness (LUFS).
async fn get_analysis(
    State(app): Shared,
    axum::extract::Query(q): axum::extract::Query<AnalysisQuery>,
) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let clip = clips.load(&q.file)?;
        let from = q.from.unwrap_or(0);
        let to = q.to.unwrap_or(clip.frames);
        let mut v = json!({
            "file": q.file,
            "channels": clip.channels,
            "frames": clip.frames,
            "duration": clip.frames as f64 / 48_000.0,
            "from": from.min(clip.frames),
            "to": to.min(clip.frames),
            "envelope": crate::analysis::envelope(&clip, from, to, q.buckets.unwrap_or(1000)),
        });
        if q.stats == Some(1) {
            let st = crate::analysis::analyze(&clip);
            v["peak"] = json!(st.peak);
            v["peak_db"] = json!(if st.peak > 0.0 {
                Some(20.0 * f64::from(st.peak).log10())
            } else {
                None
            });
            v["lufs"] = json!(st.lufs);
        }
        Ok(v)
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

// ---- Library (files; the full media library follows in step 5) --------------------

fn is_wav(path: &std::path::Path) -> bool {
    crate::decode::is_audio(path)
}

fn scan_library(dir: &std::path::Path) -> Vec<Value> {
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<Value>, depth: usize) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() && depth < 4 {
                walk(root, &path, out, depth + 1);
            } else if is_wav(&path) {
                let Ok(info) = crate::decode::info(&path) else {
                    continue;
                };
                let frames = info.frames_48k();
                let name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let tracks = if info.channels > 2 {
                    crate::decode::track_names(&path)
                } else {
                    Vec::new()
                };
                let bext = crate::decode::bext(&path);
                out.push(json!({
                    "name": name,
                    "channels": info.channels,
                    // Broadcast WAV `bext` chunk (description, originator, date, time reference), or null
                    "bext": bext,
                    // iXML track names (index = file channel), only for files with more than 2 channels
                    "tracks": tracks,
                    // the file's own rate; frames and duration are those of the 48 kHz clip
                    "sample_rate": info.sample_rate,
                    "frames": frames,
                    "duration": frames as f64 / 48_000.0,
                    "size": e.metadata().map(|m| m.len()).unwrap_or(0),
                    "playable": true,
                    "converted": info.sample_rate != 48_000,
                }));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out, 0);
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}

fn library_dir(app: &AppState) -> std::path::PathBuf {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    s.clips().dir().to_path_buf()
}

fn need_edit(app: &AppState) -> Result<(), Error> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    if s.mode() == Mode::Edit {
        Ok(())
    } else {
        Err(Error::Conflict("not allowed in show mode".into()))
    }
}

async fn get_library(State(app): Shared) -> Json<Value> {
    let dir = library_dir(&app);
    let files = tokio::task::spawn_blocking(move || scan_library(&dir))
        .await
        .unwrap_or_default();
    Json(json!({ "files": files }))
}

/// Upload: the raw file as the body. The file is checked after the last byte and
/// removed again when it is not a WAV the player can read.
async fn put_library(
    State(app): Shared,
    Path(name): Path<String>,
    body: axum::body::Body,
) -> Reply {
    use http_body_util::BodyExt;
    use tokio::io::AsyncWriteExt;
    need_edit(&app)?;
    crate::session::ClipCache::check_name(&name)?;
    let target = library_dir(&app).join(&name);
    if !is_wav(&target) {
        return Err(Error::Invalid(format!(
            "not a supported audio file (allowed: {})",
            crate::decode::EXTENSIONS.join(", ")
        ))
        .into());
    }
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| Error::Engine(e.to_string()))?;
    }
    let tmp = {
        let mut n = target.clone().into_os_string();
        n.push(".part");
        std::path::PathBuf::from(n)
    };
    let result: Result<(), String> = async {
        let mut file = tokio::fs::File::create(&tmp)
            .await
            .map_err(|e| e.to_string())?;
        let mut body = body;
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|e| e.to_string())?;
            if let Some(data) = frame.data_ref() {
                file.write_all(data).await.map_err(|e| e.to_string())?;
            }
        }
        file.flush().await.map_err(|e| e.to_string())
    }
    .await;
    let check = {
        let tmp = tmp.clone();
        tokio::task::spawn_blocking(move || {
            result?;
            crate::decode::info(&tmp).map_err(|e| format!("not a readable audio file: {e}"))
        })
        .await
        .map_err(|e| Error::Engine(e.to_string()))?
    };
    match check {
        Ok(spec) => {
            tokio::fs::rename(&tmp, &target)
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
            let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
            s.clips().forget(&name);
            Ok(Json(
                json!({ "ok": true, "playable": true, "converted": spec.sample_rate != 48_000 }),
            ))
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(Error::Invalid(e).into())
        }
    }
}

async fn delete_library(State(app): Shared, Path(name): Path<String>) -> Reply {
    need_edit(&app)?;
    crate::session::ClipCache::check_name(&name)?;
    {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        if s.files_in_use().contains(&name) {
            return Err(Error::Conflict(format!("{name} is used by a cue")).into());
        }
    }
    let target = library_dir(&app).join(&name);
    tokio::fs::remove_file(&target)
        .await
        .map_err(|_| Error::NotFound(name.clone()))?;
    app.session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clips()
        .forget(&name);
    ok()
}

// ---- WebSocket --------------------------------------------------------------

/// One message `{"type":"state", ...}` when something changed, and ten times a
/// second `{"type":"tick", "players":[...], "meters":{...}}`. Clients send nothing.
async fn ws(State(app): Shared, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| client(app, socket))
}

async fn client(app: Arc<AppState>, mut socket: WebSocket) {
    let mut events = app.events.subscribe();
    let hello = json!({ "type": "state", "state": app.state_json() }).to_string();
    if socket.send(Message::text(hello)).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(text) => {
                    if socket.send(Message::text(text)).await.is_err() {
                        return;
                    }
                }
                // Too slow: send the full state again, it replaces what was lost.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let full = json!({ "type": "state", "state": app.state_json() }).to_string();
                    if socket.send(Message::text(full)).await.is_err() {
                        return;
                    }
                }
                Err(_) => return,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// The ticker: polls the session, publishes positions and meters. One task for all
/// clients, because reading a meter resets it.
pub async fn ticker(app: Arc<AppState>) {
    let mut interval = tokio::time::interval(Duration::from_millis(100));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let (changed, tick) = {
            let mut s = app.session.lock().unwrap_or_else(|e| e.into_inner());
            let changed = s.poll();
            let meters = s.meters();
            let snap = s.snapshot();
            let (listeners, per) = app.previews.listeners();
            let players: Vec<Value> = snap
                .players
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "live_mute": p.live_mute,
                        "monitoring": per[usize::from(p.group)],
                        "state": p.state,
                        "active": p.active,
                        "timecode": p.timecode.as_ref().map(|t| json!({ "value": t.value, "running": t.running })),
                    })
                })
                .collect();
            (
                changed,
                json!({ "type": "tick", "players": players, "meters": meters, "monitor_listeners": listeners }),
            )
        };
        if changed {
            app.publish_state();
        }
        let _ = app.events.send(tick.to_string());
    }
}

// ---- OpenAPI -----------------------------------------------------------------

async fn openapi() -> Json<Value> {
    let op = |summary: &str, body: bool| {
        let mut o = json!({
            "summary": summary,
            "security": [{}, { "bearer": [] }],
            "responses": { "200": { "description": "ok" }, "400": { "description": "invalid" },
                           "404": { "description": "not found" }, "409": { "description": "wrong state, for example show mode" } },
        });
        if body {
            o["requestBody"] =
                json!({ "content": { "application/json": { "schema": { "type": "object" } } } });
        }
        o
    };
    let id =
        json!([{ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }]);
    Json(json!({
        "openapi": "3.0.3",
        "info": { "title": "MXL Audio Player API", "version": "1", "description": "Changing calls need `Authorization: Bearer <API_TOKEN>` when API_TOKEN is set. WebSocket: /api/v1/ws (messages `state` and `tick`). Positions are frames at 48 kHz, levels are dBFS." },
        "components": { "securitySchemes": { "bearer": { "type": "http", "scheme": "bearer" } } },
        "paths": {
            "/api/v1/state": { "get": op("Everything: mode, outputs, players", false) },
            "/api/v1/show": { "get": op("Export the show (outputs, players, cues, mode)", false), "put": op("Load a show: the JSON of GET (edit mode, nothing playing)", true) },
            "/api/v1/preview": { "get": op("Preview (PFL) availability", false), "post": op("Start the preview of a browser session {session,file,in_frame,out_frame,gain,fade_in_ms,fade_out_ms,curve,channel,offset}; the answer says where to WHEP-connect", true) },
            "/api/v1/monitor": { "get": op("Browsers that listen to the live playback now, and per player how many", false) },
            "/api/v1/monitor/{session}": { "put": op("Start or change the monitor of a browser session {all?: bool, players?: [id]}; nothing selected ends it. Answer: WHEP endpoint like the preview; use a session id different from the preview's, keepalive with /preview/{session}/keepalive", true), "delete": op("Stop the monitor", false) },
            "/api/v1/players/{id}/live-mute": { "put": op("«Live stumm» {on}: the player stays off the outputs and is still monitored (works in show mode, always off after a restart)", true), "parameters": id },
            "/api/v1/players/{id}/panning": { "put": op("Panning of the player {mode: off | static | timed}: layers may then carry `pan` (key points {frame, azimuth_deg, elevation_deg, spread_pct, divergence_pct, lfe_db, lfe_only}) and sit on the speaker ring of a 3, 6, 8, 10 or 12 channel output", true), "parameters": id },
            "/api/v1/downmix": { "get": op("Stereo downmix of the monitor (JSON per channel count)", false), "put": op("Set the downmix: a preset of the audio mixer {id, name, normalise, rules, matrices: [{from, to, gains_db: [[..]]}]} (-inf as a string); the whole mixer settings with presets and settings.downmix_set are accepted, too. The monitor uses the matrices into stereo", true), "delete": op("Back to the defaults (ITU)", true) },
            "/api/v1/preview/{session}": { "get": op("Preview position and state", false), "delete": op("Stop the preview", false) },
            "/api/v1/preview/{session}/keepalive": { "post": op("Sign of life, repeat every ~5 s; a stream without one stops after 15 s", false) },
            "/api/v1/preview/{session}/pause": { "post": op("Pause", false) },
            "/api/v1/preview/{session}/resume": { "post": op("Resume", false) },
            "/api/v1/preview/{session}/seek": { "post": op("Seek {position} frames into the range", true) },
            "/api/v1/analysis": { "get": op("Waveform envelope of a library file: ?file=&from=&to=&buckets=&stats=1 (peak, peak_db, lufs)", false) },
            "/api/v1/library": { "get": op("Files in the library: name, channels, frames, duration, playable", false) },
            "/api/v1/library/{name}": { "put": op("Upload a WAV as the raw body (edit mode)", true), "delete": op("Delete a file nothing uses (edit mode)", false) },
            "/api/v1/panic": { "post": op("Panic: stop everything with a short fade, keep the cue lists", false) },
            "/api/v1/mode": { "get": op("Mode", false), "put": op("Set mode {mode: edit|show}. Show mode runs the preload check first and decodes the files; on failure 409 with {error, needed_bytes, available_bytes, limit_bytes, reserve_bytes, files (largest 10), missing, unsupported}", true) },
            "/api/v1/preload": { "get": op("Preload estimate of the current cues and pads: needed_bytes (all files of the show, once), to_load_bytes, loaded_bytes, other_bytes (loaded, not used), available_bytes (limit minus reserve), limit_bytes, reserve_bytes, the 50 largest files, missing, unsupported, ok (read-only, also in show mode)", false) },
            "/api/v1/outputs": { "get": op("Outputs", false), "put": op("Apply: {outputs:[{key,label,channels}]}", true) },
            "/api/v1/players": { "get": op("Players", false), "post": op("Create {id,name,kind: cuelist|cartwall}", true) },
            "/api/v1/players/{id}": { "put": op("Rename {name}", true), "delete": op("Delete", false), "parameters": id },
            "/api/v1/players/{id}/cues": { "put": op("Replace the cue list {cues:[{name,layers:[{file,output,gain,mute,in_frame,out_frame}]}]}", true), "parameters": id },
            "/api/v1/players/{id}/banks": { "put": op("Cartwall: replace banks {banks:[{name,rows,cols,pads:[{index,label,color,cue,mode:oneshot|loop|gate|toggle,retrigger:restart|stop|ignore,group,fade_in_ms,fade_out_ms}]}]}", true), "parameters": id },
            "/api/v1/players/{id}/pads/{bank}/{index}/press": { "post": op("Cartwall: press a pad", false) },
            "/api/v1/players/{id}/pads/{bank}/{index}/release": { "post": op("Cartwall: release a pad (gate pads stop)", false) },
            "/api/v1/players/{id}/go": { "post": op("Start the standby cue, move standby on", false), "parameters": id },
            "/api/v1/players/{id}/play": { "post": op("Start cue {cue?} without moving standby", true), "parameters": id },
            "/api/v1/players/{id}/pause": { "post": op("Pause", false), "parameters": id },
            "/api/v1/players/{id}/resume": { "post": op("Resume", false), "parameters": id },
            "/api/v1/players/{id}/stop": { "post": op("Stop", false), "parameters": id },
            "/api/v1/players/{id}/timecode": { "put": op("Set the timecode {generator, output, fps (24, 25, 29.97, 29.97df, 30), start, mode (follow, free), on_panic (stop, run)}; DELETE removes it", true), "parameters": id },
            "/api/v1/players/{id}/timecode/start": { "post": op("Start a free-run timecode {from?: HH:MM:SS:FF}", true), "parameters": id },
            "/api/v1/players/{id}/timecode/stop": { "post": op("Stop a free-run timecode", false), "parameters": id },
            "/api/v1/players/{id}/seek": { "post": op("Seek {position}", true), "parameters": id },
            "/api/v1/players/{id}/select": { "post": op("Select standby cue {cue}", true), "parameters": id },
            "/api/v1/players/{id}/next": { "post": op("Standby to next cue", false), "parameters": id },
            "/api/v1/players/{id}/prev": { "post": op("Standby to previous cue", false), "parameters": id },
            "/api/v1/players/{id}/cues/{cue}/layers/{layer}": { "put": op("Layer level and mute {gain, mute}", true) },
        }
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::tests::session;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::sync::Mutex;
    use tower::ServiceExt;

    pub(crate) fn app(token: Option<&str>) -> (Arc<AppState>, tempfile::TempDir) {
        let (s, dir, _rec) = session();
        let shared = s.shared();
        let app = Arc::new(AppState {
            shared,
            node: None,
            registration_required: false,
            outputs_ready: std::sync::atomic::AtomicBool::new(true),
            outputs: std::sync::atomic::AtomicUsize::new(2),
            timing_trusted: true,
            commit_samples: 240,
            version: "test",
            session: Arc::new(Mutex::new(s)),
            events: tokio::sync::broadcast::channel(16).0,
            api_token: token.map(String::from),
            state_dir: None,
            previews: Arc::new(crate::preview::Previews::new(
                &crate::config::Config::from_lookup(|_| None).unwrap(),
            )),
            mediamtx: Arc::default(),
            mediamtx_builtin: true,
            widget_frame_ancestors: "'self'".into(),
        });
        (app, dir)
    }

    pub(crate) async fn call(
        app: &Arc<AppState>,
        method: &str,
        uri: &str,
        body: Value,
        auth: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(a) = auth {
            req = req.header(header::AUTHORIZATION, a);
        }
        let res = crate::server::router(app.clone())
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn a_show_can_be_built_and_run_through_the_api() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"Player 1"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let cues = json!({"cues":[
            {"name":"A","layers":[{"file":"long.wav","output":"main"}]},
            {"name":"B","layers":[{"file":"short.wav","output":"aux"}]}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (st, b) = call(&app, "POST", "/api/v1/players/p1/go", json!({}), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["standby"], 1);
        assert_eq!(state["players"][0]["state"], "playing");
        assert_eq!(state["outputs"].as_array().unwrap().len(), 2);
        let (st, _) = call(&app, "POST", "/api/v1/panic", json!({}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["state"], "stopped");
    }

    #[tokio::test]
    async fn a_cartwall_is_built_and_played_through_the_api() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"w","name":"Wall","kind":"cartwall"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let banks = json!({"banks":[{"name":"A","rows":2,"cols":4,"pads":[
            {"index":0,"label":"Jingle","cue":{"name":"j","layers":[{"file":"long.wav","output":"main"}]},"mode":"loop","retrigger":"stop","group":"g"},
            {"index":1,"label":"Hit","cue":{"name":"h","layers":[{"file":"short.wav","output":"aux"}]}}]}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/w/banks", banks, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/players/w/pads/0/0/press",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert!(b["voice"].is_number());
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["kind"], "cartwall");
        assert_eq!(state["players"][0]["active"][0]["pad"], json!([0, 0]));
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/w/pads/0/0/release",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/w/pads/3/9/press",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = call(&app, "POST", "/api/v1/players/w/go", json!({}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn the_analysis_returns_an_envelope_and_stats() {
        let (app, _d) = app(None);
        let (st, b) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=long.wav&buckets=50&stats=1",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["envelope"].as_array().unwrap().len(), 50);
        assert_eq!(b["channels"], 2);
        assert!((b["peak"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        assert!(b["lufs"].is_null() || b["lufs"].is_number());
        let (st, _) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=../x.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=nope.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_timecode_api_sets_starts_and_stops() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[
            {"key":"main","label":"main","channels":2},
            {"key":"aux","label":"aux","channels":1},
            {"key":"p1-ltc","label":"P LTC","channels":1,"ltc":2}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"P"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let cfg =
            json!({"generator":2,"output":"p1-ltc","fps":"25","start":"09:59:58:00","mode":"free"});
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/timecode",
            cfg.clone(),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (st, b) = call(&app, "GET", "/api/v1/players", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(b[0]["timecode"]["value"], "09:59:58:00");
        assert_eq!(b[0]["timecode"]["running"], false);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/p1/timecode/start",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/p1/timecode/start",
            json!({"from":"bad"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/p1/timecode/stop",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let mut bad = cfg.clone();
        bad["output"] = json!("main");
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/timecode", bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(
            &app,
            "DELETE",
            "/api/v1/players/p1/timecode",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players/p1/timecode/start",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn monitor_live_mute_and_downmix_api() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"P"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        // «Live stumm» is in the state and can be set
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/live-mute",
            json!({"on":true}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (_, b) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(b["players"][0]["live_mute"], true);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/nope/live-mute",
            json!({"on":true}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        // a monitor for an unknown player is refused; for a known one it starts a stream
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/monitor/s1-mon",
            json!({"players":["nope"]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/monitor/s1-mon",
            json!({"players":["p1"]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["path"], "mxl-audio-player/s1-mon");
        let (_, b) = call(&app, "GET", "/api/v1/monitor", Value::Null, None).await;
        assert!(b["players"]["p1"].is_number(), "{b}");
        let (st, _) = call(&app, "PUT", "/api/v1/monitor/s1-mon", json!({}), None).await;
        assert_eq!(st, StatusCode::OK);
        // downmix: defaults, a valid change, a wrong one
        let (_, b) = call(&app, "GET", "/api/v1/downmix", Value::Null, None).await;
        assert!(b["matrices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["from"] == "5.1" && m["to"] == "stereo"));
        let bad =
            json!({"id":"x","matrices":[{"from":"5.1","to":"stereo","gains_db":[[0.0],[0.0]]}]});
        let (st, _) = call(&app, "PUT", "/api/v1/downmix", bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let good = json!({"id":"mine","name":"Mine","matrices":[{"from":"3.0","to":"stereo","gains_db":[[0.0,"-inf",-6.0],["-inf",0.0,-6.0]]}]});
        let (st, _) = call(&app, "PUT", "/api/v1/downmix", good, None).await;
        assert_eq!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn the_preview_api_validates_and_reports() {
        let (app, _d) = app(None);
        let body = json!({"session":"abc","file":"long.wav","fade_in_ms":100,"gain":0.5});
        let (st, b) = call(&app, "POST", "/api/v1/preview", body, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["path"], "mxl-audio-player/abc");
        assert_eq!(b["whep_port"], 8609);
        let (st, b) = call(&app, "GET", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["length"], 240_000);
        let (st, _) = call(&app, "POST", "/api/v1/preview/abc/pause", json!({}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/preview/abc/seek",
            json!({"position": 1000}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/preview/abc/keepalive",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "DELETE", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "GET", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        for bad in [
            json!({"session":"BAD ID","file":"long.wav"}),
            json!({"session":"abc","file":"../x.wav"}),
            json!({"session":"abc","file":"long.wav","in_frame":10,"out_frame":5}),
            json!({"session":"abc","file":"long.wav","gain":99.0}),
        ] {
            let (st, _) = call(&app, "POST", "/api/v1/preview", bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
        let (st, b) = call(&app, "GET", "/api/v1/preview", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(b["builtin_mediamtx"], true);
        app.previews.stop_all();
    }

    #[tokio::test]
    async fn errors_map_to_status_codes() {
        let (app, _d) = app(None);
        let (st, _) = call(&app, "POST", "/api/v1/players/none/go", json!({}), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"BAD ID","name":"x"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"x"}),
            None,
        )
        .await;
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"x"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p2","name":"x"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/cues",
            json!({"cues":[{"name":"x","layers":[{"file":"../x.wav","output":"main"}]}]}),
            None,
        )
        .await;
        assert_ne!(st, StatusCode::OK);
        let (st, _) = call(&app, "POST", "/api/v1/players", json!("garbage"), None).await;
        assert!(st.is_client_error());
    }

    #[tokio::test]
    async fn the_token_guards_changes_only() {
        let (app, _d) = app(Some("secret"));
        let (st, _) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "POST", "/api/v1/panic", json!({}), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/panic",
            json!({}),
            Some("Bearer wrong"),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/panic",
            json!({}),
            Some("Bearer secret"),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn websocket_style_events_carry_state_and_ticks() {
        let (app, _d) = app(None);
        let mut rx = app.events.subscribe();
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"x"}),
            None,
        )
        .await;
        let m: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(m["type"], "state");
        assert_eq!(m["state"]["players"][0]["id"], "p1");
        let t = tokio::spawn(ticker(app.clone()));
        loop {
            let m: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
            if m["type"] == "tick" {
                assert_eq!(m["meters"]["main"].as_array().unwrap().len(), 2);
                break;
            }
        }
        t.abort();
    }

    #[tokio::test]
    async fn openapi_lists_the_endpoints() {
        let (app, _d) = app(None);
        let (st, b) = call(&app, "GET", "/api/v1/openapi.json", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(b["paths"]["/api/v1/panic"].is_object());
    }
}

#[cfg(test)]
mod library_tests {
    use super::*;
    use crate::session::tests::{session, wav};

    #[test]
    fn the_scan_lists_wavs_with_their_format() {
        let (_s, dir, _r) = session();
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        wav(&dir.path().join("sub"), "x.wav", 6, 4800, 0.1);
        std::fs::write(dir.path().join("note.txt"), "x").unwrap();
        let files = scan_library(dir.path());
        let names: Vec<&str> = files.iter().map(|f| f["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["long.wav", "short.wav", "sub/x.wav"]);
        assert_eq!(files[2]["channels"], 6);
        assert_eq!(files[1]["duration"], 0.01);
    }

    #[test]
    fn compressed_and_other_rate_files_are_listed_as_48k_clips() {
        let (s, dir, _r) = session();
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        for n in [
            "sine_44k.mp3",
            "sine_44k.m4a",
            "sine_44k.flac",
            "sine_32k_mono.ogg",
        ] {
            std::fs::copy(data.join(n), dir.path().join(n)).unwrap();
        }
        let files = scan_library(dir.path());
        let f = |n: &str| files.iter().find(|f| f["name"] == n).unwrap().clone();
        assert_eq!(f("sine_44k.flac")["sample_rate"], 44_100);
        assert_eq!(f("sine_44k.flac")["converted"], true);
        assert_eq!(f("sine_44k.flac")["playable"], true);
        assert_eq!(f("sine_32k_mono.ogg")["channels"], 1);
        // what the listing says is what the loaded clip has
        for n in [
            "sine_44k.mp3",
            "sine_44k.m4a",
            "sine_44k.flac",
            "sine_32k_mono.ogg",
        ] {
            let clip = s.clips().load(n).unwrap();
            assert_eq!(f(n)["frames"].as_u64().unwrap(), clip.frames as u64, "{n}");
        }
    }
}

#[cfg(test)]
mod show_api_tests {
    use super::*;
    use crate::session::tests::session;
    use std::sync::Mutex;

    #[test]
    fn changes_are_saved_and_found_again() {
        let (s, _d, _r) = session();
        let state = tempfile::tempdir().unwrap();
        let app = Arc::new(AppState {
            shared: s.shared(),
            node: None,
            registration_required: false,
            outputs_ready: std::sync::atomic::AtomicBool::new(true),
            outputs: std::sync::atomic::AtomicUsize::new(2),
            timing_trusted: true,
            commit_samples: 240,
            version: "test",
            session: Arc::new(Mutex::new(s)),
            events: tokio::sync::broadcast::channel(4).0,
            api_token: None,
            state_dir: Some(state.path().to_path_buf()),
            previews: Arc::new(crate::preview::Previews::new(
                &crate::config::Config::from_lookup(|_| None).unwrap(),
            )),
            mediamtx: Arc::default(),
            mediamtx_builtin: true,
            widget_frame_ancestors: "'self'".into(),
        });
        assert!(crate::state::load_show(state.path()).unwrap().is_none());
        with_session(&app, |s| s.create_player("p1", "One")).unwrap();
        let show = crate::state::load_show(state.path()).unwrap().unwrap();
        assert_eq!(show.players[0].id, "p1");
        assert_eq!(show.outputs.len(), 2);
    }
}

#[cfg(test)]
mod preload_api_tests {
    use super::tests::{app, call};
    use super::*;

    fn limit(app: &Arc<AppState>, limit: u64, reserve: u64) {
        let s = app.session.lock().unwrap();
        s.clips().set_limits(crate::preload::Limits {
            limit: Some(limit),
            reserve,
        });
    }

    async fn two_cues(app: &Arc<AppState>) {
        call(
            app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"P"}),
            None,
        )
        .await;
        let cues = json!({"cues":[
            {"name":"A","layers":[{"file":"long.wav","output":"main"}]},
            {"name":"B","layers":[{"file":"short.wav","output":"aux"}]}]});
        let (st, b) = call(app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
    }

    #[tokio::test]
    async fn preload_reports_the_estimate_in_edit_mode() {
        let (app, _d) = app(None);
        two_cues(&app).await;
        limit(&app, 100_000_000, 10_000_000);
        let (st, b) = call(&app, "GET", "/api/v1/preload", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        // long.wav: 2 ch x 5 s, short.wav: 1 ch x 480 frames, both loaded by the cues
        let long = 2 * 48_000 * 5 * 4;
        assert_eq!(b["loaded_bytes"], long + 480 * 4);
        assert_eq!(b["needed_bytes"], long + 480 * 4);
        assert_eq!(b["to_load_bytes"], 0);
        assert_eq!(b["other_bytes"], 0);
        assert_eq!(b["available_bytes"], 90_000_000);
        assert_eq!(b["limit_bytes"], 100_000_000);
        assert_eq!(b["reserve_bytes"], 10_000_000);
        assert_eq!(b["files"][0]["name"], "long.wav");
        assert_eq!(b["ok"], true);
    }

    #[tokio::test]
    async fn show_mode_is_refused_when_the_memory_is_not_enough() {
        let (app, d) = app(None);
        two_cues(&app).await;
        // forget the decoded clips, then allow less than the show needs
        app.session.lock().unwrap().clips().retain(&[]);
        limit(&app, 2_000_000, 500_000);
        let (st, b) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
        assert_eq!(b["error"], "not enough memory for the preload");
        assert_eq!(b["needed_bytes"], 2 * 48_000 * 5 * 4 + 480 * 4);
        assert_eq!(b["available_bytes"], 1_500_000);
        assert_eq!(b["limit_bytes"], 2_000_000);
        assert_eq!(b["reserve_bytes"], 500_000);
        assert_eq!(b["files"][0]["name"], "long.wav");
        assert_eq!(b["missing"], json!([]));
        assert_eq!(b["unsupported"], json!([]));
        // still edit mode, nothing loaded, the refusal is counted
        let (_, m) = call(&app, "GET", "/api/v1/mode", Value::Null, None).await;
        assert_eq!(m["mode"], "edit");
        assert_eq!(app.session.lock().unwrap().clips().loaded_bytes(), 0);
        assert!(crate::server::render_metrics(&app)
            .contains("mxl_audio_player_errors_total{cause=\"preload_refused\"} 1"));
        // with room it works and decodes everything
        limit(&app, 100_000_000, 500_000);
        let (st, b) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(
            app.session.lock().unwrap().clips().loaded_bytes(),
            2 * 48_000 * 5 * 4 + 480 * 4
        );
        drop(d);
    }

    #[tokio::test]
    async fn show_mode_is_refused_for_missing_and_unsupported_files() {
        let (app, d) = app(None);
        two_cues(&app).await;
        std::fs::remove_file(d.path().join("short.wav")).unwrap();
        std::fs::write(d.path().join("long.wav"), b"junk").unwrap();
        app.session.lock().unwrap().clips().retain(&[]);
        let (st, b) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
        assert_eq!(b["missing"], json!(["short.wav"]));
        assert_eq!(b["unsupported"], json!(["long.wav"]));
        let (_, g) = call(&app, "GET", "/api/v1/preload", Value::Null, None).await;
        assert_eq!(g["ok"], false);
        assert_eq!(g["missing"], json!(["short.wav"]));
        let (_, m) = call(&app, "GET", "/api/v1/mode", Value::Null, None).await;
        assert_eq!(m["mode"], "edit");
    }

    #[tokio::test]
    async fn metrics_show_mode_players_memory_and_pinning() {
        let (app, _d) = app(None);
        two_cues(&app).await;
        limit(&app, 123_456_789, 0);
        let m = crate::server::render_metrics(&app);
        for line in [
            "mxl_audio_player_show_mode 0",
            "mxl_audio_player_memory_limit_bytes 123456789",
            "mxl_audio_player_player_state{player=\"p1\",state=\"stopped\"} 1",
            "mxl_audio_player_player_state{player=\"p1\",state=\"playing\"} 0",
            "mxl_audio_player_player_state{player=\"p1\",state=\"paused\"} 0",
            "mxl_audio_player_errors_total{cause=\"preload_refused\"} 0",
            "mxl_audio_player_cpu_pinned ",
            "mxl_audio_player_audio_cpu ",
        ] {
            assert!(m.contains(line), "missing {line:?} in\n{m}");
        }
        assert!(m.contains(&format!(
            "mxl_audio_player_preload_bytes {}",
            2 * 48_000 * 5 * 4 + 480 * 4
        )));
        assert!(!m.contains("mxl_audio_player_buffer_fill "));
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert!(crate::server::render_metrics(&app).contains("mxl_audio_player_show_mode 1"));
        call(&app, "POST", "/api/v1/players/p1/go", json!({}), None).await;
        assert!(crate::server::render_metrics(&app)
            .contains("mxl_audio_player_player_state{player=\"p1\",state=\"playing\"} 1"));
    }

    #[test]
    fn label_values_are_escaped() {
        assert_eq!(crate::server::escape_label("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
