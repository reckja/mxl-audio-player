//! The open REST and WebSocket API under `/api/v1` (V4). The web UI uses nothing
//! else. With `API_TOKEN` set, every call that changes something needs
//! `Authorization: Bearer <token>`; reading stays open.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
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
        .route("/markers", get(get_markers).put(put_markers))
        .route("/grid", axum::routing::put(put_grid))
        .route("/channels", get(get_channels).put(put_channels))
        .route("/analysis/channels", get(get_channel_scan))
        .route("/analysis/bpm", axum::routing::post(post_bpm))
        .route("/export", post(post_export))
        .route("/preview", get(preview_info).post(preview_start))
        .route(
            "/preview/{session}",
            get(preview_status).delete(preview_stop),
        )
        .route("/preview/{session}/keepalive", post(preview_keepalive))
        .route("/preview/{session}/pause", post(preview_pause))
        .route("/preview/{session}/resume", post(preview_resume))
        .route("/preview/{session}/seek", post(preview_seek))
        .route("/preview/{session}/gain", put(preview_gain))
        .route("/preview/{session}/range", put(preview_range))
        .route("/preview/{session}/channels", put(preview_channels))
        .route("/monitor", get(monitor_info))
        .route("/monitor/{session}", put(monitor_put).delete(preview_stop))
        .route("/players/{id}/live-mute", put(put_live_mute))
        .route("/ltc-mute", put(put_ltc_mute))
        .route("/players/{id}/web", put(put_web))
        .route("/players/{id}/stream", put(put_stream))
        .route("/players/{id}/stream/level", put(put_stream_level))
        .route("/players/{id}/panning", put(put_panning))
        .route("/whep/{*path}", post(whep_proxy))
        .route("/players/{id}/cue-point", put(put_cue_point))
        .route("/players/order", put(put_order))
        .route("/players/{id}/repeat", put(put_repeat))
        .route("/players/{id}/auto-continue", put(put_auto_continue))
        .route("/players/{id}/save-memory", put(put_save_memory))
        .route("/players/{id}/panel", put(put_panel))
        .route("/players/{id}/fader-start", put(put_fader))
        .route("/fader-start", get(get_faders))
        .route("/panel/players", get(get_panel_players))
        .route("/panel/players/{id}/cues", get(get_panel_cues))
        .route(
            "/downmix",
            get(get_downmix).put(put_downmix).delete(delete_downmix),
        )
        .route("/downmix/reference", get(get_downmix_reference))
        .route("/config/export", get(config_export))
        .route("/config/import", post(config_import))
        .route("/config/package", get(package_export).post(package_import))
        .route("/uploads/{*name}", get(upload_state))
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
        .route("/routing", get(get_routing))
        .route("/routing/preset", post(post_route_preset))
        .route("/players", get(get_players).post(create_player))
        .route("/players/{id}", put(rename_player).delete(delete_player))
        .route("/players/{id}/cues", put(put_cues))
        .route(
            "/players/{id}/import-zip",
            post(import_zip).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/players/{id}/banks", put(put_banks))
        .route(
            "/players/{id}/timecode",
            put(put_timecode).delete(delete_timecode),
        )
        .route("/players/{id}/timecode/start", post(tc_start))
        .route("/players/{id}/timecode/stop", post(tc_stop))
        .route(
            "/players/{id}/pads/{bank}/{index}/fader-start",
            put(put_pad_fader),
        )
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
        .route("/players/{id}/cues/{index}/stop", post(stop_cue))
        .route("/players/{id}/seek", post(seek))
        .route("/players/{id}/select", post(select))
        .route("/players/{id}/next", post(next))
        .route("/players/{id}/prev", post(prev))
        .route("/players/{id}/cues/{cue}/layers/{layer}", put(set_layer))
        .route("/log", get(get_log).delete(delete_log))
        .route("/log/settings", get(get_log_settings).put(put_log_settings))
        .route("/log/status", get(get_log_status))
        .route("/log/events", get(get_log_events))
        .layer(middleware::from_fn_with_state(state, auth))
        .layer(middleware::from_fn(source_label))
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

tokio::task_local! {
    /// What triggered the request that runs now (header `X-Source`), for the as-run log.
    static SOURCE: String;
}

/// The label from the header `X-Source`: letters, digits, `-` and `_`, 16 at most; without one
/// (or an unusable one) the call is `api`. The web UI sends `ui`, `midi`, `osc` or `key`.
fn source_label_of(v: Option<&str>) -> String {
    let clean: String = v
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(16)
        .collect::<String>()
        .to_ascii_lowercase();
    if clean.is_empty() {
        "api".into()
    } else {
        clean
    }
}

async fn source_label(req: Request, next: Next) -> Response {
    let label = source_label_of(req.headers().get("x-source").and_then(|v| v.to_str().ok()));
    SOURCE.scope(label, next.run(req)).await
}

fn current_source() -> String {
    SOURCE
        .try_with(|s| s.clone())
        .unwrap_or_else(|_| "api".into())
}

/// Run `f` on the session; afterwards tell the WebSocket clients.
fn with_session<T>(
    app: &AppState,
    f: impl FnOnce(&mut crate::session::Session) -> Result<T, Error>,
) -> Result<T, ApiError> {
    let r = {
        let mut s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.set_source(&current_source());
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
        let (clips, files, all) = {
            let mut s = app.session.lock().unwrap_or_else(|e| e.into_inner());
            s.trim_for_show();
            (s.clips().clone(), s.preload_files(), s.files_in_use())
        };
        let report = tokio::task::spawn_blocking(move || {
            let mut r = crate::preload::check_and_load(&clips, &files);
            // files that «Save memory» decodes later must at least be there
            let mut later: Vec<String> = all.into_iter().filter(|f| !files.contains(f)).collect();
            later.sort();
            later.dedup();
            for f in later {
                if !clips.dir().join(&f).is_file() && !r.missing.contains(&f) {
                    r.missing.push(f);
                }
            }
            r.missing.sort();
            r
        })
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
    (s.clips().clone(), s.preload_files())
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

/// Receivers connected to our senders (Query API of the registry, V9).
async fn get_routing(State(app): Shared) -> Json<Value> {
    Json(serde_json::to_value(app.routing.snapshot()).unwrap_or_default())
}

async fn get_outputs(State(app): Shared) -> Json<Value> {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    Json(json!({ "outputs": s.outputs() }))
}

#[derive(Deserialize)]
struct RoutePresetBody {
    preset: String,
    file_channels: usize,
    output: String,
}

/// Cells of a routing-matrix preset for a file with `file_channels` channels onto `output`; the
/// caller puts them into `routing` of a layer.
async fn post_route_preset(State(app): Shared, Json(b): Json<RoutePresetBody>) -> Reply {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    let out = s
        .outputs()
        .into_iter()
        .find(|d| d.key == b.output)
        .ok_or_else(|| Error::Invalid(format!("output {} does not exist", b.output)))?;
    if out.ltc.is_some() {
        return Err(Error::Invalid(format!("output {} carries timecode", out.key)).into());
    }
    let routing = crate::route_presets::cells(&b.preset, b.file_channels, &out.key, out.channels)
        .map_err(Error::Invalid)?;
    Ok(Json(json!({ "preset": b.preset, "routing": routing })))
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
    let report = tokio::task::spawn_blocking(move || {
        with_session(&worker, |s| s.apply_player_outputs(wanted))
    })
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
    /// `cuelist` (default), `cartwall` or `stream`.
    #[serde(default)]
    kind: crate::session::PlayerKind,
}

async fn create_player(State(app): Shared, Json(b): Json<NewPlayer>) -> Reply {
    crate::session::check_player_name(&b.name)?;
    with_session(&app, |s| s.create_player_of(&b.id, &b.name, b.kind))?;
    ok()
}

/// Own web page of a player (edit mode): switch on or off, port, password.
#[derive(Deserialize)]
struct WebBody {
    enabled: Option<bool>,
    /// `null` removes the own port, a number sets it, absent keeps it.
    #[serde(default, deserialize_with = "double_option")]
    port: Option<Option<u16>>,
    /// A string sets the password, `null` removes it, absent keeps it.
    #[serde(default, deserialize_with = "double_option")]
    password: Option<Option<String>>,
}

fn double_option<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

async fn put_web(State(app): Shared, Path(id): Path<String>, Json(b): Json<WebBody>) -> Reply {
    let password = match b.password {
        None => crate::session::PasswordChange::Keep,
        Some(None) => crate::session::PasswordChange::Clear,
        Some(Some(p)) => crate::session::PasswordChange::Set(p),
    };
    // Hashing takes some tens of milliseconds: not on the async thread.
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        with_session(&a, |s| s.set_web(&id, b.enabled, b.port, password))
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    ok()
}

/// Settings of a stream player (edit mode); absent fields stay as they are.
#[derive(Deserialize)]
struct StreamBody {
    url: Option<String>,
    output: Option<String>,
    gain: Option<f32>,
    buffer_ms: Option<u32>,
}

async fn put_stream(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<StreamBody>,
) -> Reply {
    with_session(&app, |s| {
        let mut cfg = s
            .stream_cfg(&id)
            .ok_or_else(|| crate::session::Error::Conflict("this is not a stream player".into()))?;
        if let Some(v) = b.url {
            cfg.url = v.trim().to_string();
        }
        if let Some(v) = b.output {
            cfg.output = v;
        }
        if let Some(v) = b.gain {
            cfg.gain = v;
        }
        if let Some(v) = b.buffer_ms {
            cfg.buffer_ms = v;
        }
        s.set_stream(&id, cfg)
    })?;
    ok()
}

#[derive(Deserialize)]
struct LevelBody {
    gain: f32,
}

/// Level of a stream player, also while it plays and in show mode.
async fn put_stream_level(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<LevelBody>,
) -> Reply {
    with_session(&app, |s| s.set_stream_gain(&id, b.gain))?;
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

/// Decode `files` outside the session lock. When one does not work, the ones decoded for nothing
/// are let go again.
async fn load_files(
    app: &Arc<AppState>,
    clips: Arc<crate::session::ClipCache>,
    files: Vec<String>,
) -> Result<(), Error> {
    let r = tokio::task::spawn_blocking(move || {
        files.iter().try_for_each(|f| clips.load(f).map(|_| ()))
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))?;
    if r.is_err() {
        drop_unused_clips(app);
    }
    r
}

/// Let go of the decoded files that no cue uses.
fn drop_unused_clips(app: &AppState) {
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    s.clips().retain(&s.files_in_use());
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
    load_files(&app, clips, files).await?;
    if let Err(e) = with_session(&app, |s| s.set_cues(&id, b.cues)) {
        drop_unused_clips(&app);
        return Err(e);
    }
    ok()
}

#[derive(Deserialize)]
struct ImportZipQuery {
    /// Name of the ZIP file; the files go to a library folder of this name.
    name: Option<String>,
    /// `append` (default) or `replace` the cues the player has.
    mode: Option<String>,
    /// Audio files of the ZIP that the list does not name are appended too.
    append_unlisted: Option<bool>,
}

/// «Import from ZIP»: the raw ZIP as the body. The audio files go to a library folder named
/// after the ZIP; `audio-files.csv` (Number, Type, Name, File Target) gives the order and names
/// of the cues, without it every audio file becomes a cue in natural order.
async fn import_zip(
    State(app): Shared,
    Path(id): Path<String>,
    Query(q): Query<ImportZipQuery>,
    body: Body,
) -> Result<Response, ApiError> {
    use http_body_util::BodyExt;
    use tokio::io::AsyncWriteExt;
    need_edit(&app)?;
    let replace = match q.mode.as_deref() {
        None | Some("append") => false,
        Some("replace") => true,
        Some(o) => {
            return Err(Error::Invalid(format!("mode: {o:?} is not append or replace")).into())
        }
    };
    let (old_cues, playing, outs) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.import_context(&id)?
    };
    if playing {
        return Err(Error::Conflict("stop the player before importing".into()).into());
    }
    let zip_path = scratch(&app, "import-zip")?;
    let written: Result<(), String> = async {
        let mut file = tokio::fs::File::create(&zip_path)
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
    let library = library_dir(&app);
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let folder = crate::zip_import::folder_name(q.name.as_deref().unwrap_or("import"));
    let append_unlisted = q.append_unlisted.unwrap_or(false);
    let job = {
        let (zip_path, library) = (zip_path.clone(), library.clone());
        tokio::task::spawn_blocking(move || {
            written?;
            import_zip_blocking(&zip_path, &library, &clips, &folder, append_unlisted, &outs)
        })
        .await
        .map_err(|e| Error::Engine(e.to_string()))?
    };
    let _ = tokio::fs::remove_file(&zip_path).await;
    let done = job.map_err(Error::Invalid)?;
    if !replace {
        // the cues that are there are checked again with the new ones: they must be in memory
        load_player_files(&app, &id).await?;
    }
    let mut cues = if replace { Vec::new() } else { old_cues };
    let added = done.cues.len();
    cues.extend(done.cues);
    if let Err(e) = with_session(&app, |s| s.set_cues(&id, cues)) {
        for p in &done.created {
            let _ = tokio::fs::remove_file(p).await;
        }
        return Err(e);
    }
    Ok(Json(json!({
        "ok": true,
        "folder": done.folder,
        "cues_added": added,
        "replaced": replace,
        "files_extracted": done.created.len(),
        "files_reused": done.reused,
        "missing": done.plan.missing,
        "ignored_rows": done.plan.ignored_rows,
        "skipped_types": done.plan.skipped_types,
        "unlisted": done.plan.unlisted,
        "unlisted_appended": append_unlisted,
        "failed": done.failed,
    }))
    .into_response())
}

struct ZipImportDone {
    folder: String,
    cues: Vec<CueDef>,
    created: Vec<std::path::PathBuf>,
    reused: usize,
    plan: crate::zip_import::Plan,
    failed: Vec<String>,
}

/// Scan, plan, unpack and turn the plan into cues of the player's first fitting output.
fn import_zip_blocking(
    zip_path: &std::path::Path,
    library: &std::path::Path,
    clips: &crate::session::ClipCache,
    folder: &str,
    append_unlisted: bool,
    outs: &[OutputDef],
) -> Result<ZipImportDone, String> {
    use crate::zip_import as zi;
    if outs.is_empty() {
        return Err("this player has no output; add one with «Outputs» first".into());
    }
    let scan = zi::scan(zip_path)?;
    let paths: Vec<String> = scan.audio.iter().map(|a| a.0.clone()).collect();
    let plan = zi::plan(&paths, scan.rows.as_deref(), append_unlisted);
    if plan.cues.is_empty() {
        return Err(if scan.audio.is_empty() {
            "the ZIP holds no audio file".into()
        } else {
            "the list names no file of the ZIP".into()
        });
    }
    if plan.cues.len() > crate::session::MAX_CUES {
        return Err(format!("more than {} cues", crate::session::MAX_CUES));
    }
    let mut wanted: Vec<(usize, String)> = Vec::new();
    for (_, p) in &plan.cues {
        if !wanted.iter().any(|w| &w.1 == p) {
            if let Some(a) = scan.audio.iter().find(|a| &a.0 == p) {
                wanted.push((a.1, p.clone()));
            }
        }
    }
    let ex = zi::extract(zip_path, library, folder, &wanted)?;
    let mut cues = Vec::new();
    let mut failed = Vec::new();
    for (name, p) in &plan.cues {
        let lib_name = ex
            .names
            .iter()
            .find(|n| &n.0 == p)
            .map(|n| n.1.clone())
            .unwrap_or_default();
        let clip = match clips.load(&lib_name) {
            Ok(c) => c,
            Err(e) => {
                failed.push(format!("{p}: {e}"));
                continue;
            }
        };
        let out = outs
            .iter()
            .find(|o| o.channels == clip.channels)
            .or_else(|| outs.iter().find(|o| o.channels >= clip.channels));
        let Some(out) = out else {
            failed.push(format!("{p}: no output with {} channels", clip.channels));
            continue;
        };
        // a mono file on a stereo output plays on both sides
        let channels = if clip.channels == 1 && out.channels == 2 {
            json!([0, 0])
        } else {
            Value::Null
        };
        let mut layer = json!({ "file": lib_name, "output": out.key, "gain": 1.0, "mute": false });
        if !channels.is_null() {
            layer["channels"] = channels;
        }
        let layer: crate::session::LayerDef =
            serde_json::from_value(layer).map_err(|e| e.to_string())?;
        cues.push(CueDef {
            name: name.clone(),
            layers: vec![layer],
            ..Default::default()
        });
    }
    if cues.is_empty() {
        for p in &ex.created {
            let _ = std::fs::remove_file(p);
        }
        return Err(format!("no file could be used: {}", failed.join("; ")));
    }
    Ok(ZipImportDone {
        folder: folder.to_string(),
        cues,
        created: ex.created,
        reused: ex.reused,
        plan,
        failed,
    })
}

// ---- As-run log ---------------------------------------------------------------------------------

#[derive(Deserialize)]
struct LogQuery {
    /// `YYYY-MM-DD` (local day), `YYYY-MM-DDTHH:MM:SSZ` or Unix time; default: today.
    from: Option<String>,
    to: Option<String>,
    player: Option<String>,
    /// `json` (default) or `csv`.
    format: Option<String>,
    limit: Option<usize>,
    /// Ask the browser to save the answer as a file.
    download: Option<bool>,
}

/// The as-run log between two points in time, also in show mode.
async fn get_log(State(app): Shared, Query(q): Query<LogQuery>) -> Result<Response, ApiError> {
    use crate::asrun::{csv_row, local_date, now_ms, parse_when, CSV_HEADER};
    let csv = match q.format.as_deref() {
        None | Some("json") => false,
        Some("csv") => true,
        Some(f) => return Err(Error::Invalid(format!("format: {f:?} is not json or csv")).into()),
    };
    let when = |v: &Option<String>, end: bool, name: &str| -> Result<Option<i64>, Error> {
        match v.as_deref().filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(s) => parse_when(s, end)
                .map(Some)
                .ok_or_else(|| Error::Invalid(format!("{name}: {s:?} is not a date or time"))),
        }
    };
    let today = local_date(now_ms());
    let (from, to) = if q.from.is_none() && q.to.is_none() {
        (parse_when(&today, false), parse_when(&today, true))
    } else {
        (when(&q.from, false, "from")?, when(&q.to, true, "to")?)
    };
    let limit = q
        .limit
        .unwrap_or(if csv { 1_000_000 } else { 10_000 })
        .clamp(1, 1_000_000);
    let player = q.player.filter(|p| !p.is_empty());
    let log = app.asrun.clone();
    let (events, truncated) =
        tokio::task::spawn_blocking(move || log.read(from, to, player.as_deref(), limit))
            .await
            .map_err(|e| Error::Engine(e.to_string()))?;
    if csv {
        let mut out = String::from(CSV_HEADER);
        out.push_str("\r\n");
        for v in &events {
            out.push_str(&csv_row(v));
            out.push_str("\r\n");
        }
        return Ok((
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"as-run-log.csv\"".to_string(),
                ),
            ],
            out,
        )
            .into_response());
    }
    let mut r = Json(json!({ "events": events, "truncated": truncated })).into_response();
    if q.download == Some(true) {
        r.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            header::HeaderValue::from_static("attachment; filename=\"as-run-log.json\""),
        );
    }
    Ok(r)
}

async fn get_log_settings(State(app): Shared) -> Json<Value> {
    Json(json!(app.asrun.settings()))
}

#[derive(Deserialize)]
struct LogSettingsBody {
    enabled: Option<bool>,
    retention_days: Option<u32>,
    max_mb: Option<u64>,
    min_free_mb: Option<u64>,
    show_only: Option<bool>,
}

