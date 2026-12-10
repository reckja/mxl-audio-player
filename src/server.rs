//! The web port: `/livez`, `/readyz` and `/metrics` (V7). The API, WebSocket and
//! web UI join it in steps 3 and 4.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use crate::engine::Shared;
use crate::session::Session;

/// What the probes and the metrics read.
pub struct AppState {
    pub shared: Arc<Shared>,
    pub node: Option<mxl_nmos::Node>,
    /// The registry is configured, so readiness needs the registration.
    pub registration_required: bool,
    /// Set once the outputs of the start-up are published.
    pub outputs_ready: AtomicBool,
    pub outputs: AtomicUsize,
    /// `CLOCK_TAI - CLOCK_REALTIME` was 37 s at start (dmf-mxl/mxl#609).
    pub timing_trusted: bool,
    pub commit_samples: usize,
    pub version: &'static str,
    pub session: Arc<Mutex<Session>>,
    /// Messages for the WebSocket clients (already JSON).
    pub events: tokio::sync::broadcast::Sender<String>,
    /// `API_TOKEN`: required by the calls that change something.
    pub api_token: Option<String>,
    /// Where the outputs are kept; `None` in tests.
    pub state_dir: Option<PathBuf>,
    /// Preview listening (PFL) in the browser.
    pub previews: Arc<crate::preview::Previews>,
    /// The built-in MediaMTX (when no shared one is configured).
    pub mediamtx: Arc<crate::preview::mediamtx::Child>,
    pub mediamtx_builtin: bool,
    /// `WIDGET_FRAME_ANCESTORS`: who may embed the widgets.
    pub widget_frame_ancestors: String,
}

impl AppState {
    /// Everything the UI shows, as the API returns it.
    pub fn state_json(&self) -> serde_json::Value {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_value(s.snapshot()).unwrap_or_default()
    }

    /// Write the show to `STATE_DIR` (after every change).
    pub fn save_show(&self) {
        let Some(dir) = &self.state_dir else {
            return;
        };
        let show = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .export_show();
        if let Err(e) = crate::state::save_show(dir, &show) {
            tracing::error!("saving the show failed: {e}");
        }
    }

    /// Tell the WebSocket clients that something changed.
    pub fn publish_state(&self) {
        if self.events.receiver_count() > 0 {
            let msg = serde_json::json!({ "type": "state", "state": self.state_json() });
            let _ = self.events.send(msg.to_string());
        }
    }
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .nest("/api/v1", crate::api::router(state.clone()))
        .route("/", get(index))
        .route(
            "/widgets",
            get(crate::widgets::list).fallback(crate::widgets::not_allowed),
        )
        .route("/widget/{id}", get(crate::widgets::page))
        .route("/livez", get(|| async { "ok\n" }))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .with_state(state)
}

async fn readyz(State(app): State<Arc<AppState>>) -> Response {
    let outputs_ready = app.outputs_ready.load(Ordering::Relaxed);
    let registered = app.node.as_ref().is_some_and(|n| n.is_registered());
    let registration_ok = !app.registration_required || registered;
    let ready = outputs_ready && registration_ok;
    let body = serde_json::json!({
        "ready": ready,
        "outputs_ready": outputs_ready,
        "outputs": app.outputs.load(Ordering::Relaxed),
        "registration_required": app.registration_required,
        "registered": registered,
        "timing_trusted": app.timing_trusted,
    });
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(body)).into_response()
}

fn metric(out: &mut String, name: &str, help: &str, kind: &str, value: impl std::fmt::Display) {
    out.push_str(&format!(
        "# HELP mxl_audio_player_{name} {help}\n# TYPE mxl_audio_player_{name} {kind}\nmxl_audio_player_{name} {value}\n"
    ));
}

pub fn render_metrics(app: &AppState) -> String {
    let s = &app.shared;
    let mut out = String::new();
    out.push_str(&format!(
        "# HELP mxl_audio_player_build_info Version of the player.\n# TYPE mxl_audio_player_build_info gauge\nmxl_audio_player_build_info{{version=\"{}\"}} 1\n",
        app.version
    ));
    metric(
        &mut out,
        "outputs",
        "Published outputs (MXL flows and NMOS senders).",
        "gauge",
        app.outputs.load(Ordering::Relaxed),
    );
    metric(
        &mut out,
        "commit_samples",
        "Commit size of the audio thread in samples.",
        "gauge",
        app.commit_samples,
    );
    metric(
        &mut out,
        "audio_blocks_total",
        "Blocks written by the audio thread.",
        "counter",
        s.blocks.load(Ordering::Relaxed),
    );
    metric(
        &mut out,
        "audio_late_blocks_total",
        "Blocks where the audio thread woke up late and re-synchronised (xruns).",
        "counter",
        s.late_blocks.load(Ordering::Relaxed),
    );
    metric(
        &mut out,
        "active_voices",
        "Cues playing now.",
        "gauge",
        s.voices.load(Ordering::Relaxed),
    );
    metric(
        &mut out,
        "realtime",
        "1 when the audio thread runs with SCHED_FIFO.",
        "gauge",
        u8::from(s.realtime.load(Ordering::Relaxed)),
    );
    metric(
        &mut out,
        "timing_trusted",
        "1 when CLOCK_TAI minus CLOCK_REALTIME is 37 s.",
        "gauge",
        u8::from(app.timing_trusted),
    );
    metric(
        &mut out,
        "preview_streams",
        "Preview streams running now.",
        "gauge",
        app.previews.count(),
    );
    if app.mediamtx_builtin {
        metric(
            &mut out,
            "mediamtx_running",
            "1 when the built-in MediaMTX runs.",
            "gauge",
            u8::from(app.mediamtx.running.load(Ordering::Relaxed)),
        );
    }
    out.push_str("# HELP mxl_audio_player_errors_total Errors by cause.\n# TYPE mxl_audio_player_errors_total counter\n");
    for (cause, n) in [
        ("write", s.write_errors.load(Ordering::Relaxed)),
        (
            "rejected_command",
            s.rejected_commands.load(Ordering::Relaxed),
        ),
        ("leaked", s.leaked.load(Ordering::Relaxed)),
    ] {
        out.push_str(&format!(
            "mxl_audio_player_errors_total{{cause=\"{cause}\"}} {n}\n"
        ));
    }
    out
}

async fn metrics(State(app): State<Arc<AppState>>) -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        render_metrics(&app),
    )
        .into_response()
}

/// The web UI: one page, built into the binary, no CDN.
async fn index() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../web/index.html"),
    )
        .into_response()
}
