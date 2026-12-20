//! The web port: `/livez`, `/readyz` and `/metrics` (V7). The API, WebSocket and
//! web UI join it in steps 3 and 4.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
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
    /// Receivers connected to our senders, from the registry's Query API (V9).
    pub routing: Arc<crate::routing::Routing>,
    /// Own ports of the player pages that cannot be opened (player id → reason).
    pub page_errors: crate::pages::PageErrors,
    /// Open own web pages per player (WebSocket connections that name the player).
    pub viewers: crate::pages::Viewers,
    /// Fader Start connections (NMOS IS-07).
    pub faders: crate::events::FaderHub,
    /// RTP-MIDI and OSC input for the browser mappings.
    pub control: Arc<crate::control_in::ControlHub>,
    /// The as-run log (opt-in): which cue started and ended, when and by what.
    pub asrun: Arc<crate::asrun::AsRun>,
    /// Last block count seen by `/livez` and when it last moved.
    pub live_watch: Mutex<(u64, std::time::Instant)>,
}

impl AppState {
    /// Everything the UI shows, as the API returns it.
    pub fn state_json(&self) -> serde_json::Value {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let mut v = serde_json::to_value(s.snapshot()).unwrap_or_default();
        drop(s);
        v["control_inputs"] = self.control.info();
        v["version"] = serde_json::json!(self.version);
        let errors = self.page_errors.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(players) = v.get_mut("players").and_then(|p| p.as_array_mut()) {
            for p in players {
                let reason = p
                    .get("id")
                    .and_then(|i| i.as_str())
                    .and_then(|i| errors.get(i));
                if let (Some(r), Some(w)) = (reason, p.get_mut("web")) {
                    w["port_error"] = serde_json::json!(r);
                }
            }
        }
        v
    }

    /// Write the show to `STATE_DIR` (after every change).
    pub fn save_show(&self) {
        self.sync_faders();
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

    /// Make the Fader Start connections match the settings of the players.
    pub fn sync_faders(&self) {
        let list = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .fader_players();
        let mut list = list;
        list.extend(
            self.session
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .fader_pads()
                .into_iter()
                .map(|(id, _, _, cfg)| (id, cfg)),
        );
        self.faders.sync(list);
    }

    /// The fader of a player opened or closed: do what its setting says.
    pub fn fader_act(&self, id: &str, cfg: &crate::events::FaderCfg, open: bool) {
        use crate::events::{OnClose, OnOpen};
        use crate::session::Transport;
        if let Some((player, bank, index)) = crate::session::parse_pad_fader_id(id) {
            let result = {
                let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
                s.set_source("fader");
                if open {
                    s.pad_fader_open(&player, bank, index, cfg)
                } else {
                    s.pad_fader_close(&player, bank, index, cfg)
                }
            };
            if let Err(e) = result {
                tracing::warn!("Fader Start of pad {id}: {e}");
            }
            self.publish_state();
            return;
        }
        let result = {
            let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
            s.set_source("fader");
            let state = s
                .snapshot()
                .players
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.state);
            match (open, state) {
                (_, None) => Ok(()),
                (true, Some(Transport::Paused)) if cfg.on_open != OnOpen::None => s.resume(id),
                (true, Some(Transport::Stopped)) => match cfg.on_open {
                    OnOpen::Start => s.start_checked(id, None, false).map(|_| ()),
                    OnOpen::Go => s.start_checked(id, None, true).map(|_| ()),
                    OnOpen::None => Ok(()),
                },
                (false, Some(Transport::Playing)) => match cfg.on_close {
                    OnClose::Stop => s.stop(id),
                    OnClose::Pause => s.pause(id),
                    OnClose::None | OnClose::Fade => Ok(()),
                },
                (false, Some(Transport::Paused)) if cfg.on_close == OnClose::Stop => s.stop(id),
                _ => Ok(()),
            }
        };
        match result {
            Ok(()) => {
                self.save_show();
                self.publish_state();
            }
            Err(e) => tracing::warn!("Fader Start of {id}: {e}"),
        }
    }