/// Change the as-run log settings (edit mode): on or off, days to keep, size cap, free-space limit.
async fn put_log_settings(
    State(app): Shared,
    Json(b): Json<LogSettingsBody>,
) -> Result<Json<Value>, ApiError> {
    need_edit(&app)?;
    let mut s = app.asrun.settings();
    s.enabled = b.enabled.unwrap_or(s.enabled);
    s.retention_days = b.retention_days.unwrap_or(s.retention_days);
    s.max_mb = b.max_mb.unwrap_or(s.max_mb);
    s.min_free_mb = b.min_free_mb.unwrap_or(s.min_free_mb);
    s.show_only = b.show_only.unwrap_or(s.show_only);
    app.asrun.set_settings(s).map_err(Error::Invalid)?;
    Ok(Json(json!(s)))
}

/// Size, number of entries, oldest and newest day, free space and why the log may be stopped.
async fn get_log_status(State(app): Shared) -> Result<Json<Value>, ApiError> {
    let log = app.asrun.clone();
    let v = tokio::task::spawn_blocking(move || log.status())
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct LogDelete {
    /// Only the days before this one (`YYYY-MM-DD`); default: everything.
    before: Option<String>,
}

/// Delete the log files (edit mode).
async fn delete_log(
    State(app): Shared,
    Query(q): Query<LogDelete>,
) -> Result<Json<Value>, ApiError> {
    need_edit(&app)?;
    if let Some(b) = &q.before {
        if crate::asrun::parse_when(b, false).is_none() || b.len() != 10 {
            return Err(Error::Invalid(format!("before: {b:?} is not YYYY-MM-DD")).into());
        }
    }
    let log = app.asrun.clone();
    let n = tokio::task::spawn_blocking(move || log.delete(q.before.as_deref()))
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "deleted_files": n })))
}

/// The last warnings and errors of the program (in memory, newest last).
async fn get_log_events() -> Json<Value> {
    Json(json!({ "events": crate::asrun::recent_problems() }))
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
    load_files(&app, clips, files).await?;
    if let Err(e) = with_session(&app, |s| s.set_banks(&id, b.banks)) {
        drop_unused_clips(&app);
        return Err(e);
    }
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

/// The answer of Go and Play: `{voice, state}`; `state` is `started`, or `loading` when the files of a
/// «Save memory» cue are decoded first (`voice` is then null; the cue starts as soon as it is ready).
fn started_json(s: crate::session::Started) -> Value {
    match s {
        crate::session::Started::Voice(v) => json!({ "voice": v, "state": "started" }),
        crate::session::Started::Loading => json!({ "voice": null, "state": "loading" }),
    }
}

/// Go: start the standby cue and move the standby to the next one.
async fn go(State(app): Shared, Path(id): Path<String>) -> Reply {
    let started = with_session(&app, |s| s.start_checked(&id, None, true))?;
    Ok(Json(started_json(started)))
}

/// Play: start cue `cue` (or the standby cue) without moving the standby.
async fn play(State(app): Shared, Path(id): Path<String>, body: Option<Json<CueRef>>) -> Reply {
    let cue = body_or_default(body).await.cue;
    let started = with_session(&app, |s| s.start_checked(&id, cue, false))?;
    Ok(Json(started_json(started)))
}

async fn pause(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.pause(&id))?;
    ok()
}

async fn resume(State(app): Shared, Path(id): Path<String>) -> Reply {
    with_session(&app, |s| s.resume(&id))?;
    ok()
}

/// Stop one cue; the other running cues play on (show mode allowed).
async fn stop_cue(State(app): Shared, Path((id, index)): Path<(String, usize)>) -> Reply {
    with_session(&app, |s| s.stop_cue(&id, index))?;
    app.publish_state();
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
    Json(serde_json::to_value(s.export_show().without_secrets()).unwrap_or_default())
}

/// Load a show (edit mode, nothing playing). The files must be in the library.
async fn put_show(State(app): Shared, Json(show): Json<crate::session::ShowFile>) -> Reply {
    import_show(&app, show).await
}

/// Decode the files, then load the show like an Apply.
async fn import_show(app: &Arc<AppState>, show: crate::session::ShowFile) -> Reply {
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

// ---- Configuration export and import (V10) ---------------------------------------

/// The whole configuration as one JSON document (structure and file references, no audio, no
/// secrets). Edit mode only, like save and load.
async fn config_export(State(app): Shared) -> Reply {
    need_edit(&app)?;
    let (show, dir) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        (
            s.export_show().without_secrets(),
            s.clips().dir().to_path_buf(),
        )
    };
    let doc = tokio::task::spawn_blocking(move || crate::config_io::export_doc(show, &dir))
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    Ok(Json(serde_json::to_value(doc).unwrap_or_default()))
}

#[derive(Deserialize)]
struct ImportQuery {
    /// `1`: a changed checksum does not stop the import.
    ignore_checksum: Option<u8>,
}

/// Missing or changed files stop an import: 409 with the names, nothing changes.
fn file_problems(report: crate::config_io::FileReport) -> Option<Response> {
    if report.missing.is_empty() && report.mismatch.is_empty() {
        return None;
    }
    Some(
        (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "The library does not match the configuration",
                "missing": report.missing,
                "mismatch": report.mismatch,
            })),
        )
            .into_response(),
    )
}

async fn config_import(
    State(app): Shared,
    axum::extract::Query(q): axum::extract::Query<ImportQuery>,
    Json(doc): Json<Value>,
) -> Result<Response, ApiError> {
    need_edit(&app)?;
    let (show, refs) = crate::config_io::parse_doc(doc)?;
    let dir = library_dir(&app);
    let needed = show.files();
    let checksums = q.ignore_checksum != Some(1);
    let report = {
        let (needed, refs) = (needed.clone(), refs.clone());
        tokio::task::spawn_blocking(move || {
            crate::config_io::check_files(&dir, &needed, &refs, checksums)
        })
        .await
        .map_err(|e| Error::Engine(e.to_string()))?
    };
    if let Some(r) = file_problems(report) {
        return Ok(r);
    }
    let _ = import_show(&app, show).await?;
    Ok(Json(json!({ "ok": true, "files": needed.len() })).into_response())
}

/// A scratch file in the library's hidden upload directory.
fn scratch(app: &AppState, what: &str) -> Result<std::path::PathBuf, Error> {
    let dir = crate::config_io::uploads_dir(&library_dir(app))
        .map_err(|e| Error::Engine(e.to_string()))?;
    Ok(dir.join(format!("{what}-{}.zip", uuid::Uuid::new_v4())))
}

/// The package: `config.json` and `audio/<name>` for every used file, streamed from a scratch
/// file that is already unlinked.
async fn package_export(State(app): Shared) -> Result<Response, ApiError> {
    need_edit(&app)?;
    let (show, dir) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        (
            s.export_show().without_secrets(),
            s.clips().dir().to_path_buf(),
        )
    };
    let out = scratch(&app, "package")?;
    let target = out.clone();
    tokio::task::spawn_blocking(move || {
        let doc = crate::config_io::export_doc(show, &dir);
        if let Some(missing) = doc.files.iter().find(|f| f.sha256.is_empty()) {
            return Err(format!("{} is missing in the library", missing.name));
        }
        crate::config_io::build_package(&doc, &dir, &target)
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))?
    .map_err(|e| {
        let _ = std::fs::remove_file(&out);
        Error::Conflict(e)
    })?;
    let file = tokio::fs::File::open(&out)
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    let _ = tokio::fs::remove_file(&out).await;
    let stream = tokio_util::io::ReaderStream::with_capacity(file, 1 << 20);
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"show.zip\"".to_string(),
            ),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

#[derive(Deserialize)]
struct PackageQuery {
    /// `rename`: a file with the same name and other content is stored under a free name.
    on_conflict: Option<String>,
}

/// Import a package: the raw ZIP as the body.
async fn package_import(
    State(app): Shared,
    axum::extract::Query(q): axum::extract::Query<PackageQuery>,
    body: Body,
) -> Result<Response, ApiError> {
    use http_body_util::BodyExt;
    use tokio::io::AsyncWriteExt;
    need_edit(&app)?;
    let rename = match q.on_conflict.as_deref() {
        None | Some("fail") => false,
        Some("rename") => true,
        Some(o) => {
            return Err(Error::Invalid(format!("on_conflict: {o:?} is not fail or rename")).into())
        }
    };
    let zip_path = scratch(&app, "import")?;
    let written: Result<(), String> = async {
        let mut file = tokio::fs::File::create(&zip_path)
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
    let library = library_dir(&app);
    let extracted = {
        let (zip_path, library) = (zip_path.clone(), library.clone());
        tokio::task::spawn_blocking(move || {
            written.map_err(crate::config_io::PackageError::Invalid)?;
            crate::config_io::extract_package(&zip_path, &library, rename)
        })
        .await
        .map_err(|e| Error::Engine(e.to_string()))?
    };
    let _ = tokio::fs::remove_file(&zip_path).await;
    let extracted = match extracted {
        Ok(e) => e,
        Err(crate::config_io::PackageError::Invalid(m)) => return Err(Error::Invalid(m).into()),
        Err(crate::config_io::PackageError::Conflicts(names)) => {
            return Ok((
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "files with the same name and other content are in the library",
                    "conflicts": names,
                })),
            )
                .into_response())
        }
    };
    let show = extracted.show.clone().unwrap_or_else(|| unreachable!());
    match import_show(&app, show).await {
        Ok(_) => Ok(Json(json!({
            "ok": true,
            "stored": extracted.created.len(),
            "skipped": extracted.skipped,
            "renamed": extracted.renamed,
        }))
        .into_response()),
        Err(e) => {
            for p in &extracted.created {
                let _ = tokio::fs::remove_file(p).await;
            }
            Err(e)
        }
    }
}

// ---- Preview listening (PFL) -----------------------------------------------------

/// WHEP through the web port: the browser asks `POST /api/v1/whep/<stream path>` here and we pass the SDP
/// to the built-in MediaMTX on this machine. So the browser needs no second TCP port, and the page may sit
/// behind a reverse proxy or an HTTPS front (the audio itself still runs over UDP, WebRTC).
async fn whep_proxy(
    State(app): Shared,
    Path(path): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let segments: Vec<&str> = path.split('/').collect();
    let clean = (1..=4).contains(&segments.len())
        && segments.iter().all(|s| {
            (1..=80).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    if !clean || body.len() > 64 * 1024 {
        return (StatusCode::BAD_REQUEST, "bad WHEP request").into_response();
    }
    if !app.mediamtx_builtin {
        return (
            StatusCode::NOT_FOUND,
            "no built-in MediaMTX: use PREVIEW_WHEP_URL",
        )
            .into_response();
    }
    let base = format!("http://127.0.0.1:{}", app.previews.whep_port());
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/sdp")
        .to_string();
    let (status, ctype, out) =
        tokio::task::spawn_blocking(move || whep_forward(&base, &path, &ct, &body))
            .await
            .unwrap_or((503, None, Vec::new()));
    let mut r =
        Response::builder().status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY));
    if let Some(c) = ctype {
        r = r.header(header::CONTENT_TYPE, c);
    }
    r.body(Body::from(out))
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

/// POST the offer to `<base>/<path>/whep`; (status, content type, body). A MediaMTX that is not (yet) there
/// answers 503, which the browser retries for a moment like the 404 of a stream that has not arrived yet.
fn whep_forward(
    base: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
) -> (u16, Option<String>, Vec<u8>) {
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    let reply = match agent
        .post(&format!("{base}/{path}/whep"))
        .set("Content-Type", content_type)
        .send_bytes(body)
    {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(_) => return (503, None, Vec::new()),
    };
    let status = reply.status();
    let ctype = Some(reply.content_type().to_string());
    let mut out = Vec::new();
    let _ = reply.into_reader().take(256 * 1024).read_to_end(&mut out);
    (status, ctype, out)
}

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
    gain: Option<f32>,
    #[serde(flatten)]
    range: PreviewRange,
    /// Listen to one channel (0-based) on both ears instead of the downmix.
    channel: Option<usize>,
    /// Listen to the sum of these channels (0-based) on both ears instead of the downmix.
    channels: Option<Vec<usize>>,
    /// Start this many frames into the range.
    #[serde(default)]
    offset: usize,
}

/// The part of a file that is played, with its fades and level curve.
#[derive(Deserialize)]
struct PreviewRange {
    in_frame: Option<usize>,
    out_frame: Option<usize>,
    #[serde(default)]
    fade_in_ms: u32,
    #[serde(default)]
    fade_out_ms: u32,
    #[serde(default)]
    curve: crate::model::Curve,
    /// Gain envelope of the layer (same points as `env` of a layer): the preview follows it.
    #[serde(default)]
    env: Vec<crate::session::EnvKey>,
    /// Repeat this part of the range (absent: play to the end of the range once).
    #[serde(rename = "loop")]
    lp: Option<PreviewLoop>,
}

/// Frames of the file.
#[derive(Deserialize)]
struct PreviewLoop {
    from: usize,
    to: usize,
}

impl PreviewRange {
    /// Checked; without `out_frame` the range ends with the file (`frames` long).
    fn check(&self, frames: usize) -> Result<crate::preview::Range, Error> {
        if self.fade_in_ms > crate::session::MAX_FADE_MS
            || self.fade_out_ms > crate::session::MAX_FADE_MS
        {
            return Err(Error::Invalid("fades are at most 10000 ms".into()));
        }
        let (a, z) = (self.in_frame.unwrap_or(0), self.out_frame.unwrap_or(frames));
        if a >= z || z > frames {
            return Err(Error::Invalid(format!(
                "range {a}..{z} does not fit {frames} frames"
            )));
        }
        crate::session::Session::check_env(&self.env, z - a)?;
        Ok(crate::preview::Range {
            in_frame: a,
            out_frame: z,
            fade_in: self.fade_in_ms * 48,
            fade_out: self.fade_out_ms * 48,
            curve: self.curve,
            env: self.env.iter().map(|k| (k.frame, k.db)).collect(),
            lp: self.lp.as_ref().map(|l| (l.from, l.to)),
        })
    }
}

/// The channels to listen to as a set of bits.
fn listen_to(list: &[usize], channels: usize) -> Result<u64, Error> {
    if list.is_empty() || list.iter().any(|c| *c >= channels) {
        return Err(Error::Invalid(format!(
            "channels: 0 to {}, at least one",
            channels.saturating_sub(1)
        )));
    }
    Ok(list.iter().fold(0, |m, c| m | 1 << c))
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
    let r = b.range.check(clip.frames)?;
    let only = match (&b.channels, b.channel) {
        (Some(list), _) => Some(listen_to(list, clip.channels)?),
        // a channel that the file does not have: the downmix, as before
        (None, Some(c)) if c < clip.channels => Some(1 << c),
        _ => None,
    };
    let mut spec = crate::preview::PreviewSpec {
        clip,
        in_frame: r.in_frame,
        out_frame: r.out_frame,
        gain,
        fade_in: r.fade_in,
        fade_out: r.fade_out,
        curve: r.curve,
        env: r.env,
        only,
        offset: b.offset,
        lp: None,
    };
    spec.set_loop(r.lp)?;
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
    /// And these outputs (keys), as they go out: the stereo downmix of the output.
    #[serde(default)]
    outputs: Vec<String>,
}

/// Who listens: browsers now, and per player how many.
async fn monitor_info(State(app): Shared) -> Json<Value> {
    let (n, per, outs) = app.previews.listeners_all();
    let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
    let players: serde_json::Map<String, Value> = s
        .groups()
        .into_iter()
        .map(|(id, g)| (id, json!(per[usize::from(g)])))
        .collect();
    let outputs: serde_json::Map<String, Value> = s
        .outputs()
        .into_iter()
        .filter_map(|o| {
            s.output_slot(&o.key)
                .ok()
                .map(|sl| (o.key, json!(outs[sl])))
        })
        .collect();
    Json(json!({ "listeners": n, "players": players, "outputs": outputs }))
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
        for key in &b.outputs {
            wanted.outputs[s.output_slot(key)?] = true;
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
    load_player_files(&app, &id).await?;
    with_session(&app, |s| s.set_panning(&id, b.mode))?;
    ok()
}

/// Decode every file of the player's cues (outside the session lock): a change that checks the cues
/// against their files needs them in memory, also with «Save memory».
async fn load_player_files(app: &AppState, id: &str) -> Result<(), ApiError> {
    let (clips, files) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        (s.clips().clone(), s.player_files(id)?)
    };
    tokio::task::spawn_blocking(move || files.iter().try_for_each(|f| clips.load(f).map(|_| ())))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(())
}

#[derive(Deserialize)]
struct SaveMemoryBody {
    on: bool,
    /// Cues kept in memory (the standby cue and the ones after it), 1 to 64; default 3.
    window: Option<u8>,
}

/// «Save memory» of a cue-list player (edit mode).
async fn put_save_memory(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<SaveMemoryBody>,
) -> Reply {
    with_session(&app, |s| s.set_save_memory(&id, b.on, b.window))?;
    if !b.on {
        // the cues play like those of any player again: everything must be in memory
        load_player_files(&app, &id).await?;
    }
    app.publish_state();
    ok()
}

/// «Repeat list» of a cue-list player (edit mode).
/// The order of the players {ids:[…]} every player once (edit mode); display order only.
#[derive(Deserialize)]
struct OrderBody {
    ids: Vec<String>,
}

async fn put_order(State(app): Shared, Json(b): Json<OrderBody>) -> Reply {
    with_session(&app, |s| s.set_order(&b.ids))?;
    app.publish_state();
    ok()
}

#[derive(Deserialize)]
struct CuePointBody {
    /// The cue (default: the standby cue).
    cue: Option<usize>,
    /// Frames into the cue; `null` clears the cue point.
    position: Option<u64>,
}

/// Where Play starts the cue and where Stop returns to (show mode allowed).
async fn put_cue_point(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<CuePointBody>,
) -> Reply {
    with_session(&app, |s| s.set_cue_point(&id, b.cue, b.position))?;
    app.publish_state();
    ok()
}

async fn put_repeat(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<LiveMuteBody>,
) -> Reply {
    with_session(&app, |s| s.set_repeat(&id, b.on))?;
    app.publish_state();
    ok()
}

async fn put_auto_continue(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<LiveMuteBody>,
) -> Reply {
    with_session(&app, |s| s.set_auto_continue(&id, b.on))?;
    app.publish_state();
    ok()
}

/// Fader Start of a cue-list player (NMOS IS-07) {enabled, url, source_id, on_open, on_close, threshold} (edit mode).
async fn put_fader(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<crate::events::FaderCfg>,
) -> Reply {
    with_session(&app, |s| s.set_fader(&id, b))?;
    app.publish_state();
    ok()
}

/// Fader Start of one cartwall pad {enabled, source, url, source_id, threshold, tsl_*, on_open: start | none,
/// on_close: fade | stop | none (default fade)} (edit mode).
async fn put_pad_fader(
    State(app): Shared,
    Path((id, bank, index)): Path<(String, usize, usize)>,
    Json(v): Json<Value>,
) -> Reply {
    let has_close = v.get("on_close").is_some();
    let mut cfg: crate::events::FaderCfg =
        serde_json::from_value(v).map_err(|e| Error::Invalid(e.to_string()))?;
    if !has_close {
        cfg.on_close = crate::events::OnClose::Fade;
    }
    with_session(&app, |s| s.set_pad_fader(&id, bank, index, cfg))?;
    ok()
}

