//! Process start-up and shutdown. Exit codes: 0, 75 (a port cannot be bound or
//! libmxl cannot be loaded), 78 (invalid configuration), 143 (SIGTERM).

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};

use mxl_audio_player::api;
use mxl_audio_player::config::{Config, MXL_REVISION};
use mxl_audio_player::engine::{Engine, EngineConfig};
use mxl_audio_player::mxlio::{self, domain, writer::WriterInstance};
use mxl_audio_player::outputs::{NmosBackend, Outputs};
use mxl_audio_player::preview;
use mxl_audio_player::server::{self, AppState};
use mxl_audio_player::session::{ClipCache, Session};
use mxl_audio_player::{state, timing};
use mxl_nmos::{MxlDomain, Node, NodeImplementation};

const EX_CONFIG: u8 = 78;
const EX_UNAVAILABLE: u8 = 75;
const EX_TERM: u8 = 143;
const COMMIT_SAMPLES: usize = 240;

fn fail(code: u8, message: impl std::fmt::Display) -> ExitCode {
    tracing::error!("{message}");
    eprintln!("mxl-audio-player: {message}");
    ExitCode::from(code)
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    if std::env::args().any(|a| a == "--version") {
        println!("mxl-audio-player {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let config = match Config::load() {
        Ok(c) => Arc::new(c),
        Err(e) => return fail(EX_CONFIG, format!("invalid configuration: {e}")),
    };
    tracing::info!(
        ?config,
        version = env!("CARGO_PKG_VERSION"),
        mxl = MXL_REVISION,
        "starting"
    );
    if let Err(e) = state::check_dir(&config.state_dir) {
        return fail(EX_CONFIG, e);
    }
    if let Err(e) = domain::check_scan_path(&config.scan_path) {
        return fail(EX_CONFIG, e);
    }
    let stored_show = match state::load_show(&config.state_dir) {
        Ok(s) => s,
        Err(e) => return fail(EX_CONFIG, e),
    };
    // The show keeps the outputs; `outputs.json` is only the seed before a show exists.
    let wanted_outputs = match &stored_show {
        Some(show) => show.outputs.clone(),
        None => match state::load_outputs(&config.state_dir) {
            Ok(o) => o,
            Err(e) => return fail(EX_CONFIG, e),
        },
    };

    // Every port is checked before the output domain is created, so a busy port
    // leaves nothing behind.
    let web_addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, config.web_port));
    let web_listener = match tokio::net::TcpListener::bind(web_addr).await {
        Ok(l) => l,
        Err(e) => return fail(EX_UNAVAILABLE, format!("WEB_PORT {}: {e}", config.web_port)),
    };
    let nmos_addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, config.nmos_port));
    match tokio::net::TcpListener::bind(nmos_addr).await {
        Ok(l) => drop(l),
        Err(e) => {
            return fail(
                EX_UNAVAILABLE,
                format!("NMOS_PORT {}: {e}", config.nmos_port),
            )
        }
    }
    // The built-in MediaMTX needs its ports free, too (not when a shared one is used).
    let mediamtx_builtin = config.preview_publish_url.is_none();
    if mediamtx_builtin {
        if let Err(e) = preview::mediamtx::check_ports(&config) {
            return fail(EX_UNAVAILABLE, e);
        }
    }
    let previews = Arc::new(preview::Previews::new(&config));
    let mediamtx_child = Arc::new(preview::mediamtx::Child::default());

    let api = match mxlio::load() {
        Ok(a) => a,
        Err(e) => return fail(EX_UNAVAILABLE, e),
    };
    let offset = timing::tai_offset_s();
    let timing_trusted = offset == 37;
    if !timing_trusted {
        tracing::error!(
            "timing untrusted: CLOCK_TAI - CLOCK_REALTIME is {offset} s, not 37 s; every MXL time is off. Set the kernel TAI offset (dmf-mxl/mxl#609)."
        );
    }

    let own = match domain::ensure_output_domain(
        &config.output_domain_dir,
        config.output_domain_id,
        &config.nmos_label,
        config.history_ns,
    ) {
        Ok(d) => d,
        Err(e) => {
            if e.created {
                let _ = domain::remove_output_domain(&config.output_domain_dir, &config.scan_path);
            }
            return fail(EX_CONFIG, format!("output domain: {e}"));
        }
    };
    let created_domain = own.created;

    let remove_domain = |config: &Config| {
        if config.cleanup_on_exit && !own.foreign {
            let _ = domain::remove_output_domain(&config.output_domain_dir, &config.scan_path);
        }
    };

    let instance = match WriterInstance::new(api, &config.output_domain_dir) {
        Ok(i) => Arc::new(i),
        Err(e) => {
            if created_domain {
                let _ = domain::remove_output_domain(&config.output_domain_dir, &config.scan_path);
            }
            return fail(EX_UNAVAILABLE, e);
        }
    };
    let engine = match Engine::start(EngineConfig {
        commit_samples: COMMIT_SAMPLES,
        rt_priority: config.rt_priority,
    }) {
        Ok(e) => e,
        Err(e) => return fail(EX_UNAVAILABLE, e),
    };
    let shared = engine.shared().clone();
    if let Some(d) = state::load_downmix(&config.state_dir) {
        d.apply(&shared);
    }
    let mut engine = engine;

    // NMOS node: IS-04 and IS-05 on NMOS_PORT. Sender activations are accepted;
    // the flows exist whether or not the sender is enabled (see the plan, V9).
    let scan = config.scan_path.clone();
    let own_dir = config.output_domain_dir.clone();
    let state_dir = config.state_dir.clone();
    let implementation = NodeImplementation::new(|_activation| Box::pin(async { Ok(()) }))
        .domains(move || {
            domain::scan(&scan, &own_dir)
                .into_iter()
                .map(|d| MxlDomain {
                    id: d.id,
                    label: d.label,
                    path: d.path,
                })
                .collect()
        })
        .on_connections_changed(move |all| {
            if let Err(e) = state::save_connections(&state_dir, &all) {
                tracing::error!("saving the IS-05 connections failed: {e}");
            }
        });
    let node = match Node::new(config.nmos_settings(), implementation) {
        Ok(n) => n,
        Err(e) => return fail(EX_CONFIG, format!("NMOS: {e}")),
    };
    if let Err(e) = Outputs::insert_device(&node) {
        return fail(EX_CONFIG, format!("NMOS: {e}"));
    }

    let mut outputs = Outputs::new(instance, own.id, &config.nmos_seed, COMMIT_SAMPLES);
    if let Err(e) = outputs.apply(&mut engine, &node, &wanted_outputs) {
        return fail(EX_CONFIG, format!("outputs: {e}"));
    }
    let output_count = outputs.len();
    // uploads and packages in flight cannot survive a restart
    mxl_audio_player::config_io::cleanup_uploads(&config.library_dir);
    let session = Arc::new(Mutex::new(Session::new(
        engine,
        Box::new(NmosBackend::new(outputs, node.clone())),
        Arc::new(ClipCache::new(config.library_dir.clone())),
    )));
    if let Some(show) = &stored_show {
        let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
        for file in show.files() {
            if let Err(e) = s.clips().load(&file) {
                tracing::warn!("show file not available: {e}");
            }
        }
        s.restore_players(show);
        tracing::info!(players = show.players.len(), "show restored");
    }
    node.restore(state::load_connections(&config.state_dir))
        .await;
    let nmos_server = match node.bind(nmos_addr).await {
        Ok(s) => s,
        Err(e) => return fail(EX_UNAVAILABLE, format!("NMOS_PORT: {e}")),
    };
    node.start_registration();
    tokio::spawn(nmos_server.run());

    let app = Arc::new(AppState {
        shared,
        node: Some(node.clone()),
        registration_required: node.registration_required(),
        outputs_ready: AtomicBool::new(true),
        outputs: AtomicUsize::new(output_count),
        timing_trusted,
        commit_samples: COMMIT_SAMPLES,
        version: env!("CARGO_PKG_VERSION"),
        session: session.clone(),
        events: tokio::sync::broadcast::channel(64).0,
        api_token: config.api_token.clone(),
        state_dir: Some(config.state_dir.clone()),
        previews: previews.clone(),
        mediamtx: mediamtx_child.clone(),
        mediamtx_builtin,
        widget_frame_ancestors: config.widget_frame_ancestors.clone(),
    });
    let ticker = tokio::spawn(api::ticker(app.clone()));
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    let mediamtx_task = mediamtx_builtin.then(|| {
        tokio::spawn(preview::mediamtx::supervise(
            config.clone(),
            mediamtx_child.clone(),
            stop_tx.subscribe(),
        ))
    });
    let web = tokio::spawn(async move {
        let _ = axum::serve(web_listener, server::router(app))
            .with_graceful_shutdown(async move {
                let _ = stop_rx.wait_for(|s| *s).await;
            })
            .await;
    });
    tracing::info!(
        web = config.web_port,
        nmos = config.nmos_port,
        outputs = output_count,
        "ready"
    );

    let term = wait_for_signal().await;
    tracing::info!(term, "shutting down");

    // Stop playing, end the flows, then leave the registry (V8).
    let shutdown = async {
        ticker.abort();
        previews.stop_all();
        session.lock().unwrap_or_else(|e| e.into_inner()).shutdown();
        node.shutdown(config.shutdown_timeout).await;
        let _ = stop_tx.send(true);
        if let Some(t) = mediamtx_task {
            let _ = t.await;
        }
        let _ = web.await;
    };
    if tokio::time::timeout(config.shutdown_timeout, shutdown)
        .await
        .is_err()
    {
        tracing::warn!("shutdown timeout reached");
    }
    remove_domain(&config);
    if term {
        ExitCode::from(EX_TERM)
    } else {
        ExitCode::SUCCESS
    }
}

/// `true` for SIGTERM, `false` for Ctrl-C.
async fn wait_for_signal() -> bool {
    use tokio::signal::unix::{signal, SignalKind};
    let Ok(mut term) = signal(SignalKind::terminate()) else {
        let _ = tokio::signal::ctrl_c().await;
        return false;
    };
    tokio::select! {
        _ = term.recv() => true,
        _ = tokio::signal::ctrl_c() => false,
    }
}