    /// Tell the WebSocket clients that the routing changed.
    pub fn publish_routing(&self) {
        if self.events.receiver_count() > 0 {
            let msg = serde_json::json!({ "type": "routing", "routing": self.routing.snapshot() });
            let _ = self.events.send(msg.to_string());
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
        .route("/player/{id}", get(crate::pages::page))
        .route("/player/{id}/login", post(crate::pages::login))
        .merge(crate::manual::routes())
        .route("/livez", get(livez))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .with_state(state)
}

/// The audio thread has to produce blocks. When the counter has not moved for this long,
/// the process is alive but silent (a panic in the audio thread, a stuck clock): not healthy.
pub const LIVE_STALL: std::time::Duration = std::time::Duration::from_secs(3);

/// `true` when the block counter has stood still for `limit`.
pub fn stalled(
    watch: &Mutex<(u64, std::time::Instant)>,
    blocks: u64,
    now: std::time::Instant,
    limit: std::time::Duration,
) -> bool {
    let mut w = watch.lock().unwrap_or_else(|e| e.into_inner());
    if blocks != w.0 {
        *w = (blocks, now);
        return false;
    }
    now.duration_since(w.1) >= limit
}

/// `/livez` means only: the process lives and the audio thread still moves its block counter. It never asks the
/// NMOS registry, MediaMTX or the disk, so an outage on the platform cannot cause a restart loop.
async fn livez(State(app): State<Arc<AppState>>) -> Response {
    let blocks = app
        .session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shared()
        .blocks
        .load(Ordering::Relaxed);
    if stalled(
        &app.live_watch,
        blocks,
        std::time::Instant::now(),
        LIVE_STALL,
    ) {
        return (StatusCode::SERVICE_UNAVAILABLE, "audio thread stalled\n").into_response();
    }
    "ok\n".into_response()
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

/// Escape a Prometheus label value: backslash, double quote and line feed.
pub fn escape_label(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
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
        "audio_clock_jumps_total",
        "Times the TAI clock jumped back and the audio thread re-synchronised.",
        "counter",
        s.clock_jumps.load(Ordering::Relaxed),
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
    let audio_cpu = s.audio_cpu.load(Ordering::Relaxed);
    metric(
        &mut out,
        "audio_cpu",
        "First CPU the audio thread is pinned to, -1 when it is not pinned.",
        "gauge",
        audio_cpu,
    );
    metric(
        &mut out,
        "cpu_pinned",
        "1 when the audio thread is pinned to a CPU.",
        "gauge",
        u8::from(audio_cpu >= 0),
    );
    {
        let sys = crate::sysload::current();
        if let Some(c) = sys.cpu_pct {
            metric(
                &mut out,
                "container_cpu_percent",
                "CPU used by the container in percent of its limit (all CPUs when it has none).",
                "gauge",
                format!("{c:.1}"),
            );
        }
        if let Some(m) = sys.mem_used {
            metric(
                &mut out,
                "container_memory_used_bytes",
                "Memory used by the container without droppable page cache.",
                "gauge",
                m,
            );
        }
        if let Some(m) = sys.mem_limit {
            metric(
                &mut out,
                "container_memory_limit_bytes",
                "Memory limit of the container (memory of the machine without a limit).",
                "gauge",
                m,
            );
        }
        metric(
            &mut out,
            "audio_load_percent",
            "Longest time the audio thread needed for one block in the last second, in percent of the block length.",
            "gauge",
            format!("{:.1}", sys.audio_load_pct),
        );
    }
    let (show, players, preload_bytes, limit, output_keys) = {
        let session = app.session.lock().unwrap_or_else(|e| e.into_inner());
        (
            session.mode() == crate::session::Mode::Show,
            session.player_states(),
            session.clips().loaded_bytes(),
            session.clips().limits().limit,
            session
                .outputs()
                .into_iter()
                .map(|o| o.key)
                .collect::<Vec<_>>(),
        )
    };
    metric(
        &mut out,
        "show_mode",
        "1 in show mode, 0 in edit mode.",
        "gauge",
        u8::from(show),
    );
    metric(
        &mut out,
        "preload_bytes",
        "RAM held by decoded clips (the preload data).",
        "gauge",
        preload_bytes,
    );
    if let Some(limit) = limit {
        metric(
            &mut out,
            "memory_limit_bytes",
            "Memory limit of the container the preload check uses (cgroup, else MemTotal).",
            "gauge",
            limit,
        );
    }
    out.push_str("# HELP mxl_audio_player_player_state State of each player: 1 for the current state, 0 for the others.\n# TYPE mxl_audio_player_player_state gauge\n");
    for (id, now) in &players {
        for (name, state) in [
            ("playing", crate::session::Transport::Playing),
            ("paused", crate::session::Transport::Paused),
            ("stopped", crate::session::Transport::Stopped),
        ] {
            out.push_str(&format!(
                "mxl_audio_player_player_state{{player=\"{}\",state=\"{name}\"}} {}\n",
                escape_label(id),
                u8::from(*now == state)
            ));
        }
    }
    if let Some(node) = &app.node {
        out.push_str("# HELP mxl_audio_player_sender_enabled IS-05 master_enable of each sender (the flow keeps being written when it is 0).\n# TYPE mxl_audio_player_sender_enabled gauge\n");
        for key in &output_keys {
            let on = node
                .active(mxl_nmos::Role::Sender, key)
                .is_some_and(|a| a.master_enable);
            out.push_str(&format!(
                "mxl_audio_player_sender_enabled{{output=\"{}\"}} {}\n",
                escape_label(key),
                u8::from(on)
            ));
        }
    }
    // mxl_audio_player_buffer_fill: not exported. The audio thread writes each block
    // just before its deadline and has no queue whose fill could be read; the
    // late-block counter above (`audio_late_blocks_total`) is the underrun signal.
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
        ("preload_refused", s.preload_refused.load(Ordering::Relaxed)),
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

#[cfg(test)]
mod live_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_standing_block_counter_is_a_stalled_audio_thread() {
        let t0 = Instant::now();
        let w = Mutex::new((0, t0));
        let limit = Duration::from_secs(3);
        assert!(!stalled(&w, 0, t0 + Duration::from_secs(1), limit));
        assert!(stalled(&w, 0, t0 + Duration::from_secs(3), limit));
        // it moves again: healthy, and the clock restarts
        assert!(!stalled(&w, 500, t0 + Duration::from_secs(4), limit));
        assert!(!stalled(&w, 500, t0 + Duration::from_secs(6), limit));
        assert!(stalled(&w, 500, t0 + Duration::from_secs(8), limit));
    }
}