/// Fader Start of all players and pads: setting and connection status.
async fn get_faders(State(app): Shared) -> Json<Value> {
    let status = app.faders.status();
    let (list, pads): (Vec<Value>, Vec<Value>) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        let players = s
            .fader_players()
            .into_iter()
            .map(|(id, cfg)| {
                let st = status.get(&id).cloned().unwrap_or_default();
                json!({ "player": id, "config": cfg, "status": st })
            })
            .collect();
        let pads = s
            .fader_pads()
            .into_iter()
            .map(|(fid, bank, index, cfg)| {
                let st = status.get(&fid).cloned().unwrap_or_default();
                let player = crate::session::parse_pad_fader_id(&fid)
                    .map(|p| p.0)
                    .unwrap_or_default();
                json!({ "player": player, "bank": bank, "index": index, "config": cfg, "status": st })
            })
            .collect();
        (players, pads)
    };
    Json(json!({ "players": list, "pads": pads }))
}

/// `?surface=<console name>`: only what this console may see.
#[derive(Deserialize)]
struct PanelQuery {
    surface: Option<String>,
}

/// Offer a player to the control surface (Fairlight console) {enabled, label?, order?} (edit mode).
async fn put_panel(
    State(app): Shared,
    Path(id): Path<String>,
    Json(b): Json<crate::session::PanelCfg>,
) -> Reply {
    with_session(&app, |s| s.set_panel(&id, b))?;
    app.publish_state();
    ok()
}

/// The players offered to the control surface, in the order of the console.
async fn get_panel_players(
    State(app): Shared,
    Query(q): Query<PanelQuery>,
) -> Result<Json<Value>, ApiError> {
    let list = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.panel_players(q.surface.as_deref())
    };
    Ok(Json(json!({ "players": list })))
}

/// The cues (or pads) of one such player with their state, for the console display.
async fn get_panel_cues(
    State(app): Shared,
    Path(id): Path<String>,
    Query(q): Query<PanelQuery>,
) -> Reply {
    let c = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.panel_content(&id, q.surface.as_deref())
    }?;
    Ok(Json(serde_json::to_value(c).unwrap_or_default()))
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

/// «LTC stumm»: silences the main LTC output (also in show mode).
async fn put_ltc_mute(State(app): Shared, Json(b): Json<LiveMuteBody>) -> Reply {
    with_session(&app, |s| s.set_ltc_mute(b.on))?;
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

/// The reference preset (ITU-R BS.775), whatever is stored: the Downmix dialog compares with it.
async fn get_downmix_reference() -> Json<Value> {
    Json(serde_json::to_value(crate::downmix::defaults()).unwrap_or_default())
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

#[derive(Deserialize)]
struct PreviewGainBody {
    /// Linear level, 0 to 16.
    gain: f32,
}

/// Change the level of a running preview (the editor's level field follows live).
async fn preview_gain(
    State(app): Shared,
    Path(session): Path<String>,
    Json(b): Json<PreviewGainBody>,
) -> Reply {
    app.previews.set_gain(&session, b.gain)?;
    ok()
}

/// Change range, fades, level curve and loop of a running preview (the editor's handles move).
async fn preview_range(
    State(app): Shared,
    Path(session): Path<String>,
    Json(b): Json<PreviewRange>,
) -> Reply {
    let frames = app.previews.file_frames(&session)?;
    app.previews.set_range(&session, b.check(frames)?)?;
    ok()
}

#[derive(Deserialize)]
struct PreviewChannels {
    /// 0-based; `null`: the downmix of the whole file.
    channels: Option<Vec<usize>>,
}

/// Listen to other channels of the file without a new stream.
async fn preview_channels(
    State(app): Shared,
    Path(session): Path<String>,
    Json(b): Json<PreviewChannels>,
) -> Reply {
    let n = app.previews.file_channels(&session)?;
    let only = b.channels.map(|l| listen_to(&l, n)).transpose()?;
    app.previews.set_channels(&session, only)?;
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
    /// Only this channel of the file (0-based) for the envelope (default: all channels together).
    channel: Option<usize>,
}

/// One pass over a whole file at a time: several at once would only fight for the CPU.
async fn analysis_turn() -> Option<tokio::sync::OwnedSemaphorePermit> {
    static TURN: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(1)));
    TURN.clone().acquire_owned().await.ok()
}

struct FileAnalysis {
    channels: usize,
    frames: usize,
    envelope: Vec<[f32; 2]>,
    stats: Option<crate::analysis::Stats>,
}

/// The header of a library file that is not in memory, for [`crate::decode::stream`].
fn stream_info(path: &std::path::Path, name: &str) -> Result<crate::decode::Info, Error> {
    let info = crate::decode::info(path).map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
    if (1..=crate::model::MAX_CHANNELS).contains(&info.channels) {
        Ok(info)
    } else {
        Err(Error::Invalid(format!(
            "{name}: channel count {} not supported",
            info.channels
        )))
    }
}

/// A file that a cue holds in memory is read there, any other one is read from the disk block by
/// block and never loaded: a waveform must not cost more memory the longer the file is.
fn analyze_file(
    clips: &crate::session::ClipCache,
    q: &AnalysisQuery,
    stats: bool,
) -> Result<FileAnalysis, Error> {
    use crate::analysis;
    let (from, buckets) = (q.from.unwrap_or(0), q.buckets.unwrap_or(1000));
    if let Some(clip) = clips.get(&q.file) {
        let to = q.to.unwrap_or(clip.frames);
        return Ok(FileAnalysis {
            channels: clip.channels,
            frames: clip.frames,
            envelope: analysis::envelope_of(&clip, q.channel, from, to, buckets),
            stats: if stats {
                Some(clips.measure(&q.file, || Ok::<_, Error>(analysis::analyze(&clip)))?)
            } else {
                None
            },
        });
    }
    let path = clips.dir().join(&q.file);
    let info = stream_info(&path, &q.file)?;
    let (channels, frames) = (info.channels, info.frames_48k() as usize);
    let to = q.to.unwrap_or(frames);
    let mut envelope =
        analysis::EnvelopeStream::new(channels, q.channel, frames, from, to, buckets);
    let failed = |e: String| Error::Invalid(format!("{}: {e}", q.file));
    let mut measured = None;
    if stats {
        // both in one pass, when the numbers are not known yet
        measured = Some(clips.measure(&q.file, || {
            let mut meter = analysis::Meter::new(channels);
            crate::decode::stream(&path, &info, |s| {
                envelope.feed(s);
                meter.feed(s);
                true
            })
            .map_err(failed)?;
            Ok::<_, Error>(meter.finish())
        })?);
    }
    if !envelope.done() {
        crate::decode::stream(&path, &info, |s| {
            envelope.feed(s);
            !envelope.done()
        })
        .map_err(failed)?;
    }
    Ok(FileAnalysis {
        channels,
        frames,
        envelope: envelope.finish(),
        stats: measured,
    })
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
    let stats = q.stats == Some(1);
    let name = q.file.clone();
    crate::session::ClipCache::check_name(&name)?;
    // the picture of a file in memory is quick, everything else waits for its turn
    let turn = if stats || clips.get(&name).is_none() {
        Some(analysis_turn().await)
    } else {
        None
    };
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let _turn = turn; // kept until the work is done, also when the browser is gone
        let a = analyze_file(&clips, &q, stats)?;
        let mut v = json!({
            "file": q.file,
            "channels": a.channels,
            "frames": a.frames,
            "duration": a.frames as f64 / 48_000.0,
            "from": q.from.unwrap_or(0).min(a.frames),
            "to": q.to.unwrap_or(a.frames).min(a.frames),
            "envelope": a.envelope,
        });
        if let Some(st) = a.stats {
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

#[derive(Deserialize)]
struct MarkersQuery {
    file: String,
}

#[derive(Deserialize)]
struct GridBody {
    /// `null` removes the grid.
    grid: Option<crate::markers::Grid>,
}

#[derive(Deserialize)]
struct MarkersBody {
    markers: Vec<crate::markers::Marker>,
}

/// Body of `POST /export`: one layer as the editor shows it (see `LayerDef`), without output,
/// routing and pan, plus what to do with the result.
#[derive(Deserialize)]
struct ExportBody {
    file: String,
    #[serde(default)]
    in_frame: Option<usize>,
    #[serde(default)]
    out_frame: Option<usize>,
    #[serde(default)]
    fade_in_ms: u32,
    #[serde(default)]
    fade_out_ms: u32,
    #[serde(default)]
    curve: crate::model::Curve,
    #[serde(default)]
    channels: Option<Vec<u8>>,
    #[serde(default)]
    env: Vec<crate::session::EnvKey>,
    /// Layer level, linear (default 1).
    #[serde(default = "export_one")]
    gain: f32,
    #[serde(default)]
    format: crate::export::Format,
    /// `download` (the WAV file as the answer) or `library` (stored in the library).
    target: String,
    /// File name of the result (`.wav` is added); default: the source name plus `-edit`.
    #[serde(default)]
    name: Option<String>,
    /// Replace an existing library file of that name (not one that cues use).
    #[serde(default)]
    overwrite: bool,
}

fn export_one() -> f32 {
    1.0
}

/// A file name of the result: a relative path in the library, ending in `.wav`, no hidden parts.
fn export_name(body: &ExportBody) -> Result<String, Error> {
    let raw = match &body.name {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => {
            let stem = std::path::Path::new(&body.file)
                .with_extension("")
                .to_string_lossy()
                .into_owned();
            format!("{stem}-edit")
        }
    };
    let name = if raw.to_ascii_lowercase().ends_with(".wav") {
        raw
    } else {
        format!("{raw}.wav")
    };
    crate::session::ClipCache::check_name(&name)?;
    if name.split('/').any(|p| p.starts_with('.')) || name.contains('\\') {
        return Err(Error::Invalid(format!("file name {name:?} is not allowed")));
    }
    Ok(name)
}

/// Render one layer to a WAV file: `target: download` answers with the file, `target: library`
/// stores it in the library (edit mode, never over a file that cues use). The original is not
/// changed.
async fn post_export(State(app): Shared, Json(b): Json<ExportBody>) -> Result<Response, ApiError> {
    use crate::session::{ClipCache, MAX_ENV_KEYS, MAX_FADE_MS};
    let to_library = match b.target.as_str() {
        "library" => true,
        "download" => false,
        _ => return Err(Error::Invalid("target: download or library".into()).into()),
    };
    if to_library {
        need_edit(&app)?;
    }
    ClipCache::check_name(&b.file)?;
    let name = export_name(&b)?;
    if b.fade_in_ms > MAX_FADE_MS || b.fade_out_ms > MAX_FADE_MS {
        return Err(Error::Invalid(format!("fades are at most {MAX_FADE_MS} ms")).into());
    }
    if !b.gain.is_finite() || !(0.0..=16.0).contains(&b.gain) {
        return Err(Error::Invalid("gain: 0 to 16 (linear)".into()).into());
    }
    if b.env.len() > MAX_ENV_KEYS {
        return Err(Error::Invalid(format!(
            "the gain envelope takes at most {MAX_ENV_KEYS} points"
        ))
        .into());
    }
    let (clips, library) = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        (s.clips().clone(), s.clips().dir().to_path_buf())
    };
    let target = library.join(&name);
    let _guard = if to_library {
        let g = UploadGuard::take(&name)?;
        if tokio::fs::try_exists(&target).await.unwrap_or(false) {
            if !b.overwrite {
                return Err(Error::Conflict(format!(
                    "{name} exists already: choose another name or allow replacing it"
                ))
                .into());
            }
            refuse_replacing_a_used_file(&app, &name, &target).await?;
        }
        Some(g)
    } else {
        None
    };
    let scratch = crate::config_io::uploads_dir(&library)
        .map_err(|e| Error::Engine(e.to_string()))?
        .join(format!("export-{}.wav", uuid::Uuid::new_v4()));
    let out = scratch.clone();
    let format = b.format;
    let res = tokio::task::spawn_blocking(move || -> Result<(), Error> {
        let path = clips.dir().join(&b.file);
        let (clip, stream) = match clips.get(&b.file) {
            Some(c) => (c, None),
            None => {
                // not in memory: the samples are read from the disk while the result is written
                let info = stream_info(&path, &b.file)?;
                let shape = crate::model::Clip {
                    channels: info.channels,
                    frames: info.frames_48k() as usize,
                    data: Vec::new(),
                };
                (Arc::new(shape), Some(info))
            }
        };
        let mut l = crate::export::layer(clip.clone());
        l.in_frame = b.in_frame.unwrap_or(0);
        l.out_frame = b.out_frame.unwrap_or(clip.frames);
        if l.in_frame > l.out_frame || l.out_frame > clip.frames {
            return Err(Error::Invalid(format!(
                "{}: the range {}..{} is outside the file ({} frames)",
                b.file, l.in_frame, l.out_frame, clip.frames
            )));
        }
        if let Some(c) = &b.channels {
            if c.is_empty() || c.iter().any(|&i| usize::from(i) >= clip.channels) {
                return Err(Error::Invalid(format!(
                    "{}: channels {:?} do not exist in the file ({} channels)",
                    b.file, c, clip.channels
                )));
            }
        }
        crate::session::Session::check_env(&b.env, l.len())?;
        l.channels = b.channels;
        l.gain = b.gain;
        l.fade_in = b.fade_in_ms.saturating_mul(48);
        l.fade_out = b.fade_out_ms.saturating_mul(48);
        l.curve = b.curve;
        l.env = b.env.iter().map(|k| (k.frame, k.db)).collect();
        match &stream {
            None => crate::export::write_wav(&l, format, &out),
            Some(info) => crate::export::write_wav_from(&l, format, &out, |sink| {
                crate::decode::stream(&path, info, sink)
            }),
        }
        .map_err(Error::Invalid)
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))?;
    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&scratch).await;
        return Err(e.into());
    }
    if to_library {
        if let Err(e) = refuse_replacing_a_used_file(&app, &name, &target).await {
            let _ = tokio::fs::remove_file(&scratch).await;
            return Err(e);
        }
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
        }
        tokio::fs::rename(&scratch, &target)
            .await
            .map_err(|e| Error::Engine(e.to_string()))?;
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().forget(&name);
        return Ok(Json(json!({ "ok": true, "name": name })).into_response());
    }
    let file = tokio::fs::File::open(&scratch)
        .await
        .map_err(|e| Error::Engine(e.to_string()))?;
    let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    let _ = tokio::fs::remove_file(&scratch).await; // the open handle keeps the data
    let base: String = name
        .rsplit('/')
        .next()
        .unwrap_or("export.wav")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stream = tokio_util::io::ReaderStream::with_capacity(file, 1 << 20);
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{base}\""),
            ),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

/// Frames (48 kHz) of a library file without decoding it.
fn file_frames(dir: &std::path::Path, name: &str) -> Result<u64, Error> {
    crate::session::ClipCache::check_name(name)?;
    let path = dir.join(name);
    crate::decode::info(&path)
        .map(|i| i.frames_48k())
        .map_err(|_| Error::NotFound(name.to_string()))
}

