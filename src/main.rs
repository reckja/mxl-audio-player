//! Process start-up and shutdown. Exit codes: 0, 75 (a port cannot be bound or
//! libmxl cannot be loaded), 78 (invalid configuration), 143 (SIGTERM).

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};

use mxl_audio_player::api;
use mxl_audio_player::asrun;
use mxl_audio_player::config::{Config, MXL_REVISION};
use mxl_audio_player::control_in;
use mxl_audio_player::engine::{Engine, EngineConfig};
use mxl_audio_player::mxlio::{self, domain, writer::WriterInstance};
use mxl_audio_player::outputs::{NmosBackend, Outputs};
use mxl_audio_player::pages;
use mxl_audio_player::preload;
use mxl_audio_player::preview;
use mxl_audio_player::routing;
use mxl_audio_player::rt;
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

/// Grace for the runtime threads after the clean shutdown. Running blocking jobs
/// (decoding, analysis) are not waited for (V8).
const RUNTIME_GRACE: std::time::Duration = std::time::Duration::from_millis(200);

fn main() -> ExitCode {
    {
        use tracing_subscriber::prelude::*;
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with(tracing_subscriber::fmt::layer())
            .with(asrun::RingLayer)
            .init();
    }
    if std::env::args().any(|a| a == "--version") {
        println!("mxl-audio-player {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    // CPU placement (V12): the audio thread gets its CPU(s) in `Engine::start`; every
    // other thread of the process (the runtime workers and the blocking pool for
    // analysis, decoding and the preview encoders, and the MediaMTX child) is kept
    // on the remaining CPUs of the mask. Without a second CPU nothing is changed.
    let (cpus, cpu_error) = rt::CpuPlan::detect();
    if let Some(e) = cpu_error {
        tracing::warn!("CPU pinning off: {e}");
    }
    if !cpus.audio.is_empty() {
        if let Err(e) = rt::set_current_thread_cpus(&cpus.others) {
            tracing::warn!("cannot keep other threads off the audio CPU: {e}");
        }
    }
    let others = cpus.others.clone();
    let keep_off = !cpus.audio.is_empty();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(move || {
            if keep_off {
                let _ = rt::set_current_thread_cpus(&others);
            }
        })
        .build()
    {
        Ok(r) => r,
        Err(e) => return fail(EX_UNAVAILABLE, format!("cannot start the runtime: {e}")),
    };
    let code = runtime.block_on(run(cpus));
    // `drop` would wait for blocking jobs; this does not.
    runtime.shutdown_timeout(RUNTIME_GRACE);
    code
}

async fn run(cpus: rt::CpuPlan) -> ExitCode {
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
    // `SYS_NICE` must be effective before the audio thread is set to SCHED_FIFO.
    if config.rt_priority.is_some() {
        match rt::raise_sys_nice() {
            Ok(rt::Raise::Already | rt::Raise::Raised) => {}
            Ok(rt::Raise::NotPermitted) => tracing::warn!(
                "CAP_SYS_NICE is not permitted (file capability or SYS_NICE missing); real time is off"
            ),
            Err(e) => tracing::warn!("cannot raise CAP_SYS_NICE: {e}; real time is off"),
        }
    }
    let engine = match Engine::start(EngineConfig {
        commit_samples: COMMIT_SAMPLES,
        rt_priority: config.rt_priority,
        audio_cpus: cpus.audio.clone(),
    }) {
        Ok(e) => e,
        Err(e) => return fail(EX_UNAVAILABLE, e),
    };
    let shared = engine.shared().clone();
    if config.rt_priority.is_some() && !shared.realtime.load(std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!("real time is off (realtime=0): the audio thread runs with SCHED_OTHER");
    }
    if cpus.audio.is_empty() {
        tracing::info!("audio thread not pinned (one CPU in the mask, or the mask is unknown)");
    } else {
        tracing::info!(audio = ?cpus.audio, others = ?cpus.others, "CPU placement");
    }
    if let Some(d) = state::load_downmix(&config.state_dir) {
        d.apply(&shared);
    }
    let mut engine = engine;

    // NMOS node: IS-04 and IS-05 on NMOS_PORT. The node keeps `master_enable` and
    // reports it (IS-04 `subscription.active`, IS-05 `/active`, metric
    // `sender_enabled`). The audio engine is never stopped by it: the flow keeps
    // being written whether or not the sender is enabled (see the plan, V9).
    let scan = config.scan_path.clone();
    let own_dir = config.output_domain_dir.clone();
    let state_dir = config.state_dir.clone();
    let implementation = NodeImplementation::new(|activation| {
        Box::pin(async move {
            tracing::info!(
                sender = %activation.key,
                master_enable = activation.master_enable,
                cause = ?activation.cause,
                "IS-05 activation"
            );
            Ok(())
        })
    })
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
    outputs.remember_keys_in(config.state_dir.join("output-keys.json"));
    if let Err(e) = outputs.apply(&mut engine, &node, &wanted_outputs) {
        return fail(EX_CONFIG, format!("outputs: {e}"));
    }
    let (limits, limit_source) =
        preload::Limits::detect(&preload::MemPaths::default(), config.preload_reserve_mb);
    match (limits.limit, limit_source) {
        (Some(l), Some(src)) => tracing::info!(
            limit_mib = l / (1024 * 1024),
            reserve_mib = config.preload_reserve_mb,
            source = src,
            "memory limit for the preload check"
        ),
        _ => tracing::warn!("memory limit unknown: the preload check cannot test memory"),
    }
    // uploads and packages in flight cannot survive a restart
    mxl_audio_player::config_io::cleanup_uploads(&config.library_dir);
    let session = Arc::new(Mutex::new(Session::new(
        engine,
        Box::new(NmosBackend::new(outputs, node.clone())),
        Arc::new(ClipCache::new(config.library_dir.clone()).with_limits(limits)),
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
    // PLAYERS_JSON: the start configuration of a new production. A stored show is never touched:
    // it holds what the users changed since.
    if !config.players.is_empty() {
        if stored_show.is_none() {
            let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
            match s.provision(&config.players) {
                Ok(lines) => lines
                    .iter()
                    .for_each(|l| tracing::info!("start configuration: {l}")),
                Err(e) => return fail(EX_CONFIG, format!("PLAYERS_JSON: {e}")),
            }
        } else {
            tracing::info!("PLAYERS_JSON ignored: a show is stored, it keeps the players");
        }
    }
    let output_count = session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .outputs()
        .len();
    node.restore(state::load_connections(&config.state_dir))
        .await;
    let nmos_server = match node.bind(nmos_addr).await {
        Ok(s) => s,
        Err(e) => return fail(EX_UNAVAILABLE, format!("NMOS_PORT: {e}")),
    };
    node.start_registration();
    tokio::spawn(nmos_server.run());

    let asrun = asrun::AsRun::new(&config.state_dir);
    session
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_asrun(asrun.clone());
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
        live_watch: std::sync::Mutex::new((0, std::time::Instant::now())),
        routing: Arc::new(routing::Routing::new(config.nmos_query.is_some())),
        page_errors: Default::default(),
        viewers: Default::default(),
        faders: Default::default(),
        control: Default::default(),
        asrun: asrun.clone(),
    });
    // Fader Start: the players that listen to an IS-07 event source
    {
        let weak = Arc::downgrade(&app);
        app.faders.set_sink(Arc::new(move |id, cfg, open| {
            if let Some(app) = weak.upgrade() {
                app.fader_act(id, cfg, open);
            }
        }));
        app.sync_faders();
    }
    let ticker = tokio::spawn(api::ticker(app.clone()));
    let sysload = tokio::spawn(mxl_audio_player::sysload::run(app.clone()));
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    let mediamtx_task = mediamtx_builtin.then(|| {
        tokio::spawn(preview::mediamtx::supervise(
            config.clone(),
            mediamtx_child.clone(),
            stop_tx.subscribe(),
        ))
    });
    let routing_task = config.nmos_query.clone().map(|base| {
        let (a_own, a_changed) = (app.clone(), app.clone());
        let node_for_ids = node.clone();
        tokio::spawn(routing::run(
            app.routing.clone(),
            base,
            move || {
                let s = a_own.session.lock().unwrap_or_else(|e| e.into_inner());
                s.outputs()
                    .into_iter()
                    .map(|o| {
                        let id = node_for_ids.resource_id(mxl_nmos::ResourceType::Sender, &o.key);
                        (id.to_string(), o.key)
                    })
                    .collect()
            },
            move || a_changed.publish_routing(),
            stop_tx.subscribe(),
        ))
    });
    control_in::start(
        app.control.clone(),
        config.control_input_bind,
        config.rtpmidi_port,
        config.osc_port,
        &config.nmos_label,
        stop_tx.subscribe(),
    )
    .await;
    app.publish_state();
    let pages = tokio::spawn(pages::run(app.clone(), stop_tx.subscribe()));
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
        sysload.abort();
        previews.stop_all();
        session.lock().unwrap_or_else(|e| e.into_inner()).shutdown();
        node.shutdown(config.shutdown_timeout).await;
        let _ = stop_tx.send(true);
        if let Some(t) = mediamtx_task {
            let _ = t.await;
        }
        if let Some(t) = routing_task {
            let _ = t.await;
        }
        // Open connections (WebSocket, a stalled upload) must not hold the exit.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), web).await;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), pages).await;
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