/// The markers of a file: `{file, frames, markers:[{position, name}]}`.
async fn get_markers(State(app): Shared, Query(q): Query<MarkersQuery>) -> Reply {
    let dir = library_dir(&app);
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let frames = file_frames(&dir, &q.file)?;
        let markers = crate::markers::load(&dir, &q.file, frames);
        let grid = crate::markers::load_grid(&dir, &q.file, frames);
        Ok(json!({ "file": q.file, "frames": frames, "markers": markers, "grid": grid }))
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

/// Replace the markers of a file (edit mode, like every change of the library).
async fn put_markers(
    State(app): Shared,
    Query(q): Query<MarkersQuery>,
    Json(b): Json<MarkersBody>,
) -> Reply {
    need_edit(&app)?;
    let dir = library_dir(&app);
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let frames = file_frames(&dir, &q.file)?;
        let markers = crate::markers::check(b.markers, frames).map_err(Error::Invalid)?;
        crate::markers::save(&dir, &q.file, frames, &markers)
            .map_err(|e| Error::Engine(e.to_string()))?;
        let grid = crate::markers::load_grid(&dir, &q.file, frames);
        Ok(json!({ "file": q.file, "frames": frames, "markers": markers, "grid": grid }))
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

/// Set or remove the beat grid of a file (edit mode); the markers stay.
async fn put_grid(
    State(app): Shared,
    Query(q): Query<MarkersQuery>,
    Json(b): Json<GridBody>,
) -> Reply {
    need_edit(&app)?;
    let dir = library_dir(&app);
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let frames = file_frames(&dir, &q.file)?;
        let grid = match b.grid {
            Some(g) => Some(crate::markers::check_grid(g, frames).map_err(Error::Invalid)?),
            None => None,
        };
        crate::markers::save_grid(&dir, &q.file, frames, grid)
            .map_err(|e| Error::Engine(e.to_string()))?;
        Ok(json!({ "file": q.file, "frames": frames, "grid": grid }))
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ChannelsBody {
    /// `null` removes the layout.
    layout: Option<crate::channels::Layout>,
}

/// What the header of a file says about its channels: the layout stored for it, and a suggestion that
/// needs no look at the audio (quick, whatever the size of the file).
fn channels_of_file(dir: &std::path::Path, name: &str) -> Result<Value, Error> {
    file_frames(dir, name)?; // 404 for a file that is not there
    let path = dir.join(name);
    let info = stream_info(&path, name)?;
    let (n, frames) = (info.channels, info.frames_48k());
    let mask = crate::decode::channel_mask(&path);
    let tracks = crate::decode::track_names(&path);
    Ok(json!({
        "file": name, "channels": n, "frames": frames, "mask": mask,
        "layout": crate::markers::load_layout(dir, name, frames, n),
        "suggestion": crate::channels::suggest(n, mask, &tracks, None),
    }))
}

/// The channel layout of a file: names and groups, or `null` with a suggestion.
async fn get_channels(State(app): Shared, Query(q): Query<MarkersQuery>) -> Reply {
    let dir = library_dir(&app);
    let out = tokio::task::spawn_blocking(move || channels_of_file(&dir, &q.file))
        .await
        .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

/// Set or remove the channel layout of a file (edit mode); markers and beat grid stay.
async fn put_channels(
    State(app): Shared,
    Query(q): Query<MarkersQuery>,
    Json(b): Json<ChannelsBody>,
) -> Reply {
    need_edit(&app)?;
    let dir = library_dir(&app);
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let frames = file_frames(&dir, &q.file)?;
        let info = stream_info(&dir.join(&q.file), &q.file)?;
        let layout = b
            .layout
            .map(|l| crate::channels::check(l, info.channels))
            .transpose()
            .map_err(Error::Invalid)?;
        crate::markers::save_layout(&dir, &q.file, frames, layout)
            .map_err(|e| Error::Engine(e.to_string()))?;
        channels_of_file(&dir, &q.file)
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

/// One pass over the file for all channels at once: a small waveform, the level and the likeness of
/// neighbours per channel, and the suggestion made from them. Remembered for the last few files.
async fn get_channel_scan(State(app): Shared, Query(q): Query<MarkersQuery>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    crate::session::ClipCache::check_name(&q.file)?;
    let turn = if clips.scan(&q.file).is_none() {
        Some(analysis_turn().await)
    } else {
        None
    };
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let _turn = turn; // kept until the work is done, also when the browser is gone
        let mut v = channels_of_file(clips.dir(), &q.file)?;
        let path = clips.dir().join(&q.file);
        let r = clips.scan_with(&q.file, || {
            if let Some(clip) = clips.get(&q.file) {
                let mut s = crate::channels::Scan::new(clip.channels, clip.frames);
                s.feed(&clip.data);
                return Ok(s.finish());
            }
            let info = stream_info(&path, &q.file)?;
            let mut s = crate::channels::Scan::new(info.channels, info.frames_48k() as usize);
            crate::decode::stream(&path, &info, |x| {
                s.feed(x);
                true
            })
            .map_err(|e| Error::Invalid(format!("{}: {e}", q.file)))?;
            Ok::<_, Error>(s.finish())
        })?;
        let mask = crate::decode::channel_mask(&path);
        let tracks = crate::decode::track_names(&path);
        v["suggestion"] = json!(crate::channels::suggest(
            r.channels,
            mask,
            &tracks,
            Some(&r)
        ));
        v["envelopes"] = json!(r.envelopes);
        v["levels"] = json!(r.levels);
        v["correlation"] = json!(r.correlation);
        Ok(v)
    })
    .await
    .map_err(|e| Error::Engine(e.to_string()))??;
    Ok(Json(out))
}

/// An estimate of the tempo and of a beat place of a file (the first 150 s are analysed). Only an
/// estimate, for steady recorded music; nothing is saved.
async fn post_bpm(State(app): Shared, Query(q): Query<MarkersQuery>) -> Reply {
    let clips = {
        let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clips().clone()
    };
    let dir = library_dir(&app);
    let turn = analysis_turn().await;
    let out = tokio::task::spawn_blocking(move || -> Result<Value, Error> {
        let _turn = turn;
        file_frames(&dir, &q.file)?; // 404 for a file that is not there
        let est = match clips.get(&q.file) {
            Some(clip) => crate::bpm::estimate(&clip),
            None => {
                let path = dir.join(&q.file);
                let info = stream_info(&path, &q.file)?;
                let mut o = crate::bpm::Onsets::new(info.channels);
                crate::decode::stream(&path, &info, |s| o.feed(s))
                    .map_err(|e| Error::Invalid(format!("{}: {e}", q.file)))?;
                crate::bpm::estimate_onsets(o)
            }
        };
        Ok(match est {
            Some(e) => json!({
                "file": q.file,
                "candidates": e.candidates.iter().map(|c| json!({ "bpm": c.bpm, "score": c.score })).collect::<Vec<_>>(),
                "first_beat": e.first_beat,
            }),
            None => json!({ "file": q.file, "candidates": [], "first_beat": null }),
        })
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
            if e.file_name().to_string_lossy().starts_with('.') {
                continue; // hidden: uploads in flight
            }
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
                    // the channel layout of the file (`PUT /channels`), or null
                    "layout": crate::markers::load_layout(root, &name, frames, info.channels),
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

/// Names of uploads running now: the same name twice at once is refused.
static UPLOADING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

struct UploadGuard(String);

impl UploadGuard {
    fn take(name: &str) -> Result<Self, Error> {
        let mut set = UPLOADING.lock().unwrap_or_else(|e| e.into_inner());
        if set.insert(name.to_string()) {
            Ok(Self(name.to_string()))
        } else {
            Err(Error::Conflict(format!("{name} is being uploaded already")))
        }
    }
}

impl Drop for UploadGuard {
    fn drop(&mut self) {
        UPLOADING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// The part file of an upload. It keeps the real file name at its end so that the format is
/// recognised by its extension.
fn part_path(library: &std::path::Path, name: &str) -> std::path::PathBuf {
    library
        .join(crate::config_io::UPLOADS)
        .join(format!("part-{}", name.replace('/', "%2F")))
}

/// `bytes 0-8388607/52428800`
fn parse_content_range(h: &str) -> Option<(u64, u64, u64)> {
    let r = h.trim().strip_prefix("bytes ")?;
    let (range, total) = r.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let (a, b, t) = (a.parse().ok()?, b.parse().ok()?, total.parse().ok()?);
    (a <= b && b < t).then_some((a, b, t))
}

/// Upload: the raw file as the body, in one piece or in chunks (`Content-Range`). Everything is
/// written to the hidden upload directory first; the file moves into the library only after it
/// was analysed, so an aborted or broken upload leaves nothing behind.
/// A file that cues use cannot be replaced: their in and out points and channel choices were
/// made for the old file. Delete the cues' use first, or upload under a new name.
async fn refuse_replacing_a_used_file(
    app: &Arc<AppState>,
    name: &str,
    target: &std::path::Path,
) -> Result<(), ApiError> {
    if !tokio::fs::try_exists(target).await.unwrap_or(false) {
        return Ok(());
    }
    let used = app
        .session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .files_in_use();
    if used.iter().any(|f| f == name) {
        return Err(Error::Conflict(format!(
            "{name} is used by cues and cannot be replaced; upload it under a new name"
        ))
        .into());
    }
    Ok(())
}

async fn put_library(
    State(app): Shared,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    use http_body_util::BodyExt;
    use tokio::io::{AsyncSeekExt, AsyncWriteExt};
    need_edit(&app)?;
    crate::session::ClipCache::check_name(&name)?;
    let library = library_dir(&app);
    let target = library.join(&name);
    if !is_wav(&target) {
        return Err(Error::Invalid(format!(
            "not a supported audio file (allowed: {})",
            crate::decode::EXTENSIONS.join(", ")
        ))
        .into());
    }
    let _guard = UploadGuard::take(&name)?;
    refuse_replacing_a_used_file(&app, &name, &target).await?;
    let range = match headers.get(header::CONTENT_RANGE) {
        Some(h) => Some(
            h.to_str()
                .ok()
                .and_then(parse_content_range)
                .ok_or_else(|| {
                    Error::Invalid("Content-Range: bytes <first>-<last>/<total>".into())
                })?,
        ),
        None => None,
    };
    crate::config_io::uploads_dir(&library).map_err(|e| Error::Engine(e.to_string()))?;
    let part = part_path(&library, &name);
    let have = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let start = range.map_or(0, |r| r.0);
    if range.is_some() && start != 0 && start != have {
        return Ok((
            StatusCode::CONFLICT,
            [(header::CONTENT_RANGE, format!("bytes */{have}"))],
            Json(
                json!({ "error": "the chunk does not follow the data received", "received": have }),
            ),
        )
            .into_response());
    }
    let written: Result<u64, String> = async {
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(start == 0)
            .open(&part)
            .await
            .map_err(|e| e.to_string())?;
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|e| e.to_string())?;
        let mut n = 0u64;
        let mut body = body;
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|e| e.to_string())?;
            if let Some(data) = frame.data_ref() {
                file.write_all(data).await.map_err(|e| e.to_string())?;
                n += data.len() as u64;
            }
        }
        file.flush().await.map_err(|e| e.to_string())?;
        Ok(n)
    }
    .await;
    let n = match written {
        Ok(n) => n,
        Err(e) => {
            // keep what came before this chunk, so the client can resume
            if range.is_some() {
                if let Ok(f) = tokio::fs::OpenOptions::new().write(true).open(&part).await {
                    let _ = f.set_len(start).await;
                }
            } else {
                let _ = tokio::fs::remove_file(&part).await;
            }
            return Err(Error::Invalid(format!("upload interrupted: {e}")).into());
        }
    };
    if let Some((first, last, total)) = range {
        if n != last - first + 1 {
            if let Ok(f) = tokio::fs::OpenOptions::new().write(true).open(&part).await {
                let _ = f.set_len(first).await;
            }
            return Err(Error::Invalid(format!(
                "the chunk has {n} bytes, Content-Range says {}",
                last - first + 1
            ))
            .into());
        }
        if last + 1 < total {
            return Ok((
                StatusCode::ACCEPTED,
                Json(json!({ "received": last + 1, "total": total })),
            )
                .into_response());
        }
    }
    let check = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || {
            crate::decode::info(&part).map_err(|e| format!("not a readable audio file: {e}"))
        })
        .await
        .map_err(|e| Error::Engine(e.to_string()))?
    };
    match check {
        Ok(spec) => {
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| Error::Engine(e.to_string()))?;
            }
            if let Err(e) = refuse_replacing_a_used_file(&app, &name, &target).await {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(e);
            }
            tokio::fs::rename(&part, &target)
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
            let s = app.session.lock().unwrap_or_else(|e| e.into_inner());
            s.clips().forget(&name);
            Ok(Json(
                json!({ "ok": true, "playable": true, "converted": spec.sample_rate != 48_000 }),
            )
            .into_response())
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            Err(Error::Invalid(e).into())
        }
    }
}

/// How much of an upload the server has (for resuming).
async fn upload_state(State(app): Shared, Path(name): Path<String>) -> Reply {
    crate::session::ClipCache::check_name(&name)?;
    let part = part_path(&library_dir(&app), &name);
    let received = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    Ok(Json(json!({ "received": received })))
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
    crate::markers::remove(&library_dir(&app), &name);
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
#[derive(Deserialize)]
struct WsQuery {
    /// The own web page of this player (only for the display of how many pages are open).
    page: Option<String>,
}

async fn ws(
    State(app): Shared,
    axum::extract::Query(q): axum::extract::Query<WsQuery>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| client(app, q.page, socket))
}

async fn client(app: Arc<AppState>, page: Option<String>, mut socket: WebSocket) {
    let _viewer = page
        .filter(|p| p.len() <= 100)
        .map(|p| crate::pages::ViewerGuard::new(&app, &p));
    let mut events = app.events.subscribe();
    let mut control = app.control.tx.subscribe();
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
            // RTP-MIDI and OSC input; what a slow client misses is gone (it is live input)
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
            let viewers = app
                .viewers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let players: Vec<Value> = snap
                .players
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "live_mute": p.live_mute,
                        "monitoring": per[usize::from(p.group)],
                        "viewers": viewers.get(&p.id).copied().unwrap_or(0),
                        "state": p.state,
                        "stream": p.stream,
                        "active": p.active,
                        "timecode": p.timecode.as_ref().map(|t| json!({ "value": t.value, "running": t.running })),
                    })
                })
                .collect();
            (
                changed,
                json!({ "type": "tick", "players": players, "meters": meters, "monitor_listeners": listeners, "sys": crate::sysload::current() }),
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
            "/api/v1/preview": { "get": op("Preview (PFL) availability", false), "post": op("Start the preview of a browser session {session,file,in_frame,out_frame,gain,fade_in_ms,fade_out_ms,curve,env?,loop?,channel?,channels?,offset?}; channel or channels (0-based): only these, summed, mono on both ears; loop {from,to} (frames of the file, inside the range) is played in a circle; env is the gain envelope of the layer ({frame,db} points, frames into the range) and is followed; the answer says where to WHEP-connect", true) },
            "/api/v1/monitor": { "get": op("Browsers that listen to the live playback now, and per player and per output how many", false) },
            "/api/v1/monitor/{session}": { "put": op("Start or change the monitor of a browser session {all?: bool, players?: [id], outputs?: [key]}; players follow the voices of a player, outputs the stereo downmix of an output as it goes out (several add up, a soft limiter keeps the sum below full scale); nothing selected ends it. Answer: WHEP endpoint like the preview; use a session id different from the preview's, keepalive with /preview/{session}/keepalive", true), "delete": op("Stop the monitor", false) },
            "/api/v1/players/{id}/live-mute": { "put": op("«Live stumm» {on}: the player stays off the outputs and is still monitored (works in show mode, always off after a restart)", true), "parameters": id },
            "/api/v1/players/{id}/cue-point": { "put": op("Cue point {cue?, position: frames|null}: where Play starts the cue (default the standby cue) and where Stop returns to; null clears it", true) },
            "/api/v1/players/order": { "put": op("Set the display order of the players {ids:[…]} (every player once, edit mode); stored in the show, the same in the UI, the state and the control surface list", true) },
            "/api/v1/players/{id}/repeat": { "put": op("Repeat the cue list {on}: when the last cue is over (it ends on its own, or Go was pressed on it) the standby goes back to the first cue; nothing starts by itself unless Auto Continue is on too", true), "parameters": id },
            "/api/v1/players/{id}/auto-continue": { "put": op("Auto Continue of a cue-list player {on}: the cues follow each other by themselves (every cue set to `player` that ends on its own is followed by the next one); a cue set to `hold` stops the run", true), "parameters": id },
            "/api/v1/players/{id}/fader-start": { "put": op("Fader Start of a cue-list player over NMOS IS-07 {enabled, url: ws://…, source_id: uuid, on_open: start | go | none, on_close: stop | pause | none, threshold: number events open above it}; edit mode", true), "parameters": id },
            "/api/v1/players/{id}/pads/{bank}/{index}/fader-start": { "put": op("Fader Start of a cartwall pad over NMOS IS-07 or TSL tally {enabled, source: is07 | tsl, url, source_id, threshold, tsl_port, tsl_screen, tsl_index, tsl_lamp, tsl_colour, on_open: start | none, on_close: fade | stop | none (default fade)}; every fader open starts the pad (a new instance on top with retrigger overlay), a close fades out or stops the instances the fader started; edit mode", true), "parameters": id },
            "/api/v1/fader-start": { "get": op("Fader Start of the players and pads that have it: setting and connection status {players: [{player, config, status}], pads: [{player, bank, index, config, status}]}; status is {connected, open, error}", false) },
            "/api/v1/players/{id}/panel": { "put": op("Offer the player to the control surface (Fairlight console) {enabled, label?: up to 24 characters, order?: position in the console list, surfaces?: names of the consoles that see it, empty = all}; edit mode", true), "parameters": id },
            "/api/v1/panel/players": { "get": op("The players offered to the control surface (query surface=<console name>: only that console's) in console order: id, name, label, kind, state, standby, repeat, cue_count, running", false) },
            "/api/v1/panel/players/{id}/cues": { "get": op("Cues (cue list) or pads (cartwall) of such a player with state idle | standby | playing | paused, position and length, for the console display; 404 when the player is not offered", false), "parameters": id },
            "/api/v1/players/{id}/panning": { "put": op("Panning of the player {mode: off | static | timed}: layers may then carry `pan` (key points {frame, azimuth_deg, elevation_deg, spread_pct, divergence_pct, lfe_db, lfe_only}) and sit on the speaker ring of a 3, 6, 8, 10 or 12 channel output", true), "parameters": id },
            "/api/v1/downmix/reference": { "get": op("The reference preset (ITU-R BS.775) in the format of /downmix, whatever is stored", false) },
            "/api/v1/downmix": { "get": op("Stereo downmix of the monitor (JSON per channel count)", false), "put": op("Set the downmix: a preset of the audio mixer {id, name, normalise, rules, matrices: [{from, to, gains_db: [[..]]}]} (-inf as a string); the whole mixer settings with presets and settings.downmix_set are accepted, too. The monitor uses the matrices into stereo", true), "delete": op("Back to the defaults (ITU)", true) },
            "/api/v1/preview/{session}": { "get": op("Preview position, state and peak (0 to 1, the largest sample sent since the last call)", false), "delete": op("Stop the preview", false) },
            "/api/v1/preview/{session}/keepalive": { "post": op("Sign of life, repeat every ~5 s; a stream without one stops after 15 s", false) },
            "/api/v1/preview/{session}/pause": { "post": op("Pause", false) },
            "/api/v1/preview/{session}/resume": { "post": op("Resume", false) },
            "/api/v1/preview/{session}/seek": { "post": op("Seek {position} frames into the range", true) },
            "/api/v1/preview/{session}/range": { "put": op("Change a running preview {in_frame,out_frame,fade_in_ms,fade_out_ms,curve,env?,loop?}: it plays on from the same place of the file, with loop {from,to} in a circle, without loop to the end", true) },
            "/api/v1/preview/{session}/channels": { "put": op("Listen to the sum of these channels {channels: [0-based] | null}, mono on both ears; null: the downmix. It plays on from the same place", true) },
            "/api/v1/preview/{session}/gain": { "put": op("Change the level of a running preview {gain} (linear 0 to 16, ramped)", true) },
            "/api/v1/markers": { "get": op("Markers of a library file: ?file= -> {file, frames, markers:[{position (frames at 48 kHz), name}]}", false), "put": op("Replace the markers of a file {markers:[{position, name?}]} (edit mode; at most 64, name at most 40 characters, positions inside the file); they sit in a hidden sidecar next to the file and only mark places to look at and jump to", true) },
            "/api/v1/export": { "post": op("Render one layer to a WAV file (24-bit or 32-bit float, 48 kHz): {file, in_frame?, out_frame?, fade_in_ms?, fade_out_ms?, curve?, channels?, env?, gain?, format: pcm24|f32, target: download|library, name?, overwrite?}. download answers with the file; library stores it (edit mode; not over a file that cues use). No routing or pan; the original is not changed", true) },
            "/api/v1/grid": { "put": op("Set or remove the beat grid of a library file ?file= {grid:{bpm (20-400), first_beat (frames at 48 kHz), beats_per_bar (1-16)} | null} (edit mode; the markers stay); shown and snapped to in the waveform editor, and used by the cue option start_quant", true) },
            "/api/v1/channels": { "get": op("Channel layout of a library file: ?file= -> {file, channels, frames, mask (WAV speaker mask or null), layout: {names:[…], groups:[{name, channels (from 1, in the order of the output), kind}]} | null, suggestion (from the header only)}", false), "put": op("Set or remove the channel layout of a file {layout: {names, groups} | null} (edit mode; kind: mono | stereo | 3.0 | 5.1 | 7.1 | 5.1.4 | 7.1.4 | <n>ch, a group has as many channels as its kind; at most 32 groups); kept in the sidecar of the file, markers and beat grid stay", true) },
            "/api/v1/analysis/channels": { "get": op("Look at all channels of a library file in one pass (read from the disk block by block, remembered): ?file= -> what GET /channels says plus envelopes (min and max per bucket, per channel), levels [{peak_db, rms_db, silent, same_as (channel from 1 with the same audio) | null}], correlation (channel n with n+1) and a suggestion made from the audio; saves nothing", false) },
            "/api/v1/analysis/bpm": { "post": op("Estimate the tempo of a library file: ?file= -> {candidates:[{bpm, score}] (best first, at most 3), first_beat (frames) or null}; only an estimate, for steady recorded music; saves nothing", false) },
            "/api/v1/analysis": { "get": op("Waveform envelope of a library file: ?file=&from=&to=&buckets=&stats=1 (peak, peak_db, lufs)", false) },
            "/api/v1/routing": { "get": op("Receivers connected to our senders, read from the registry's Query API: {available, ok, error?, outputs:{outputKey:[{id,label}]}}", false) },
            "/api/v1/ws": { "get": op("WebSocket: the full state right after connecting, then state changes and ten ticks a second (positions, meters in dBFS), `routing`, `control` events from RTP-MIDI and OSC", false) },
            "/api/v1/openapi.json": { "get": op("This document", false) },
            "/api/v1/config/export": { "get": op("The whole configuration as one JSON document (structure and file references with SHA-256, no audio, no secrets); edit mode", false) },
            "/api/v1/config/import": { "post": op("Restore such a document; 409 with {missing, mismatch} and no change when the library does not match; ?ignore_checksum=1 accepts other content (edit mode, nothing playing)", true) },
            "/api/v1/config/package": { "get": op("ZIP with config.json and audio/<name> for every used file (edit mode)", false), "post": op("Import a package: the raw ZIP as the body; ?on_conflict=fail|rename (edit mode, nothing playing)", true) },
            "/api/v1/uploads/{name}": { "get": op("How many bytes of an unfinished upload the server holds: {received}", false) },
            "/api/v1/whep/{path}": { "post": op("WHEP offer (application/sdp) for a monitor stream, passed to the built-in MediaMTX on this machine; the answer comes back. 404 while the stream is not there, 503 while MediaMTX is not up", true) },
            "/api/v1/players/{id}/web": { "put": op("Own web page of the player {enabled?, port?, password?}; null removes the port or the password", true), "parameters": id },
            "/api/v1/routing/preset": { "post": op("Cells of a routing-matrix preset {preset: one_to_one | itu_5_1 | film_5_1 | mono_to_stereo | stereo_to_mono, file_channels, output} -> {preset, routing:[{file_ch, output, out_ch, gain_db}]}; put them into `routing` of a layer", false) },
            "/api/v1/library": { "get": op("Files in the library: name, channels, frames, duration, playable", false) },
            "/api/v1/library/{name}": { "put": op("Upload a WAV as the raw body (edit mode)", true), "delete": op("Delete a file nothing uses (edit mode)", false) },
            "/api/v1/panic": { "post": op("Panic: stop everything with a short fade, keep the cue lists", false) },
            "/api/v1/mode": { "get": op("Mode", false), "put": op("Set mode {mode: edit|show}. Show mode runs the preload check first and decodes the files; on failure 409 with {error, needed_bytes, available_bytes, limit_bytes, reserve_bytes, files (largest 10), missing, unsupported}", true) },
            "/api/v1/preload": { "get": op("Preload estimate of the current cues and pads: needed_bytes (all files of the show, once), to_load_bytes, loaded_bytes, other_bytes (loaded, not used), available_bytes (limit minus reserve), limit_bytes, reserve_bytes, the 50 largest files, missing, unsupported, ok (read-only, also in show mode)", false) },
            "/api/v1/outputs": { "get": op("Outputs", false), "put": op("Apply: {outputs:[{key,label,channels}]}", true) },
            "/api/v1/players": { "get": op("Players", false), "post": op("Create {id,name,kind: cuelist|cartwall|stream}", true) },
            "/api/v1/players/{id}": { "put": op("Rename {name}", true), "delete": op("Delete", false), "parameters": id },
            "/api/v1/players/{id}/import-zip": { "post": op("Import from ZIP (raw ZIP as the body; query name=<zip file name>, mode=append|replace, append_unlisted=true|false): audio files go to a library folder named after the ZIP, audio-files.csv (Number, Type, Name, File Target) gives the order and names of the cues (without it: natural file order); one cue per row on the first fitting output of the player; answers {cues_added, files_extracted, files_reused, missing, ignored_rows, skipped_types, unlisted, failed}; edit mode, player stopped", true), "parameters": id },
            "/api/v1/players/{id}/save-memory": { "put": op("«Save memory» of a cue-list player {on, window?}: in show mode only `window` cues (1 to 64, default 3: the standby cue and the ones after it) stay decoded in RAM, the next ones are decoded in the background and the ones behind are let go. A cue that is not in memory when it is started answers state `loading` and starts as soon as it is ready; state shows `loading` (cue index) and `load_error`. Edit mode", true), "parameters": id },
            "/api/v1/log": { "get": op("As-run log (also in show mode): query from, to (YYYY-MM-DD local day, ISO time with Z or Unix time; default today), player, format=json|csv, limit, download=true; entries {t, local, ms, tc, player, player_name, cue, cue_name, files, event: start|stop|end|panic, source}; delete (edit mode): all files or ?before=YYYY-MM-DD", true), "parameters": [] },
            "/api/v1/log/settings": { "get": op("Settings of the as-run log {enabled (default false), retention_days (30, 0 = until the size cap), max_mb (50), min_free_mb (100, 0 = no check), show_only (true: write only in Show mode)}; put (edit mode) changes some of them", true), "parameters": [] },
            "/api/v1/log/status": { "get": op("Size, files, entries, oldest and newest day of the as-run log, free space, `paused` (why it stopped writing) and `dropped`", false), "parameters": [] },
            "/api/v1/log/events": { "get": op("The last warnings and errors of the program, in memory {t, local, level, target, message}", false), "parameters": [] },
            "/api/v1/players/{id}/cues": { "put": op("Replace the cue list {cues:[{name,layers:[{file,name?,output,gain,mute,in_frame,out_frame, routing?: [{file_ch, output, out_ch, gain_db}] (routing matrix over all outputs of the player, not together with channels/pan/balance)}]}]}", true), "parameters": id },
            "/api/v1/players/{id}/banks": { "put": op("Cartwall: replace banks {banks:[{name,rows,cols,pads:[{index,label,color,cue,mode:oneshot|loop|gate|toggle,retrigger:restart|stop|ignore|overlay,group,fade_in_ms,fade_out_ms,fader?}]}]}", true), "parameters": id },
            "/api/v1/players/{id}/stream": { "put": op("Stream player: set {url?,output?,gain?,buffer_ms?} (edit mode, not while it plays); go starts, stop stops", true), "parameters": id },
            "/api/v1/players/{id}/stream/level": { "put": op("Stream player: level {gain} 0 to 4, also while it plays and in show mode", true), "parameters": id },
            "/api/v1/players/{id}/pads/{bank}/{index}/press": { "post": op("Cartwall: press a pad", false) },
            "/api/v1/players/{id}/pads/{bank}/{index}/release": { "post": op("Cartwall: release a pad (gate pads stop)", false) },
            "/api/v1/players/{id}/go": { "post": op("Start the standby cue, move standby on", false), "parameters": id },
            "/api/v1/players/{id}/play": { "post": op("Start cue {cue?} without moving standby", true), "parameters": id },
            "/api/v1/players/{id}/pause": { "post": op("Pause", false), "parameters": id },
            "/api/v1/players/{id}/resume": { "post": op("Resume", false), "parameters": id },
            "/api/v1/players/{id}/stop": { "post": op("Stop", false), "parameters": id },
            "/api/v1/players/{id}/cues/{index}/stop": { "post": op("Stop only this cue (short fade); the other running cues play on. A cue with stop_advance moves the standby on", false) },
            "/api/v1/ltc-mute": { "put": op("«LTC stumm»: silence the main LTC output {on}; also in show mode; 409 without a main LTC", false) },
            "/api/v1/players/{id}/timecode": { "put": op("Set the timecode {generator, output, fps (24, 25, 29.97, 29.97df, 30), start, mode (follow, free), on_panic (stop, run), delay_ms (0-600000, follow only)}; DELETE removes it", true), "parameters": id },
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
        let (mut s, dir, _rec) = session();
        let asrun = crate::asrun::AsRun::new(&dir.path().join(".asrun-state"));
        s.set_asrun(asrun.clone());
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
            live_watch: std::sync::Mutex::new((0, std::time::Instant::now())),
            routing: Arc::new(crate::routing::Routing::new(false)),
            page_errors: Default::default(),
            viewers: Default::default(),
            faders: Default::default(),
            control: Default::default(),
            asrun,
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
    async fn the_state_names_the_control_inputs_and_relays_their_events() {
        let (app, _dir) = app(None);
        assert_eq!(app.state_json()["version"], "test");
        assert_eq!(
            app.state_json()["control_inputs"],
            json!({"rtpmidi": null, "osc": null})
        );
        let mut rx = app.control.tx.subscribe();
        app.control.osc("/go", None);
        app.control.midi("RTP-MIDI x", [0x90, 60, 127]);
        let a: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(
            a,
            json!({"type":"control","source":"osc","device":"OSC","address":"/go","value":null})
        );
        let b: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(b["source"], "rtpmidi");
        assert_eq!(b["status"], 144);
    }

    #[tokio::test]
    async fn new_and_renamed_player_names_have_at_most_24_characters() {
        let (app, _d) = app(None);
        let long = "x".repeat(25);
        let ok24 = "ä".repeat(24);
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"a","name":long}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{b}");
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"a","name":ok24}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "24 characters (not bytes) are fine");
        let (st, _) = call(&app, "PUT", "/api/v1/players/a", json!({"name":long}), None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // an older, longer name stays valid: the same name again is accepted
        with_session(&app, |s| s.create_player("old", &"y".repeat(40))).unwrap();
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/old",
            json!({"name":"y".repeat(40)}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/old",
            json!({"name":"y".repeat(41)}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_routing_matrix_goes_through_the_api_and_the_presets_give_cells() {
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
        let cues = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main",
            "routing":[
                {"file_ch":0,"output":"main","out_ch":1,"gain_db":-3.0},
                {"file_ch":1,"output":"aux","out_ch":0}]}]}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        let r = &show["players"][0]["cues"][0]["layers"][0]["routing"];
        assert_eq!(r[0]["out_ch"], 1);
        assert_eq!(r[1]["gain_db"], 0.0);
        // a cell on a channel that is not there, and a routing together with channels: 400
        for bad in [
            json!({"file_ch":0,"output":"aux","out_ch":1}),
            json!({"file_ch":5,"output":"main","out_ch":0}),
        ] {
            let cues = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main",
                "routing":[bad]}]}]});
            let (st, _) = call(&app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
        let cues = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main",
            "channels":[0],"routing":[{"file_ch":0,"output":"main","out_ch":0}]}]}]});
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // presets: cells for a file onto an output
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/routing/preset",
            json!({"preset":"mono_to_stereo","file_channels":1,"output":"main"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["routing"].as_array().unwrap().len(), 2);
        assert_eq!(b["routing"][1]["out_ch"], 1);
        assert_eq!(b["routing"][1]["gain_db"], -3.0);
        for bad in [
            json!({"preset":"film_5_1","file_channels":6,"output":"main"}),
            json!({"preset":"one_to_one","file_channels":2,"output":"nope"}),
            json!({"preset":"nope","file_channels":2,"output":"main"}),
        ] {
            let (st, _) = call(&app, "POST", "/api/v1/routing/preset", bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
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
        // cue point: set (standby cue by default), seen in the state, refused when outside, cleared
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/cue-point",
            json!({"cue":0,"position":1000}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(
            state["players"][0]["cue_point"],
            json!({"cue":0,"position":1000})
        );
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/cue-point",
            json!({"position":99_999_999}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/cue-point",
            json!({"position":null}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert!(state["players"][0]["cue_point"].is_null());
        // stop one cue: the other keeps playing
        for i in 0..2 {
            let (st, b) = call(
                &app,
                "POST",
                "/api/v1/players/p1/play",
                json!({"cue":i}),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{b}");
        }
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/players/p1/cues/0/stop",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        let act = state["players"][0]["active"].as_array().unwrap();
        assert_eq!(act.len(), 1);
        assert_eq!(act[0]["cue"], 1);
        // Play on a cue that runs: one copy, not a second one on top
        for _ in 0..3 {
            let (st, b) = call(
                &app,
                "POST",
                "/api/v1/players/p1/play",
                json!({"cue":1}),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{b}");
        }
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        let act = state["players"][0]["active"].as_array().unwrap();
        assert_eq!(act.len(), 1, "{act:?}");
        // Auto Continue is a switch of the player
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/auto-continue",
            json!({"on":true}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["auto_continue"], true);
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
    async fn markers_of_a_file_are_stored_checked_and_follow_the_mode() {
        let (app, d) = app(None);
        let url = "/api/v1/markers?file=long.wav";
        let (st, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["frames"], 240_000);
        assert_eq!(b["markers"].as_array().unwrap().len(), 0);
        let put = json!({"markers":[{"position":120000,"name":"Refrain"},{"position":1000}]});
        let (st, b) = call(&app, "PUT", url, put, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        // sorted, and kept in a hidden sidecar next to the file
        assert_eq!(b["markers"][0]["position"], 1000);
        assert_eq!(b["markers"][1]["name"], "Refrain");
        assert!(d.path().join(".long.wav.markers.json").exists());
        let (_, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(b["markers"].as_array().unwrap().len(), 2);
        // behind the end, a bad name or a file that is not there
        let (st, _) = call(
            &app,
            "PUT",
            url,
            json!({"markers":[{"position":240001}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(
            &app,
            "GET",
            "/api/v1/markers?file=nope.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = call(
            &app,
            "GET",
            "/api/v1/markers?file=../x.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // changing needs the edit mode, reading does not
        let (st, _) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "PUT", url, json!({"markers":[]}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(b["markers"].as_array().unwrap().len(), 2);
    }

    /// Eight channels: 1-2 the same noise with a little of their own, 3 = 4, 6 silent.
    fn eight(dir: &std::path::Path) {
        let spec = hound::WavSpec {
            channels: 8,
            sample_rate: 48_000,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(dir.join("eight.wav"), spec).unwrap();
        let mut x = 1u32;
        let mut noise = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 11) as i32 - (1 << 20)
        };
        for _ in 0..24_000 {
            let (m, c) = (noise(), noise());
            for v in [
                m + noise() / 4,
                m + noise() / 4,
                c,
                c,
                noise(),
                0,
                noise(),
                noise(),
            ] {
                w.write_sample(v).unwrap();
            }
        }
        w.finalize().unwrap();
    }

    #[tokio::test]
    async fn the_channel_layout_is_suggested_stored_checked_and_follows_the_mode() {
        let (app, d) = app(None);
        eight(d.path());
        let url = "/api/v1/channels?file=eight.wav";
        let (st, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(
            (b["channels"].as_u64(), b["frames"].as_u64()),
            (Some(8), Some(24_000))
        );
        assert!(b["layout"].is_null());
        assert_eq!(b["suggestion"]["groups"][0]["kind"], "7.1");
        // the audio tells more than the header, and the file is not loaded for it
        let scan = "/api/v1/analysis/channels?file=eight.wav";
        for _ in 0..2 {
            let (st, b) = call(&app, "GET", scan, Value::Null, None).await;
            assert_eq!(st, StatusCode::OK, "{b}");
            assert_eq!(b["envelopes"].as_array().unwrap().len(), 8);
            assert_eq!(b["envelopes"][0].as_array().unwrap().len(), 600);
            assert_eq!(b["levels"][5]["silent"], true);
            assert_eq!(b["levels"][3]["same_as"], 3);
            let g = &b["suggestion"]["groups"];
            assert_eq!(
                g[0],
                json!({"name":"Stereo 1-2","channels":[1,2],"kind":"stereo"})
            );
            assert_eq!(g[1], json!({"name":"Mono 3","channels":[3],"kind":"mono"}));
            assert_eq!(g.as_array().unwrap().len(), 5);
        }
        {
            let s = app.session.lock().unwrap();
            assert!(s.clips().get("eight.wav").is_none());
            assert!(s.clips().scan("eight.wav").is_some());
        }
        let layout = json!({"names":["L","R","Kommentar"],"groups":[
            {"name":"Mix","channels":[1,2],"kind":"stereo"},{"name":"Kommentar","channels":[3],"kind":"mono"}]});
        let (st, b) = call(&app, "PUT", url, json!({ "layout": layout }), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["layout"]["groups"], layout["groups"]);
        assert_eq!(b["layout"]["names"].as_array().unwrap().len(), 8);
        assert!(d.path().join(".eight.wav.markers.json").exists());
        // the library lists it; markers stay beside it
        let (_, b) = call(&app, "GET", "/api/v1/library", Value::Null, None).await;
        let of = |n: &str| {
            b["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == n)
                .unwrap()["layout"]
                .clone()
        };
        assert_eq!(of("eight.wav")["groups"], layout["groups"]);
        assert!(of("long.wav").is_null());
        let marks = json!({"markers":[{"position":5}]});
        call(&app, "PUT", "/api/v1/markers?file=eight.wav", marks, None).await;
        let (_, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(b["layout"]["groups"], layout["groups"]);
        for bad in [
            json!({"layout":{"groups":[{"name":"x","channels":[1],"kind":"stereo"}]}}),
            json!({"layout":{"groups":[{"name":"x","channels":[9],"kind":"mono"}]}}),
            json!({"layout":{"groups":[{"name":"","channels":[1],"kind":"mono"}]}}),
        ] {
            let (st, _) = call(&app, "PUT", url, bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
        for (u, want) in [
            ("/api/v1/channels?file=nope.wav", StatusCode::NOT_FOUND),
            (
                "/api/v1/analysis/channels?file=nope.wav",
                StatusCode::NOT_FOUND,
            ),
            ("/api/v1/channels?file=../x.wav", StatusCode::BAD_REQUEST),
        ] {
            let (st, _) = call(&app, "GET", u, Value::Null, None).await;
            assert_eq!(st, want, "{u}");
        }
        // changing needs the edit mode, reading does not
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(&app, "PUT", url, json!({"layout":null}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"edit"}), None).await;
        let (st, b) = call(&app, "PUT", url, json!({"layout":null}), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(b["layout"].is_null());
    }

    /// Two channels of different noise: 1 loud («commentary»), 2 quiet («atmosphere»).
    fn two(dir: &std::path::Path) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(dir.join("two.wav"), spec).unwrap();
        let mut x = 7u32;
        let mut noise = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 11) as i32 - (1 << 20)
        };
        for _ in 0..24_000 {
            let (a, b) = (noise(), noise() / 8);
            w.write_sample(a).unwrap();
            w.write_sample(b).unwrap();
        }
        w.finalize().unwrap();
    }

    #[tokio::test]
    async fn a_stereo_file_has_a_channel_layout_too() {
        let (app, d) = app(None);
        two(d.path());
        let url = "/api/v1/channels?file=two.wav";
        let (st, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        // without a stored layout: a stereo pair, as before
        assert!(b["layout"].is_null());
        assert_eq!(b["suggestion"]["groups"].as_array().unwrap().len(), 1);
        assert_eq!(b["suggestion"]["groups"][0]["kind"], "stereo");
        // the audio says: two different signals
        let (st, b) = call(
            &app,
            "GET",
            "/api/v1/analysis/channels?file=two.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["envelopes"].as_array().unwrap().len(), 2);
        let g = b["suggestion"]["groups"].as_array().unwrap();
        assert_eq!(
            g.iter().map(|x| x["kind"].clone()).collect::<Vec<_>>(),
            [json!("mono"), json!("mono")]
        );
        // two mono groups are stored with the file and listed
        let layout = json!({"names":["Kommentar","Atmo"],"groups":[
            {"name":"Kommentar","channels":[1],"kind":"mono"},{"name":"Atmo","channels":[2],"kind":"mono"}]});
        let (st, b) = call(&app, "PUT", url, json!({ "layout": layout }), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["layout"]["groups"], layout["groups"]);
        let (_, b) = call(&app, "GET", "/api/v1/library", Value::Null, None).await;
        let f = b["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "two.wav")
            .unwrap();
        assert_eq!(f["layout"]["groups"], layout["groups"]);
        // a channel the file does not have
        let bad = json!({"layout":{"groups":[{"name":"x","channels":[3],"kind":"mono"}]}});
        let (st, _) = call(&app, "PUT", url, bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // listen to one channel
        let start = json!({"session":"two","file":"two.wav","channels":[1]});
        let (st, b) = call(&app, "POST", "/api/v1/preview", start, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
    }

    #[tokio::test]
    async fn the_preview_plays_a_choice_of_channels() {
        let (app, d) = app(None);
        eight(d.path());
        let start = |c: Value| json!({"session":"abc","file":"eight.wav","channels":c});
        let url = "/api/v1/preview";
        for (c, want) in [
            (json!([]), StatusCode::BAD_REQUEST),
            (json!([8]), StatusCode::BAD_REQUEST),
            (json!([0, 7]), StatusCode::OK),
        ] {
            let (st, b) = call(&app, "POST", url, start(c), None).await;
            assert_eq!(st, want, "{b}");
        }
        let url = "/api/v1/preview/abc/channels";
        for (c, want) in [
            (json!([2]), StatusCode::OK),
            (Value::Null, StatusCode::OK),
            (json!([]), StatusCode::BAD_REQUEST),
            (json!([64]), StatusCode::BAD_REQUEST),
        ] {
            let (st, b) = call(&app, "PUT", url, json!({ "channels": c }), None).await;
            assert_eq!(st, want, "{b}");
        }
        app.previews.stop_all();
        let (st, _) = call(&app, "PUT", url, json!({"channels":[1]}), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_beat_grid_is_stored_checked_and_follows_the_mode() {
        let (app, d) = app(None);
        let grid = "/api/v1/grid?file=long.wav";
        let g = json!({"grid":{"bpm":120.0,"first_beat":1000,"beats_per_bar":4}});
        let (st, b) = call(&app, "PUT", grid, g, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["grid"]["bpm"], 120.0);
        assert!(d.path().join(".long.wav.markers.json").exists());
        // it comes with the markers, and saving markers keeps it
        let url = "/api/v1/markers?file=long.wav";
        let (_, b) = call(&app, "GET", url, Value::Null, None).await;
        assert_eq!(b["grid"]["first_beat"], 1000);
        let (_, b) = call(&app, "PUT", url, json!({"markers":[{"position":5}]}), None).await;
        assert_eq!(b["grid"]["beats_per_bar"], 4);
        // checked
        for bad in [
            json!({"grid":{"bpm":10.0,"first_beat":0,"beats_per_bar":4}}),
            json!({"grid":{"bpm":120.0,"first_beat":240001,"beats_per_bar":4}}),
            json!({"grid":{"bpm":120.0,"first_beat":0,"beats_per_bar":0}}),
        ] {
            let (st, _) = call(&app, "PUT", grid, bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/grid?file=nope.wav",
            json!({"grid":null}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        // edit mode only
        let (st, _) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "PUT", grid, json!({"grid":null}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"edit"}), None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, b) = call(&app, "PUT", grid, json!({"grid":null}), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert!(b["grid"].is_null());
        let (_, b) = call(&app, "GET", url, Value::Null, None).await;
        assert!(b["grid"].is_null());
        assert_eq!(b["markers"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_tempo_estimate_has_candidates_or_none() {
        let (app, _d) = app(None);
        // the test file is a steady tone: no onsets, so no estimate, and nothing is saved
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/analysis/bpm?file=long.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["candidates"].as_array().unwrap().len(), 0);
        assert!(b["first_beat"].is_null());
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/analysis/bpm?file=nope.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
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
        // One channel only: same bucket count, `channel` beyond the file gives a flat line.
        let (st, b) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=long.wav&buckets=10&channel=1",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["envelope"].as_array().unwrap().len(), 10);
        let (_, b) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=long.wav&buckets=10&channel=9",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(b["envelope"][0], json!([0.0, 0.0]));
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
    async fn outputs_need_a_player_and_a_kind_and_get_a_fixed_name() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"band","name":"Band Backing"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        // no player: 400
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[{"kind":"stereo"}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // unknown kind: 400
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[{"player":"band","kind":"quad"}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[{"player":"band","kind":"5.1"},{"player":"band","kind":"stereo"},{"player":"band","kind":"stereo"}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["added"].as_array().unwrap().len(), 3);
        let (_, b) = call(&app, "GET", "/api/v1/outputs", Value::Null, None).await;
        let mut labels: Vec<String> = b["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["label"].as_str().unwrap().to_string())
            .collect();
        labels.sort();
        assert_eq!(
            labels,
            [
                "Band Backing 5.1",
                "Band Backing Stereo 1",
                "Band Backing Stereo 2"
            ]
        );
        // renaming the player renames its outputs
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/band",
            json!({"name":"Backing"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (_, b) = call(&app, "GET", "/api/v1/outputs", Value::Null, None).await;
        assert!(b["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["label"].as_str().unwrap().starts_with("Backing ")));
    }

    #[tokio::test]
    async fn the_timecode_api_sets_starts_and_stops() {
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
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[
            {"key":"main","player":"p1","kind":"stereo"},
            {"key":"aux","player":"p1","kind":"mono"},
            {"key":"p1-ltc","player":"p1","kind":"ltc","ltc":2}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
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
        // «LTC stumm» needs a main LTC; the state carries the flag
        let (st, _) = call(&app, "PUT", "/api/v1/ltc-mute", json!({"on":true}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (_, b) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(b["ltc_mute"], false);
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
        // an output that does not exist is refused; the answer lists listeners per output
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/monitor/s1-mon",
            json!({"outputs":["nope"]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (_, b) = call(&app, "GET", "/api/v1/monitor", Value::Null, None).await;
        assert!(b["outputs"].is_object(), "{b}");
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
        // the reference is always there to compare with
        let (_, r) = call(&app, "GET", "/api/v1/downmix/reference", Value::Null, None).await;
        assert_eq!(r["id"], "reference");
        assert!(r["matrices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["from"] == "3.0"));
        // too loud and not a number: refused
        for g in [json!(24.5), json!("inf"), json!("loud")] {
            let bad =
                json!({"id":"x","matrices":[{"from":"mono","to":"stereo","gains_db":[[g],[0.0]]}]});
            let (st, _) = call(&app, "PUT", "/api/v1/downmix", bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn whep_is_passed_to_mediamtx_with_its_status_and_body() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for status in ["201 Created", "404 Not Found"] {
                let (mut c, _) = l.accept().unwrap();
                let mut req = String::new();
                while !req.contains("offer") {
                    let mut buf = [0u8; 2048];
                    let n = c.read(&mut buf).unwrap();
                    assert!(n > 0, "closed early: {req}");
                    req.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                assert!(
                    req.starts_with("POST /mxl-audio-player/s1-mon/whep "),
                    "{req}"
                );
                assert!(req.contains("v=0"), "{req}");
                let body = if status.starts_with("201") {
                    "v=0 answer"
                } else {
                    "no stream"
                };
                write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let (st, ct, b) = whep_forward(
            &base,
            "mxl-audio-player/s1-mon",
            "application/sdp",
            b"v=0 offer",
        );
        assert_eq!(
            (st, ct.as_deref(), b.as_slice()),
            (201, Some("application/sdp"), &b"v=0 answer"[..])
        );
        let (st, _, b) = whep_forward(
            &base,
            "mxl-audio-player/s1-mon",
            "application/sdp",
            b"v=0 offer",
        );
        assert_eq!((st, b.as_slice()), (404, &b"no stream"[..]));
        t.join().unwrap();
        // nobody listens: the browser is told to retry
        let (st, _, _) = whep_forward("http://127.0.0.1:1", "a/b", "application/sdp", b"x");
        assert_eq!(st, 503);
    }

    #[tokio::test]
    async fn whep_through_the_web_port_refuses_bad_paths() {
        let (app, _d) = app(None);
        let (st, _) = call(&app, "POST", "/api/v1/whep/a/..", json!({}), None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(&app, "POST", "/api/v1/whep/a/b/c/d/e", json!({}), None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // a clean path, but no MediaMTX listens on the port of the test: the browser is told to retry
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/whep/mxl-audio-player/s1-mon",
            json!({}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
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
        assert!(
            b["peak"].is_number(),
            "the editor's meter reads the peak: {b}"
        );
        // the gain envelope of the layer is accepted (and checked like on a layer)
        let env = json!({"session":"abc","file":"long.wav","env":[{"frame":0,"db":0.0},{"frame":9000,"db":-12.0}]});
        let (st, b) = call(&app, "POST", "/api/v1/preview", env, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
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
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/preview/abc/gain",
            json!({"gain": 0.5}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/preview/abc/gain",
            json!({"gain": 99.0}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // the loop: optional at the start, and changed while the preview runs
        let start = json!({"session":"abc","file":"long.wav","in_frame":4800,"loop":{"from":9600,"to":19200}});
        let (st, b) = call(&app, "POST", "/api/v1/preview", start, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let range = "/api/v1/preview/abc/range";
        for (body, want) in [
            (
                json!({"in_frame":4800,"out_frame":48000,"fade_in_ms":10,"loop":{"from":4800,"to":48000}}),
                StatusCode::OK,
            ),
            (json!({"out_frame":48000}), StatusCode::OK),
            (
                json!({"in_frame":4800,"loop":{"from":0,"to":9600}}),
                StatusCode::BAD_REQUEST,
            ),
            (json!({"out_frame":240_001}), StatusCode::BAD_REQUEST),
            (json!({"fade_in_ms":10_001}), StatusCode::BAD_REQUEST),
        ] {
            let (st, b) = call(&app, "PUT", range, body, None).await;
            assert_eq!(st, want, "{b}");
        }
        let (st, b) = call(&app, "GET", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(b["length"], 48_000);
        assert!(b["frame"].is_number(), "{b}");
        let (st, _) = call(&app, "DELETE", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(&app, "PUT", range, json!({}), None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _) = call(&app, "GET", "/api/v1/preview/abc", Value::Null, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        for bad in [
            json!({"session":"BAD ID","file":"long.wav"}),
            json!({"session":"abc","file":"../x.wav"}),
            json!({"session":"abc","file":"long.wav","in_frame":10,"out_frame":5}),
            json!({"session":"abc","file":"long.wav","gain":99.0}),
            json!({"session":"abc","file":"long.wav","loop":{"from":5,"to":5}}),
            json!({"session":"abc","file":"long.wav","env":[{"frame":5,"db":0.0},{"frame":5,"db":-3.0}]}),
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
                // system load: always there (additive field), the values are null without a reading
                let sys = &m["sys"];
                assert!(sys["audio_load_pct"].is_number());
                assert!(sys["late_blocks"].is_u64());
                assert!(sys["preload_bytes"].is_u64());
                assert!(
                    sys.get("cpu_pct").is_some()
                        && sys.get("mem_used").is_some()
                        && sys.get("mem_limit").is_some()
                );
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
        for p in [
            "/api/v1/routing",
            "/api/v1/ws",
            "/api/v1/config/export",
            "/api/v1/config/import",
            "/api/v1/config/package",
            "/api/v1/uploads/{name}",
            "/api/v1/whep/{path}",
            "/api/v1/players/{id}/web",
        ] {
            assert!(
                b["paths"][p].is_object(),
                "{p} missing in the OpenAPI document"
            );
        }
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
    use crate::api::tests::{app, call};
    use crate::session::tests::session;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::sync::Mutex;
    use tower::ServiceExt;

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
            live_watch: std::sync::Mutex::new((0, std::time::Instant::now())),
            routing: Arc::new(crate::routing::Routing::new(false)),
            page_errors: Default::default(),
            viewers: Default::default(),
            faders: Default::default(),
            control: Default::default(),
            asrun: crate::asrun::AsRun::new(state.path()),
        });
        assert!(crate::state::load_show(state.path()).unwrap().is_none());
        with_session(&app, |s| s.create_player("p1", "One")).unwrap();
        let show = crate::state::load_show(state.path()).unwrap().unwrap();
        assert_eq!(show.players[0].id, "p1");
        // the outputs of the fixture belong to no player: an old show is migrated, unused ones go
        assert!(show.outputs.is_empty());
    }

    // ---- V10 / V11 ----

    async fn raw(
        app: &Arc<AppState>,
        method: &str,
        uri: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = crate::server::router(app.clone())
            .oneshot(req.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let (st, h) = (res.status(), res.headers().clone());
        (
            st,
            h,
            res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
    }

    fn wav_bytes(frames: usize, value: f32) -> Vec<u8> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut cur = std::io::Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(&mut cur, spec).unwrap();
            for _ in 0..frames {
                w.write_sample(value).unwrap();
            }
            w.finalize().unwrap();
        }
        cur.into_inner()
    }

    async fn with_cue(app: &Arc<AppState>) {
        with_cue_as(app, None).await;
    }

    async fn with_cue_as(app: &Arc<AppState>, auth: Option<&str>) {
        call(
            app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            auth,
        )
        .await;
        let cues = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main"}]}]});
        let (st, b) = call(app, "PUT", "/api/v1/players/p1/cues", cues, auth).await;
        assert_eq!(st, StatusCode::OK, "{b}");
    }

    #[tokio::test]
    async fn cue_end_behaviour_is_stored_and_checked() {
        let (app, _dir) = app(None);
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            None,
        )
        .await;
        let body = json!({"cues":[
            {"name":"A","layers":[{"file":"long.wav","output":"main"}],"after":"continue","after_wait_ms":1500,"solo":true},
            {"name":"B","layers":[{"file":"short.wav","output":"main"}],"looping":true}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/p1/cues", body, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        let cues = &state["players"][0]["cues"];
        assert_eq!(cues[0]["after"], "continue");
        assert_eq!(cues[0]["after_wait_ms"], 1500);
        assert_eq!(cues[0]["solo"], true);
        assert_eq!(cues[1]["after"], "player", "the default");
        assert_eq!(cues[1]["looping"], true);
        // a looping cue cannot be followed, and the wait has a limit
        let bad = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main"}],"after":"follow","looping":true}]});
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/cues", bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let bad = json!({"cues":[{"name":"A","layers":[{"file":"long.wav","output":"main"}],"after_wait_ms":9999999}]});
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/cues", bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn routing_is_not_available_without_a_registry() {
        let (app, _dir) = app(None);
        let (status, body) = call(&app, "GET", "/api/v1/routing", Value::Null, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["available"], false);
        assert_eq!(body["ok"], false);
        assert!(body["outputs"].as_object().unwrap().is_empty());
    }

    /// A request with free headers, for the player pages.
    async fn page_req(
        router: &axum::Router,
        method: &str,
        uri: &str,
        body: Value,
        cookie: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let res = router
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    #[tokio::test]
    async fn a_stream_player_is_set_up_started_and_stopped_through_the_api() {
        let (app, _d) = app(None);
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"r","name":"Radio","kind":"stream"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (url, _c) = crate::stream::tests::radio(
            crate::stream::tests::data("sine_44k.mp3"),
            "audio/mpeg",
            200,
            true,
        );
        for (body, want) in [
            (json!({"url":"ftp://x/y"}), StatusCode::BAD_REQUEST),
            (json!({"output":"nope"}), StatusCode::BAD_REQUEST),
            (json!({"buffer_ms":5}), StatusCode::BAD_REQUEST),
            (
                json!({"url":url,"output":"main","buffer_ms":500}),
                StatusCode::OK,
            ),
        ] {
            let (st, b) = call(&app, "PUT", "/api/v1/players/r/stream", body, None).await;
            assert_eq!(st, want, "{b}");
        }
        let (st, _) = call(&app, "POST", "/api/v1/players/r/go", json!({}), None).await;
        assert_eq!(st, StatusCode::OK);
        let mut phase = String::new();
        for _ in 0..200 {
            let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
            phase = state["players"][0]["stream"]["phase"]
                .as_str()
                .unwrap()
                .to_string();
            if phase == "playing" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(phase, "playing");
        let (st, _) = call(&app, "POST", "/api/v1/players/r/pause", json!({}), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "no pause for a stream");
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/r/stream",
            json!({"url":url}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "not while it plays");
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/r/stream/level",
            json!({"gain":0.5}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["stream"]["gain"], 0.5);
        call(&app, "POST", "/api/v1/players/r/stop", json!({}), None).await;
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["stream"]["phase"], "idle");
    }

    #[tokio::test]
    async fn web_settings_are_edit_mode_only_validated_and_never_show_the_hash() {
        let (app, _d) = app(None);
        with_cue(&app).await;
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p2","name":"Two"}),
            None,
        )
        .await;
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"port":80}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "ports below 1024");
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"password":""}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "empty password");
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"port":8201,"password":"geheim"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p2/web",
            json!({"port":8201}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        let w = &state["players"][0]["web"];
        assert_eq!(w["port"], 8201);
        assert_eq!(w["password_set"], true);
        assert_eq!(w["enabled"], true);
        assert!(
            !state.to_string().contains("pbkdf2"),
            "the hash stays inside"
        );
        // Keep the password when only the port changes, remove it with null.
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"port":null}),
            None,
        )
        .await;
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["web"]["port"], Value::Null);
        assert_eq!(state["players"][0]["web"]["password_set"], true);
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"password":null}),
            None,
        )
        .await;
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["web"]["password_set"], false);
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"enabled":false}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "show mode");
        let (st, _) = call(&app, "PUT", "/api/v1/players/nope/web", json!({}), None).await;
        assert_ne!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn open_pages_are_counted_while_their_connection_lives() {
        let (app, _d) = app(None);
        let a = crate::pages::ViewerGuard::new(&app, "p1");
        let b = crate::pages::ViewerGuard::new(&app, "p1");
        let c = crate::pages::ViewerGuard::new(&app, "p2");
        let count = |id: &str| app.viewers.lock().unwrap().get(id).copied().unwrap_or(0);
        assert_eq!((count("p1"), count("p2")), (2, 1));
        drop(a);
        assert_eq!(count("p1"), 1);
        drop(b);
        drop(c);
        assert!(
            app.viewers.lock().unwrap().is_empty(),
            "no entry stays behind"
        );
    }

    #[tokio::test]
    async fn the_player_page_follows_switch_and_password() {
        let (app, _d) = app(None);
        with_cue(&app).await;
        let main = crate::server::router(app.clone());
        let (st, _, body) = page_req(&main, "GET", "/player/p1", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            body.contains("window.MXL_PAGE={\"id\":\"p1\",\"own_port\":false};"),
            "player id injected"
        );
        assert_eq!(
            page_req(&main, "GET", "/player/nope", Value::Null, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        // Password: login page, wrong password, cookie, page.
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"password":"geheim"}),
            None,
        )
        .await;
        let (st, _, body) = page_req(&main, "GET", "/player/p1", Value::Null, None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert!(
            !body.contains("MXL_PAGE={"),
            "the UI is not sent before the login"
        );
        let (st, ..) = page_req(
            &main,
            "POST",
            "/player/p1/login",
            json!({"password":"falsch"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let (st, h, _) = page_req(
            &main,
            "POST",
            "/player/p1/login",
            json!({"password":"geheim"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        let cookie = h[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        assert!(h[header::SET_COOKIE].to_str().unwrap().contains("HttpOnly"));
        assert_eq!(
            page_req(&main, "GET", "/player/p1", Value::Null, Some(&cookie))
                .await
                .0,
            StatusCode::OK
        );
        // The hash never leaves the server, so a cookie cannot be made from it.
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        let text = show.to_string();
        assert!(
            !text.contains("password_hash") && !text.contains("pbkdf2"),
            "{text}"
        );
        let stored = app
            .session
            .lock()
            .unwrap()
            .web_cfg("p1")
            .unwrap()
            .password_hash
            .unwrap();
        let forged = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(b"mxl-audio-player page login|");
            h.update(stored.as_bytes());
            let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            format!("mxlp={hex}")
        };
        assert_eq!(
            page_req(&main, "GET", "/player/p1", Value::Null, Some(&forged))
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "a forged cookie is refused"
        );
        // Loading the exported show keeps the password.
        let (st, _) = call(&app, "PUT", "/api/v1/show", show, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            page_req(&main, "GET", "/player/p1", Value::Null, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        // A new password logs the old cookie out.
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"password":"anders"}),
            None,
        )
        .await;
        assert_eq!(
            page_req(&main, "GET", "/player/p1", Value::Null, Some(&cookie))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        // Switched off: 404, also with the login.
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"enabled":false}),
            None,
        )
        .await;
        assert_eq!(
            page_req(&main, "GET", "/player/p1", Value::Null, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            page_req(
                &main,
                "POST",
                "/player/p1/login",
                json!({"password":"anders"}),
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn an_own_port_reaches_only_its_player_and_needs_the_login() {
        let (app, _d) = app(Some("tok"));
        with_cue_as(&app, Some("Bearer tok")).await;
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p2","name":"Two"}),
            Some("Bearer tok"),
        )
        .await;
        let auth = Some("Bearer tok");
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"password":"geheim"}),
            auth,
        )
        .await;
        let own = crate::pages::own_router(app.clone(), "p1".into());
        // Without the login nothing but the login page.
        assert_eq!(
            page_req(&own, "GET", "/", Value::Null, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            page_req(&own, "GET", "/api/v1/state", Value::Null, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            page_req(&own, "POST", "/api/v1/players/p1/go", Value::Null, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        let (st, h, _) = page_req(&own, "POST", "/login", json!({"password":"geheim"}), None).await;
        assert_eq!(st, StatusCode::NO_CONTENT);
        let cookie = h[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let c = Some(cookie.as_str());
        assert_eq!(
            page_req(&own, "GET", "/", Value::Null, c).await.0,
            StatusCode::OK
        );
        // The state holds only this player.
        let (st, _, body) = page_req(&own, "GET", "/api/v1/state", Value::Null, c).await;
        assert_eq!(st, StatusCode::OK);
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["players"].as_array().unwrap().len(), 1);
        assert_eq!(v["players"][0]["id"], "p1");
        // Its transport works without an API token (the login replaces it) ...
        let (st, _, b) = page_req(&own, "POST", "/api/v1/players/p1/go", Value::Null, c).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        // ... nothing else does.
        for (m, uri) in [
            ("POST", "/api/v1/players/p2/go"),
            ("POST", "/api/v1/panic"),
            ("PUT", "/api/v1/mode"),
            ("PUT", "/api/v1/players/p1/web"),
            ("PUT", "/api/v1/players/p1/cues"),
            ("GET", "/api/v1/show"),
            ("GET", "/player/p2"),
            ("GET", "/metrics"),
        ] {
            assert_eq!(
                page_req(&own, m, uri, json!({}), c).await.0,
                StatusCode::NOT_FOUND,
                "{m} {uri}"
            );
        }
        // The page switched off: the port answers 404 at once.
        call(
            &app,
            "PUT",
            "/api/v1/players/p1/web",
            json!({"enabled":false}),
            auth,
        )
        .await;
        assert_eq!(
            page_req(&own, "GET", "/", Value::Null, c).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn an_open_own_port_without_password_leaves_the_api_token_alone() {
        let (app, _d) = app(Some("tok"));
        with_cue_as(&app, Some("Bearer tok")).await;
        let own = crate::pages::own_router(app.clone(), "p1".into());
        assert_eq!(
            page_req(&own, "GET", "/", Value::Null, None).await.0,
            StatusCode::OK
        );
        // No password, so no stand-in for the token: the call is refused like on the main port.
        assert_eq!(
            page_req(&own, "POST", "/api/v1/players/p1/go", Value::Null, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn the_export_lists_files_with_checksums_and_is_edit_mode_only() {
        let (app, dir) = app(None);
        with_cue(&app).await;
        let (st, doc) = call(&app, "GET", "/api/v1/config/export", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(doc["format"], "mxl-audio-player-config");
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["players"][0]["id"], "p1");
        let want = crate::config_io::sha256_file(&dir.path().join("long.wav")).unwrap();
        assert_eq!(doc["files"][0]["name"], "long.wav");
        assert_eq!(doc["files"][0]["sha256"], want.as_str());
        assert!(!doc.to_string().to_lowercase().contains("token"));
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(&app, "GET", "/api/v1/config/export", Value::Null, None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(&app, "POST", "/api/v1/config/import", doc, None).await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn export_renders_a_layer_to_a_download_or_the_library() {
        let (app, dir) = app(None);
        let post = |v: Value| {
            (
                v.to_string().into_bytes(),
                [("content-type", "application/json")],
            )
        };
        let (body, h) = post(json!({
            "file":"long.wav","in_frame":1000,"out_frame":3000,"fade_in_ms":10,
            "channels":[0,0],"format":"pcm24","target":"download","name":"cut"
        }));
        let (st, hd, data) = raw(&app, "POST", "/api/v1/export", &h, body).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(hd["content-type"], "audio/wav");
        assert!(hd["content-disposition"]
            .to_str()
            .unwrap()
            .contains("filename=\"cut.wav\""));
        let r = hound::WavReader::new(std::io::Cursor::new(data)).unwrap();
        assert_eq!(
            (r.spec().channels, r.spec().bits_per_sample, r.duration()),
            (2, 24, 2000)
        );
        // nothing is left in the hidden directory
        let left = std::fs::read_dir(dir.path().join(".uploads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
        // library: stored, not over an existing file unless allowed, only in edit mode
        let lib = |extra: Value| {
            let mut v = json!({"file":"long.wav","out_frame":480,"format":"f32","target":"library","name":"sub/new"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            post(v)
        };
        let (b, h) = lib(json!({}));
        let (st, _, out) = raw(&app, "POST", "/api/v1/export", &h, b).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&out));
        let (n, _) = crate::decode::decode(&dir.path().join("sub/new.wav"))
            .map(|(c, d)| (d.len() / c, c))
            .unwrap();
        assert_eq!(n, 480);
        let (b, h) = lib(json!({}));
        let (st, _, _) = raw(&app, "POST", "/api/v1/export", &h, b).await;
        assert_eq!(st, StatusCode::CONFLICT, "no overwrite by default");
        let (b, h) = lib(json!({"overwrite":true,"out_frame":240}));
        let (st, _, _) = raw(&app, "POST", "/api/v1/export", &h, b).await;
        assert_eq!(st, StatusCode::OK);
        // bad names, ranges, channels, target
        for bad in [
            json!({"name":"../evil"}),
            json!({"name":"/abs"}),
            json!({"name":".hidden"}),
            json!({"name":"a\\b"}),
            json!({"file":"../x.wav"}),
            json!({"in_frame":10,"out_frame":5}),
            json!({"out_frame":999_999_999}),
            json!({"channels":[9]}),
            json!({"fade_in_ms":99_999}),
            json!({"target":"mail"}),
        ] {
            let mut v = json!({"name":"fresh"});
            for (k, x) in bad.as_object().unwrap() {
                v[k] = x.clone();
            }
            let (b, h) = lib(v);
            let (st, _, _) = raw(&app, "POST", "/api/v1/export", &h, b).await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
        }
        assert!(!dir.path().join("evil.wav").exists());
        // show mode: the library write is refused, the download still works
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (b, h) = lib(json!({"name":"later"}));
        let (st, _, _) = raw(&app, "POST", "/api/v1/export", &h, b).await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert!(!dir.path().join("later.wav").exists());
        let (b, h) = lib(json!({"target":"download"}));
        let (st, _, _) = raw(&app, "POST", "/api/v1/export", &h, b).await;
        assert_eq!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn export_never_replaces_a_file_that_cues_use() {
        let (app, _dir) = app(None);
        with_cue(&app).await;
        let body = json!({"file":"long.wav","out_frame":480,"target":"library","name":"long.wav","overwrite":true});
        let (st, b) = call(&app, "POST", "/api/v1/export", body, None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
    }

    #[tokio::test]
    async fn import_reports_missing_and_changed_files_and_accepts_the_old_shape() {
        let (app, dir) = app(None);
        with_cue(&app).await;
        let (_, doc) = call(&app, "GET", "/api/v1/config/export", Value::Null, None).await;
        // a changed file
        crate::session::tests::wav(dir.path(), "long.wav", 2, 100, 0.1);
        let (st, b) = call(&app, "POST", "/api/v1/config/import", doc.clone(), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(b["mismatch"][0]["name"], "long.wav");
        let (st, _) = call(
            &app,
            "POST",
            "/api/v1/config/import?ignore_checksum=1",
            doc.clone(),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        // a missing file changes nothing
        std::fs::remove_file(dir.path().join("long.wav")).unwrap();
        let (st, b) = call(&app, "POST", "/api/v1/config/import", doc.clone(), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(b["missing"], json!(["long.wav"]));
        // the old bare show, newer and foreign versions
        crate::session::tests::wav(dir.path(), "long.wav", 2, 48_000, 0.5);
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        let (st, _) = call(&app, "POST", "/api/v1/config/import", show, None).await;
        assert_eq!(st, StatusCode::OK);
        let mut newer = doc.clone();
        newer["version"] = json!(2);
        let (st, b) = call(&app, "POST", "/api/v1/config/import", newer, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{b}");
    }

    fn package_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn a_package_round_trips_into_an_empty_library() {
        let (a, dir_a) = app(None);
        with_cue(&a).await;
        let (st, _, zip) = raw(&a, "GET", "/api/v1/config/package", &[], Vec::new()).await;
        assert_eq!(st, StatusCode::OK);
        let (b, dir_b) = app(None);
        std::fs::remove_file(dir_b.path().join("long.wav")).unwrap();
        let (st, _, body) = raw(&b, "POST", "/api/v1/config/package", &[], zip.clone()).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        assert_eq!(
            std::fs::read(dir_a.path().join("long.wav")).unwrap(),
            std::fs::read(dir_b.path().join("long.wav")).unwrap()
        );
        let (_, state) = call(&b, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["id"], "p1");
        // the same package again: the file is recognised by its checksum
        let (st, _, body) = raw(&b, "POST", "/api/v1/config/package", &[], zip.clone()).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["skipped"],
            1
        );
        // nothing is left in the scratch directory
        let left = std::fs::read_dir(dir_b.path().join(".uploads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
        // another file with the same name: conflict, or a free name with `rename`
        crate::session::tests::wav(dir_b.path(), "long.wav", 2, 100, 0.2);
        let (st, _, body) = raw(&b, "POST", "/api/v1/config/package", &[], zip.clone()).await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["conflicts"],
            json!(["long.wav"])
        );
        let (st, _, _) = raw(
            &b,
            "POST",
            "/api/v1/config/package?on_conflict=rename",
            &[],
            zip,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert!(dir_b.path().join("long-2.wav").exists());
        let (_, show) = call(&b, "GET", "/api/v1/show", Value::Null, None).await;
        assert_eq!(
            show["players"][0]["cues"][0]["layers"][0]["file"],
            "long-2.wav"
        );
    }

    async fn stereo_out(app: &Arc<AppState>) {
        let (st, b) = call(
            app,
            "PUT",
            "/api/v1/outputs",
            json!({"outputs":[{"key":"main","player":"p1","kind":"stereo"}]}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
    }

    fn zip_bytes(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, d) in entries {
            z.start_file(*n, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[tokio::test]
    async fn import_from_zip_follows_the_list() {
        let (app, dir) = app(None);
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        stereo_out(&app).await;
        let csv = "Number,Type,Name,File Target\n\
                   1,audio,\"Opener, loud\",audio/b.wav\n\
                   ,section,Break,\n\
                   2,video,Clip,clip.mp4\n\
                   3,audio,Again,audio/b.wav\n\
                   4,audio,Lost,audio/zz.wav\n\
                   5,audio,Third,audio/a10.wav\n";
        let zip = zip_bytes(&[
            ("audio-files.csv", csv.as_bytes().to_vec()),
            ("audio/b.wav", wav_bytes(480, 0.1)),
            ("audio/a10.wav", wav_bytes(480, 0.2)),
            ("audio/a2.wav", wav_bytes(480, 0.3)),
        ]);
        let url = "/api/v1/players/p1/import-zip?name=My%20Show.zip";
        let (st, _, body) = raw(&app, "POST", url, &[], zip.clone()).await;
        let r: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(st, StatusCode::OK, "{r}");
        assert_eq!(r["cues_added"], 3);
        assert_eq!(r["files_extracted"], 2);
        assert_eq!(r["missing"], json!(["audio/zz.wav"]));
        assert_eq!(r["ignored_rows"], 1);
        assert_eq!(r["skipped_types"], json!(["video"]));
        assert_eq!(r["unlisted"], json!(["a2.wav"]));
        assert!(dir.path().join("My Show/b.wav").exists());
        assert!(!dir.path().join("My Show/a2.wav").exists());
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        let cues = &show["players"][0]["cues"];
        let names: Vec<&str> = cues
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Opener, loud", "Again", "Third"]);
        assert_eq!(cues[0]["layers"][0]["file"], "My Show/b.wav");
        assert_eq!(cues[0]["layers"][0]["channels"], json!([0, 0]));
        // append once more: the files are reused, the cues are added
        let (st, _, body) = raw(
            &app,
            "POST",
            &format!("{url}&append_unlisted=true"),
            &[],
            zip.clone(),
        )
        .await;
        let r: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(st, StatusCode::OK, "{r}");
        assert_eq!(r["cues_added"], 4);
        assert_eq!(r["files_reused"], 2);
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        assert_eq!(show["players"][0]["cues"].as_array().unwrap().len(), 7);
        // replace
        let (st, _, _) = raw(&app, "POST", &format!("{url}&mode=replace"), &[], zip).await;
        assert_eq!(st, StatusCode::OK);
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        assert_eq!(show["players"][0]["cues"].as_array().unwrap().len(), 3);
        // nothing is left in the scratch directory
        let left = std::fs::read_dir(dir.path().join(".uploads"))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn import_from_zip_without_a_list_sorts_naturally_and_refuses_bad_zips() {
        let (app, dir) = app(None);
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            None,
        )
        .await;
        stereo_out(&app).await;
        let zip = zip_bytes(&[
            ("pack/10 last.wav", wav_bytes(480, 0.1)),
            ("pack/2 first.wav", wav_bytes(480, 0.1)),
            ("pack/notes.txt", b"x".to_vec()),
        ]);
        let url = "/api/v1/players/p1/import-zip?name=pack.zip";
        let (st, _, body) = raw(&app, "POST", url, &[], zip).await;
        assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let (_, show) = call(&app, "GET", "/api/v1/show", Value::Null, None).await;
        let cues = &show["players"][0]["cues"];
        assert_eq!(cues[0]["name"], "2 first");
        assert_eq!(cues[1]["name"], "10 last");
        assert_eq!(cues[0]["layers"][0]["file"], "pack/2 first.wav");
        // a path that leaves the folder: refused, nothing written
        let evil = zip_bytes(&[("../evil.wav", wav_bytes(480, 0.1))]);
        let (st, _, _) = raw(&app, "POST", url, &[], evil).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert!(!dir.path().parent().unwrap().join("evil.wav").exists());
        // not a ZIP, no audio, unknown player, show mode
        let (st, _, _) = raw(&app, "POST", url, &[], b"nope".to_vec()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let empty = zip_bytes(&[("a.txt", b"x".to_vec())]);
        let (st, _, _) = raw(&app, "POST", url, &[], empty).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _, _) = raw(
            &app,
            "POST",
            "/api/v1/players/nope/import-zip",
            &[],
            Vec::new(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (st, _, _) = raw(&app, "POST", &format!("{url}&mode=x"), &[], Vec::new()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _, _) = raw(&app, "POST", url, &[], Vec::new()).await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn save_memory_limits_the_preload_and_go_reports_loading() {
        let (app, dir) = app(None);
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            None,
        )
        .await;
        stereo_out(&app).await;
        let mut cues = Vec::new();
        for i in 0..5 {
            let n = format!("m{i}.wav");
            crate::session::tests::wav(dir.path(), &n, 1, 4800, 0.1);
            cues.push(json!({"name": format!("c{i}"), "layers":[{"file": n, "output": "main"}]}));
        }
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/cues",
            json!({ "cues": cues }),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, pre) = call(&app, "GET", "/api/v1/preload", Value::Null, None).await;
        assert_eq!(pre["files_total"], 5);
        // bad window, not a cue-list player
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/save-memory",
            json!({"on":true,"window":0}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/save-memory",
            json!({"on":true,"window":2}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(state["players"][0]["save_memory"], true);
        assert_eq!(state["players"][0]["memory_window"], 2);
        let (_, pre) = call(&app, "GET", "/api/v1/preload", Value::Null, None).await;
        assert_eq!(pre["files_total"], 2, "only the window counts");
        // show mode: the clips behind the window go, the missing file of a later cue is still found
        let (st, b) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let loaded = app.session.lock().unwrap().clips().loaded_bytes();
        assert_eq!(loaded, 2 * 4800 * 4);
        let (st, b) = call(&app, "POST", "/api/v1/players/p1/go", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["state"], "started");
        let (st, b) = call(
            &app,
            "POST",
            "/api/v1/players/p1/play",
            json!({"cue": 4}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        assert_eq!(b["state"], "loading");
        assert!(b["voice"].is_null());
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"edit"}), None).await;
        // a file that is gone is found when the show mode is released, also when its cue is far away
        std::fs::remove_file(dir.path().join("m3.wav")).unwrap();
        let (st, b) = call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
        assert_eq!(b["missing"], json!(["m3.wav"]));
        // off again: every file is in memory for the cues
        crate::session::tests::wav(dir.path(), "m3.wav", 1, 4800, 0.1);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/save-memory",
            json!({"on":false}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (_, pre) = call(&app, "GET", "/api/v1/preload", Value::Null, None).await;
        assert_eq!(pre["files_total"], 5);
        assert_eq!(
            app.session.lock().unwrap().clips().loaded_bytes(),
            5 * 4800 * 4
        );
    }

    #[tokio::test]
    async fn the_as_run_log_records_through_the_api_and_can_be_read_and_deleted() {
        let (app, _dir) = app(None);
        call(
            &app,
            "POST",
            "/api/v1/players",
            json!({"id":"p1","name":"One"}),
            None,
        )
        .await;
        stereo_out(&app).await;
        let body = json!({"cues":[
            {"name":"Intro, \"loud\"","layers":[{"file":"long.wav","output":"main"}]},
            {"name":"Two","layers":[{"file":"short.wav","output":"main"}]}]});
        call(&app, "PUT", "/api/v1/players/p1/cues", body, None).await;
        // off by default
        let (_, st) = call(&app, "GET", "/api/v1/log/settings", Value::Null, None).await;
        assert_eq!(
            st,
            json!({"enabled":false,"retention_days":30,"max_mb":50,"min_free_mb":100,"show_only":true})
        );
        raw(&app, "POST", "/api/v1/players/p1/go", &[], Vec::new()).await;
        app.asrun.flush();
        let (_, log) = call(&app, "GET", "/api/v1/log", Value::Null, None).await;
        assert_eq!(
            log["events"].as_array().unwrap().len(),
            0,
            "off: nothing written"
        );
        // bad values
        for bad in [
            json!({"max_mb":0}),
            json!({"retention_days":99999}),
            json!({"min_free_mb":u64::MAX}),
        ] {
            let (st, _) = call(&app, "PUT", "/api/v1/log/settings", bad, None).await;
            assert_eq!(st, StatusCode::BAD_REQUEST);
        }
        let (st, s) = call(
            &app,
            "PUT",
            "/api/v1/log/settings",
            json!({"enabled":true,"retention_days":7,"show_only":false}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{s}");
        assert_eq!(s["show_only"], false);
        let (_, again) = call(&app, "GET", "/api/v1/log/settings", Value::Null, None).await;
        assert_eq!(again["show_only"], false);
        assert_eq!(
            (
                s["enabled"].clone(),
                s["retention_days"].clone(),
                s["max_mb"].clone()
            ),
            (json!(true), json!(7), json!(50))
        );
        // a start from the UI (header), one without header, one from a console, then a stop
        raw(&app, "POST", "/api/v1/players/p1/stop", &[], Vec::new()).await;
        let (st0, _, b0) = raw(
            &app,
            "POST",
            "/api/v1/players/p1/play",
            &[("x-source", "UI"), ("content-type", "application/json")],
            b"{\"cue\":0}".to_vec(),
        )
        .await;
        assert_eq!(st0, StatusCode::OK, "{}", String::from_utf8_lossy(&b0));
        raw(
            &app,
            "POST",
            "/api/v1/players/p1/play",
            &[
                ("x-source", "console"),
                ("content-type", "application/json"),
            ],
            b"{\"cue\":1}".to_vec(),
        )
        .await;
        raw(
            &app,
            "POST",
            "/api/v1/players/p1/go",
            &[("x-source", "bad value!!")],
            Vec::new(),
        )
        .await;
        app.asrun.flush();
        let (_, log) = call(&app, "GET", "/api/v1/log", Value::Null, None).await;
        let ev = log["events"].as_array().unwrap();
        let kinds: Vec<(String, String)> = ev
            .iter()
            .map(|e| {
                (
                    e["event"].as_str().unwrap().into(),
                    e["source"].as_str().unwrap().into(),
                )
            })
            .collect();
        // the stop of the cue that the first Go (log still off) had started comes first
        assert_eq!(kinds[0], ("stop".into(), "api".into()), "{kinds:?}");
        assert_eq!(kinds[1], ("start".into(), "ui".into()));
        assert_eq!(kinds[2], ("start".into(), "console".into()));
        assert_eq!(kinds[3].1, "badvalue");
        assert_eq!(ev[1]["cue"], "1");
        assert_eq!(ev[1]["cue_name"], "Intro, \"loud\"");
        assert_eq!(ev[1]["files"], json!(["long.wav"]));
        assert_eq!(ev[1]["player_name"], "One");
        // filters
        let (_, f) = call(&app, "GET", "/api/v1/log?player=nobody", Value::Null, None).await;
        assert_eq!(f["events"].as_array().unwrap().len(), 0);
        let (st, _) = call(&app, "GET", "/api/v1/log?from=garbage", Value::Null, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _) = call(&app, "GET", "/api/v1/log?format=xml", Value::Null, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (_, f) = call(
            &app,
            "GET",
            "/api/v1/log?from=2000-01-01&to=2000-01-02",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(f["events"].as_array().unwrap().len(), 0);
        let (_, f) = call(
            &app,
            "GET",
            "/api/v1/log?from=2000-01-01",
            Value::Null,
            None,
        )
        .await;
        assert!(f["events"].as_array().unwrap().len() >= 4);
        // CSV
        let (st, h, csv) = raw(&app, "GET", "/api/v1/log?format=csv", &[], Vec::new()).await;
        assert_eq!(st, StatusCode::OK);
        assert!(h["content-type"].to_str().unwrap().starts_with("text/csv"));
        assert!(h["content-disposition"]
            .to_str()
            .unwrap()
            .contains("as-run-log.csv"));
        let csv = String::from_utf8(csv).unwrap();
        assert!(csv.starts_with(
            "time_utc,time_local,timecode,player,player_name,cue,cue_name,files,event,source\r\n"
        ));
        assert!(csv.contains("\"Intro, \"\"loud\"\"\""), "{csv}");
        // status
        let (_, status) = call(&app, "GET", "/api/v1/log/status", Value::Null, None).await;
        assert_eq!(status["files"], 1);
        assert!(status["entries"].as_u64().unwrap() >= 4);
        assert!(status["bytes"].as_u64().unwrap() > 0);
        // reading works in show mode, changing does not
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(&app, "GET", "/api/v1/log", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/log/settings",
            json!({"enabled":false}),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _) = call(&app, "DELETE", "/api/v1/log", Value::Null, None).await;
        assert_eq!(st, StatusCode::CONFLICT);
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"edit"}), None).await;
        // delete: a bad date, a day in the past (keeps today), everything
        let (st, _) = call(
            &app,
            "DELETE",
            "/api/v1/log?before=yesterday",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (_, d) = call(
            &app,
            "DELETE",
            "/api/v1/log?before=2000-01-01",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(d["deleted_files"], 0);
        let (_, d) = call(&app, "DELETE", "/api/v1/log", Value::Null, None).await;
        assert_eq!(d["deleted_files"], 1);
        let (_, status) = call(&app, "GET", "/api/v1/log/status", Value::Null, None).await;
        assert_eq!(status["files"], 0);
        // a new entry starts a new file
        raw(&app, "POST", "/api/v1/players/p1/stop", &[], Vec::new()).await;
        raw(
            &app,
            "POST",
            "/api/v1/players/p1/play",
            &[("content-type", "application/json")],
            b"{\"cue\":1}".to_vec(),
        )
        .await;
        app.asrun.flush();
        let (_, status) = call(&app, "GET", "/api/v1/log/status", Value::Null, None).await;
        assert_eq!(status["files"], 1);
        // recent warnings and errors
        let (st, ev) = call(&app, "GET", "/api/v1/log/events", Value::Null, None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(ev["events"].is_array());
    }

    #[test]
    fn the_source_label_is_cleaned() {
        assert_eq!(source_label_of(None), "api");
        assert_eq!(source_label_of(Some("")), "api");
        assert_eq!(source_label_of(Some("MIDI")), "midi");
        assert_eq!(source_label_of(Some("fader start!")), "faderstart");
        assert_eq!(
            source_label_of(Some("a-very-long-label-that-goes-on")),
            "a-very-long-labe"
        );
        assert_eq!(source_label_of(Some("!!!")), "api");
    }

    #[tokio::test]
    async fn bad_packages_are_refused() {
        let (app, dir) = app(None);
        let doc = br#"{"format":"mxl-audio-player-config","version":1,"outputs":[],"players":[],"files":[]}"#;
        let evil = package_of(&[
            ("config.json", doc),
            ("audio/../evil.wav", &wav_bytes(10, 0.1)),
        ]);
        let (st, _, _) = raw(&app, "POST", "/api/v1/config/package", &[], evil).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert!(!dir.path().parent().unwrap().join("evil.wav").exists());
        let abs = package_of(&[
            ("config.json", doc),
            ("audio//etc/x.wav", &wav_bytes(10, 0.1)),
        ]);
        assert_eq!(
            raw(&app, "POST", "/api/v1/config/package", &[], abs)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let none = package_of(&[("audio/a.wav", &wav_bytes(10, 0.1))]);
        assert_eq!(
            raw(&app, "POST", "/api/v1/config/package", &[], none)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            raw(
                &app,
                "POST",
                "/api/v1/config/package",
                &[],
                b"not a zip".to_vec()
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        let bad_sum = br#"{"format":"mxl-audio-player-config","version":1,"outputs":[],"players":[],"files":[{"name":"a.wav","size":1,"sha256":"00"}]}"#;
        let z = package_of(&[
            ("config.json", bad_sum),
            ("audio/a.wav", &wav_bytes(10, 0.1)),
        ]);
        assert_eq!(
            raw(&app, "POST", "/api/v1/config/package", &[], z).await.0,
            StatusCode::BAD_REQUEST
        );
        assert!(!dir.path().join("a.wav").exists());
        // a non-audio file in the package
        let txt = package_of(&[("config.json", doc), ("audio/a.txt", b"hello")]);
        assert_eq!(
            raw(&app, "POST", "/api/v1/config/package", &[], txt)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        // show mode
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let ok = package_of(&[("config.json", doc)]);
        assert_eq!(
            raw(&app, "POST", "/api/v1/config/package", &[], ok).await.0,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn a_file_that_cues_use_cannot_be_replaced() {
        let (app, dir) = app(None);
        with_cue(&app).await;
        let before = std::fs::read(dir.path().join("long.wav")).unwrap();
        let data = wav_bytes(5000, 0.25);
        let (st, _, b) = raw(&app, "PUT", "/api/v1/library/long.wav", &[], data.clone()).await;
        assert_eq!(st, StatusCode::CONFLICT, "{}", String::from_utf8_lossy(&b));
        assert_eq!(std::fs::read(dir.path().join("long.wav")).unwrap(), before);
        // a new name is fine, and so is a file no cue uses
        let (st, ..) = raw(&app, "PUT", "/api/v1/library/other.wav", &[], data.clone()).await;
        assert_eq!(st, StatusCode::OK);
        let (st, ..) = raw(&app, "PUT", "/api/v1/library/other.wav", &[], data).await;
        assert_eq!(st, StatusCode::OK);
    }

    #[tokio::test]
    async fn uploads_in_chunks_resume_and_leave_nothing_behind() {
        let (app, dir) = app(None);
        let data = wav_bytes(5000, 0.25);
        let total = data.len();
        let put = |app: &Arc<AppState>, a: usize, b: usize| {
            let range = format!("bytes {a}-{}/{total}", b - 1);
            let chunk = data[a..b].to_vec();
            let app = app.clone();
            async move {
                raw(
                    &app,
                    "PUT",
                    "/api/v1/library/sub/new.wav",
                    &[("content-range", &range)],
                    chunk,
                )
                .await
            }
        };
        let (st, _, b) = put(&app, 0, 10_000).await;
        assert_eq!(st, StatusCode::ACCEPTED);
        assert_eq!(
            serde_json::from_slice::<Value>(&b).unwrap()["received"],
            10_000
        );
        // not listed, not in the library yet
        let (_, lib) = call(&app, "GET", "/api/v1/library", Value::Null, None).await;
        assert!(lib["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["name"] != "sub/new.wav"));
        assert!(!lib.to_string().contains(".uploads"));
        // a chunk that does not follow: 409 says how much is there
        let (st, h, b) = put(&app, 12_000, 14_000).await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(h["content-range"], "bytes */10000");
        assert_eq!(
            serde_json::from_slice::<Value>(&b).unwrap()["received"],
            10_000
        );
        let (_, st) = call(
            &app,
            "GET",
            "/api/v1/uploads/sub/new.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st["received"], 10_000);
        // resume
        assert_eq!(put(&app, 10_000, 16_000).await.0, StatusCode::ACCEPTED);
        let (st, _, _) = put(&app, 16_000, total).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(std::fs::read(dir.path().join("sub/new.wav")).unwrap(), data);
        let (_, st) = call(
            &app,
            "GET",
            "/api/v1/uploads/sub/new.wav",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st["received"], 0);
        // a broken file leaves nothing, whole body or chunked
        let junk = vec![7u8; 3000];
        let (st, _, _) = raw(&app, "PUT", "/api/v1/library/junk.wav", &[], junk.clone()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _, _) = raw(
            &app,
            "PUT",
            "/api/v1/library/junk2.wav",
            &[("content-range", "bytes 0-2999/3000")],
            junk,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert!(!dir.path().join("junk.wav").exists() && !dir.path().join("junk2.wav").exists());
        let left = std::fs::read_dir(dir.path().join(".uploads"))
            .unwrap()
            .count();
        assert_eq!(left, 0);
        // a chunk of the wrong length, and bad headers
        let (st, _, _) = raw(
            &app,
            "PUT",
            "/api/v1/library/x.wav",
            &[("content-range", "bytes 0-99/200")],
            vec![0; 50],
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, _, _) = raw(
            &app,
            "PUT",
            "/api/v1/library/x.wav",
            &[("content-range", "items 0-1/2")],
            vec![0; 2],
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // show mode: no upload
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _, _) = raw(
            &app,
            "PUT",
            "/api/v1/library/y.wav",
            &[],
            wav_bytes(10, 0.1),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[test]
    fn stale_uploads_are_removed_at_start() {
        let d = tempfile::tempdir().unwrap();
        let up = crate::config_io::uploads_dir(d.path()).unwrap();
        std::fs::write(up.join("part-a.wav"), b"x").unwrap();
        crate::config_io::cleanup_uploads(d.path());
        assert!(!d.path().join(".uploads").exists());
        crate::config_io::cleanup_uploads(d.path()); // nothing there: no error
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
    async fn the_analysis_of_a_file_no_cue_uses_does_not_load_it() {
        let (app, d) = app(None);
        crate::session::tests::wav(d.path(), "eight.wav", 8, 48_000 * 2 + 77, 0.25);
        let q = "/api/v1/analysis?file=eight.wav&buckets=50&from=100&to=90000&stats=1";
        let (st, disk) = call(&app, "GET", q, Value::Null, None).await;
        assert_eq!(st, StatusCode::OK, "{disk}");
        assert_eq!(disk["channels"], 8);
        assert!((disk["peak"].as_f64().unwrap() - 0.25).abs() < 1e-6);
        // again: the numbers are remembered, the picture is drawn again
        let (_, again) = call(&app, "GET", q, Value::Null, None).await;
        assert_eq!(disk, again);
        for (m, u, b) in [
            (
                "GET",
                "/api/v1/analysis?file=eight.wav&channel=7",
                Value::Null,
            ),
            ("POST", "/api/v1/analysis/bpm?file=eight.wav", Value::Null),
            (
                "POST",
                "/api/v1/export",
                json!({"file":"eight.wav","target":"library","name":"copy","in_frame":4000,"out_frame":9000,"channels":[7,0],"fade_in_ms":10}),
            ),
        ] {
            let (st, r) = call(&app, m, u, b, None).await;
            assert_eq!(st, StatusCode::OK, "{u}: {r}");
        }
        let clips = app.session.lock().unwrap().clips().clone();
        assert_eq!(clips.loaded_bytes(), 0);
        // the same answers with the file in memory
        clips.load("eight.wav").unwrap();
        let (_, ram) = call(&app, "GET", q, Value::Null, None).await;
        assert_eq!(disk, ram);
        call(
            &app,
            "POST",
            "/api/v1/export",
            json!({"file":"eight.wav","target":"library","name":"copy2","in_frame":4000,"out_frame":9000,"channels":[7,0],"fade_in_ms":10}),
            None,
        )
        .await;
        assert_eq!(
            std::fs::read(d.path().join("copy.wav")).unwrap(),
            std::fs::read(d.path().join("copy2.wav")).unwrap()
        );
    }

    #[tokio::test]
    async fn a_cue_whose_file_does_not_fit_in_memory_is_refused_and_leaves_nothing_behind() {
        let (app, d) = app(None);
        two_cues(&app).await;
        let before = app.session.lock().unwrap().clips().loaded_bytes();
        crate::session::tests::wav(d.path(), "eight.wav", 8, 48_000 * 2, 0.25);
        crate::session::tests::wav(d.path(), "small.wav", 1, 4_800, 0.25);
        limit(&app, before + 1_000_000, 200_000);
        let cues = json!({"cues":[
            {"name":"S","layers":[{"file":"small.wav","output":"main"}]},
            {"name":"E","layers":[{"file":"eight.wav","output":"main","channels":[0,1]}]}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/p1/cues", cues, None).await;
        assert_eq!(st, StatusCode::CONFLICT, "{b}");
        let text = b["error"].as_str().unwrap();
        assert!(
            text.starts_with("not enough memory for eight.wav: it needs 3 MB"),
            "{text}"
        );
        assert_eq!(app.session.lock().unwrap().clips().loaded_bytes(), before);
        // its waveform still works, it comes from the disk
        let (st, _) = call(
            &app,
            "GET",
            "/api/v1/analysis?file=eight.wav&stats=1",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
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
    async fn fader_start_is_set_checked_and_starts_and_stops_the_player() {
        let (app, _d) = app(None);
        two_cues(&app).await;
        let id = "0f6b2f0a-6c3c-4f5e-8f55-1f6a1b2c3d4e";
        let cfg = json!({"enabled": false, "url": "ws://192.0.2.10:3002/x", "source_id": id,
            "on_open": "go", "on_close": "pause"});
        // an invalid setting is refused only when it is switched on
        let bad = json!({"enabled": true, "url": "http://192.0.2.10/x", "source_id": id});
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/fader-start", bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, b) = call(
            &app,
            "PUT",
            "/api/v1/players/p1/fader-start",
            cfg.clone(),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let (_, l) = call(&app, "GET", "/api/v1/fader-start", Value::Null, None).await;
        assert_eq!(l["players"], json!([]), "switched off: no connection");
        let pl = |app: &Arc<AppState>| app.session.lock().unwrap().snapshot().players[0].state;
        let fader = |app: &Arc<AppState>| {
            app.session.lock().unwrap().snapshot().players[0]
                .fader
                .clone()
        };
        let c = fader(&app);
        assert_eq!(
            (c.on_open, c.on_close),
            (crate::events::OnOpen::Go, crate::events::OnClose::Pause)
        );
        // open: Go starts the standby cue, close: pause, open again: continue, close twice
        app.fader_act("p1", &c, true);
        assert_eq!(pl(&app), crate::session::Transport::Playing);
        assert_eq!(app.session.lock().unwrap().snapshot().players[0].standby, 1);
        app.fader_act("p1", &c, true);
        assert_eq!(
            app.session.lock().unwrap().snapshot().players[0]
                .active
                .len(),
            1,
            "open again: no second start"
        );
        app.fader_act("p1", &c, false);
        assert_eq!(pl(&app), crate::session::Transport::Paused);
        app.fader_act("p1", &c, true);
        assert_eq!(pl(&app), crate::session::Transport::Playing);
        let stop = crate::events::FaderCfg {
            on_close: crate::events::OnClose::Stop,
            ..c.clone()
        };
        app.fader_act("p1", &stop, false);
        assert_eq!(pl(&app), crate::session::Transport::Stopped);
        // «none» does nothing
        let none = crate::events::FaderCfg {
            on_open: crate::events::OnOpen::None,
            ..c
        };
        app.fader_act("p1", &none, true);
        assert_eq!(pl(&app), crate::session::Transport::Stopped);
        // part of the show, and edit mode only
        assert!(app.session.lock().unwrap().export_show().players[0]
            .fader
            .url
            .starts_with("ws://"));
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(&app, "PUT", "/api/v1/players/p1/fader-start", cfg, None).await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn a_pad_fader_is_set_listed_and_applause_layers_on_every_open() {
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
            {"index":0,"label":"Applause","cue":{"name":"a","layers":[{"file":"long.wav","output":"main"}]},"retrigger":"overlay"},
            {"index":1,"label":"Hit","cue":{"name":"h","layers":[{"file":"short.wav","output":"aux"}]}}]}]});
        let (st, b) = call(&app, "PUT", "/api/v1/players/w/banks", banks, None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        let id = "0f6b2f0a-6c3c-4f5e-8f55-1f6a1b2c3d4e";
        let url = "/api/v1/players/w/pads/0/0/fader-start";
        let bad = json!({"enabled": true, "url": "http://192.0.2.10/x", "source_id": id});
        let (st, _) = call(&app, "PUT", url, bad, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let cfg = json!({"enabled": true, "url": "ws://192.0.2.10:3002/x", "source_id": id});
        let (st, b) = call(&app, "PUT", url, cfg.clone(), None).await;
        assert_eq!(st, StatusCode::OK, "{b}");
        // the same source on a second pad: one connection
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/w/pads/0/1/fader-start",
            cfg.clone(),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, _) = call(
            &app,
            "PUT",
            "/api/v1/players/w/pads/0/7/fader-start",
            cfg,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        let (_, l) = call(&app, "GET", "/api/v1/fader-start", Value::Null, None).await;
        assert_eq!(l["players"], json!([]));
        assert_eq!(l["pads"].as_array().unwrap().len(), 2);
        assert_eq!(l["pads"][0]["player"], "w");
        assert_eq!(
            l["pads"][0]["config"]["on_close"], "fade",
            "fade is the default"
        );
        let (_, state) = call(&app, "GET", "/api/v1/state", Value::Null, None).await;
        assert_eq!(
            state["players"][0]["banks"][0]["pads"][0]["fader"]["source_id"],
            id
        );
        // every open of the fader starts a new instance on top
        let c = app.session.lock().unwrap().fader_pads().remove(0).3;
        for _ in 0..3 {
            app.fader_act("pad:w:0:0", &c, true);
        }
        let n = |app: &Arc<AppState>| {
            app.session.lock().unwrap().snapshot().players[0]
                .active
                .len()
        };
        assert_eq!(n(&app), 3);
        app.fader_act("pad:w:0:0", &c, false);
        assert_eq!(n(&app), 0, "the close fades out what the fader started");
        // edit mode only
        call(&app, "PUT", "/api/v1/mode", json!({"mode":"show"}), None).await;
        let (st, _) = call(&app, "PUT", url, json!({"enabled": false}), None).await;
        assert_eq!(st, StatusCode::CONFLICT);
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
        assert!(m.contains("mxl_audio_player_audio_load_percent "));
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
