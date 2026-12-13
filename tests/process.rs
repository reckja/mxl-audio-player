//! The binary as a process: start-up, probes, exit codes and the NMOS node.
//! Needs libmxl (see scripts/build-mxl.sh):
//!
//! ```sh
//! LD_LIBRARY_PATH=/opt/mxl/lib cargo test --test process -- --ignored
//! ```

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_mxl-audio-player");

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn get(port: u16, path: &str) -> Option<(u16, String)> {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut text = String::new();
    s.read_to_string(&mut text).ok()?;
    let status = text.split_whitespace().nth(1)?.parse().ok()?;
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    Some((status, body))
}

struct Setup {
    scan: tempfile::TempDir,
    state: tempfile::TempDir,
    web: u16,
    nmos: u16,
}

impl Setup {
    fn new() -> Self {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(
            state.path().join("outputs.json"),
            r#"[{"key":"player-1/main","label":"Main","channels":6},
                {"key":"player-1/click","label":"Click","channels":1}]"#,
        )
        .unwrap();
        Self {
            scan: tempfile::tempdir().unwrap(),
            state,
            web: free_port(),
            nmos: free_port(),
        }
    }

    fn spawn(&self, extra: &[(&str, &str)]) -> Child {
        let mut c = Command::new(BIN);
        c.env("HOST_ID", "test")
            .env("MXL_DOMAIN_SCAN_PATH", self.scan.path())
            .env("STATE_DIR", self.state.path())
            .env("WEB_PORT", self.web.to_string())
            .env("NMOS_PORT", self.nmos.to_string())
            .env("NMOS_HOST_ADDRESS", "192.0.2.10")
            .env("MXL_CLEANUP_ON_EXIT", "true")
            // no built-in MediaMTX in these tests (its ports are fixed)
            .env("PREVIEW_PUBLISH_URL", "rtsp://127.0.0.1:1")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in extra {
            c.env(k, v);
        }
        c.spawn().unwrap()
    }

    fn wait_ready(&self) {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Some((200, _)) = get(self.web, "/readyz") {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("not ready in 10 s");
    }

    fn domain_dirs(&self) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(self.scan.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }
}

fn term(child: &Child) {
    // SAFETY: plain kill(2) on a child we own.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
}

fn wait_code(child: &mut Child) -> i32 {
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if let Some(status) = child.try_wait().unwrap() {
            return std::os::unix::process::ExitStatusExt::into_raw(status) >> 8
                | std::os::unix::process::ExitStatusExt::signal(&status).unwrap_or(0);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    panic!("process did not exit");
}

fn flow_dirs(domain: &Path) -> usize {
    std::fs::read_dir(domain)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".mxl-flow")
        })
        .count()
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn starts_serves_probes_and_exits_143_on_sigterm() {
    let setup = Setup::new();
    let mut child = setup.spawn(&[]);
    setup.wait_ready();

    assert_eq!(get(setup.web, "/livez").unwrap(), (200, "ok\n".into()));
    let (_, ready) = get(setup.web, "/readyz").unwrap();
    assert!(ready.contains("\"outputs\":2"), "{ready}");

    let (_, metrics) = get(setup.web, "/metrics").unwrap();
    for name in [
        "mxl_audio_player_outputs 2",
        "mxl_audio_player_audio_blocks_total",
        "mxl_audio_player_audio_late_blocks_total",
        "mxl_audio_player_realtime 0",
        "mxl_audio_player_show_mode 0",
        "mxl_audio_player_preload_bytes 0",
        "mxl_audio_player_memory_limit_bytes",
        "mxl_audio_player_cpu_pinned",
        "mxl_audio_player_audio_cpu",
        "mxl_audio_player_errors_total{cause=\"preload_refused\"} 0",
        "mxl_audio_player_errors_total{cause=\"write\"}",
    ] {
        assert!(metrics.contains(name), "missing {name}");
    }

    // Two flows in the own output domain, two senders on the NMOS node.
    let dirs = setup.domain_dirs();
    assert_eq!(dirs.len(), 1);
    assert_eq!(flow_dirs(&dirs[0]), 2);
    let (status, senders) = get(setup.nmos, "/x-nmos/node/v1.3/senders").unwrap();
    assert_eq!(status, 200);
    assert!(
        senders.contains("\"Main\"") && senders.contains("\"Click\""),
        "{senders}"
    );
    assert!(senders.contains("urn:x-nmos:transport:mxl"), "{senders}");

    term(&child);
    assert_eq!(wait_code(&mut child), 143);
    // MXL_CLEANUP_ON_EXIT removed the own domain.
    assert!(setup.domain_dirs().is_empty());
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn a_busy_port_exits_75_and_leaves_no_domain() {
    let setup = Setup::new();
    let _holder = TcpListener::bind((Ipv4Addr::UNSPECIFIED, setup.web)).unwrap();
    let mut child = setup.spawn(&[]);
    assert_eq!(wait_code(&mut child), 75);
    assert!(setup.domain_dirs().is_empty());
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn invalid_configuration_exits_78() {
    let setup = Setup::new();
    for (k, v) in [
        ("WEB_PORT", "0"),
        ("PLAYER_RT_PRIORITY", "99"),
        ("MXL_OUTPUT_DOMAIN_DIR", "/tmp/elsewhere"),
    ] {
        let mut child = setup.spawn(&[(k, v)]);
        assert_eq!(wait_code(&mut child), 78, "{k}={v}");
    }
    assert!(setup.domain_dirs().is_empty());
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn without_a_registry_readiness_needs_only_the_outputs_and_a_registry_that_is_down_blocks_it() {
    let setup = Setup::new();
    // Registry configured but nothing listens there: alive, not ready.
    let dead = free_port();
    let mut child = setup.spawn(&[
        ("NMOS_REGISTRY_ADDRESS", "192.0.2.1"),
        ("NMOS_REGISTRY_PORT", &dead.to_string()),
    ]);
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until && get(setup.web, "/livez").is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(get(setup.web, "/livez").unwrap().0, 200);
    assert_eq!(get(setup.web, "/readyz").unwrap().0, 503);
    term(&child);
    assert_eq!(wait_code(&mut child), 143);
}

fn request(port: u16, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut text = String::new();
    s.read_to_string(&mut text).unwrap();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    (
        status,
        text.split("\r\n\r\n").nth(1).unwrap_or("").to_string(),
    )
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn the_api_plays_a_cue_into_the_flows_and_panic_stops_it() {
    let setup = Setup::new();
    let library = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(library.path().join("tone.wav"), spec).unwrap();
    for _ in 0..48_000 * 20 * 2 {
        w.write_sample(0.25f32).unwrap();
    }
    w.finalize().unwrap();

    let mut child = setup.spawn(&[("LIBRARY_DIR", library.path().to_str().unwrap())]);
    setup.wait_ready();
    let web = setup.web;
    let (st, b) = request(web, "POST", "/api/v1/players", r#"{"id":"p1","name":"P"}"#);
    assert_eq!(st, 200, "{b}");
    let cues =
        r#"{"cues":[{"name":"tone","layers":[{"file":"tone.wav","output":"player-1/main"}]}]}"#;
    let (st, b) = request(web, "PUT", "/api/v1/players/p1/cues", cues);
    assert_eq!(st, 200, "{b}");
    let (st, b) = request(web, "POST", "/api/v1/players/p1/go", "{}");
    assert_eq!(st, 200, "{b}");

    let until = Instant::now() + Duration::from_secs(3);
    let mut playing = false;
    while Instant::now() < until && !playing {
        let (_, state) = request(web, "GET", "/api/v1/state", "");
        playing = state.contains("\"state\":\"playing\"") && !state.contains("\"position\":0,");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(playing, "the cue did not start");

    let (st, _) = request(web, "POST", "/api/v1/panic", "{}");
    assert_eq!(st, 200);
    std::thread::sleep(Duration::from_millis(400));
    let (_, metrics) = request(web, "GET", "/metrics", "");
    assert!(
        metrics.contains("mxl_audio_player_active_voices 0"),
        "{metrics}"
    );

    term(&child);
    assert_eq!(wait_code(&mut child), 143);
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn the_show_survives_a_restart() {
    let setup = Setup::new();
    let library = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(library.path().join("a.wav"), spec).unwrap();
    for _ in 0..48_000 {
        w.write_sample(100i16).unwrap();
    }
    w.finalize().unwrap();
    let lib = library.path().to_str().unwrap();

    let mut child = setup.spawn(&[("LIBRARY_DIR", lib)]);
    setup.wait_ready();
    let web = setup.web;
    assert_eq!(
        request(
            web,
            "POST",
            "/api/v1/players",
            r#"{"id":"p1","name":"One"}"#
        )
        .0,
        200
    );
    // the outputs of the seed file belong to no player: give them to p1 (0.2.0: one owner each)
    let outs = r#"{"outputs":[{"key":"player-1/main","player":"p1","kind":"5.1"},{"key":"player-1/click","player":"p1","kind":"mono"}]}"#;
    assert_eq!(request(web, "PUT", "/api/v1/outputs", outs).0, 200);
    let cues = r#"{"cues":[{"name":"a","layers":[{"file":"a.wav","output":"player-1/click"}]},{"name":"b","layers":[{"file":"a.wav","output":"player-1/click","gain":0.5}]}]}"#;
    assert_eq!(request(web, "PUT", "/api/v1/players/p1/cues", cues).0, 200);
    assert_eq!(
        request(web, "POST", "/api/v1/players/p1/select", r#"{"cue":1}"#).0,
        200
    );
    let (_, before) = request(web, "GET", "/api/v1/show", "");
    term(&child);
    assert_eq!(wait_code(&mut child), 143);

    let mut child = setup.spawn(&[("LIBRARY_DIR", lib)]);
    setup.wait_ready();
    let (_, after) = request(web, "GET", "/api/v1/show", "");
    assert_eq!(before, after);
    assert!(
        after.contains("\"standby\": 1") || after.contains("\"standby\":1"),
        "{after}"
    );
    // and it plays
    assert_eq!(request(web, "POST", "/api/v1/players/p1/go", "{}").0, 200);
    term(&child);
    assert_eq!(wait_code(&mut child), 143);
}

/// V8: a stalled upload (the client stops sending) must not hold the exit
/// beyond `SHUTDOWN_TIMEOUT_S`; the process still ends with 143.
#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn a_stalled_upload_does_not_delay_the_exit() {
    let setup = Setup::new();
    let lib = tempfile::tempdir().unwrap();
    let mut child = setup.spawn(&[
        ("SHUTDOWN_TIMEOUT_S", "6"),
        ("LIBRARY_DIR", lib.path().to_str().unwrap()),
    ]);
    setup.wait_ready();
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, setup.web)).unwrap();
    write!(
        s,
        "PUT /api/v1/library/stalled.wav HTTP/1.1\r\nHost: x\r\nContent-Length: 50000000\r\n\r\n"
    )
    .unwrap();
    s.write_all(&[0u8; 1000]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    term(&child);
    assert_eq!(wait_code(&mut child), 143);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "exit took {:?}",
        started.elapsed()
    );
    assert!(setup.domain_dirs().is_empty());
    drop(s);
}

/// V8: the built-in MediaMTX child ends with the player.
#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn the_built_in_mediamtx_is_terminated_with_the_player() {
    let setup = Setup::new();
    let tools = tempfile::tempdir().unwrap();
    let pid_file = tools.path().join("pid");
    let script = tools.path().join("fake-mediamtx");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho $$ > {}\nexec sleep 300\n",
            pid_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (rtsp, whep, ice) = (free_port(), free_port(), free_port());
    let mut child = setup.spawn(&[
        ("PREVIEW_PUBLISH_URL", ""), // blank: the built-in MediaMTX
        ("MEDIAMTX_BIN", script.to_str().unwrap()),
        ("MEDIAMTX_RTSP_PORT", &rtsp.to_string()),
        ("MEDIAMTX_WHEP_PORT", &whep.to_string()),
        ("MEDIAMTX_ICE_UDP_PORT", &ice.to_string()),
    ]);
    setup.wait_ready();
    let until = Instant::now() + Duration::from_secs(5);
    while !pid_file.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("the fake MediaMTX did not start")
        .trim()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only tests that the process exists.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "child is not running");
    term(&child);
    assert_eq!(wait_code(&mut child), 143);
    let until = Instant::now() + Duration::from_secs(3);
    let mut gone = false;
    while Instant::now() < until {
        // A killed child is a zombie until reaped; either way it no longer runs.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat.is_empty() || stat.split(") ").nth(1).is_some_and(|r| r.starts_with('Z')) {
            gone = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(gone, "MediaMTX child {pid} is still running");
}

/// V9: `master_enable: false` on an IS-05 sender is applied as "reported inactive".
/// The audio engine keeps running and the flow keeps being written.
#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn master_enable_false_reports_the_sender_inactive_and_the_engine_keeps_running() {
    let setup = Setup::new();
    let mut child = setup.spawn(&[]);
    setup.wait_ready();
    let (_, metrics) = get(setup.web, "/metrics").unwrap();
    assert!(
        metrics.contains("mxl_audio_player_sender_enabled{output=\"player-1/click\"} 1"),
        "{metrics}"
    );
    let (_, senders) = get(setup.nmos, "/x-nmos/node/v1.3/senders").unwrap();
    let senders: serde_json::Value = serde_json::from_str(&senders).unwrap();
    let click = senders
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "Click")
        .unwrap();
    let id = click["id"].as_str().unwrap().to_string();
    let path = format!("/x-nmos/connection/v1.2/single/senders/{id}/staged");
    let (status, body) = request(
        setup.nmos,
        "PATCH",
        &path,
        r#"{"master_enable":false,"activation":{"mode":"activate_immediate"}}"#,
    );
    assert_eq!(status, 200, "{body}");
    let (_, active) = get(
        setup.nmos,
        &format!("/x-nmos/connection/v1.2/single/senders/{id}/active"),
    )
    .unwrap();
    assert!(active.contains("\"master_enable\":false"), "{active}");
    let (_, metrics) = get(setup.web, "/metrics").unwrap();
    assert!(
        metrics.contains("mxl_audio_player_sender_enabled{output=\"player-1/click\"} 0"),
        "{metrics}"
    );
    assert!(
        metrics.contains("mxl_audio_player_sender_enabled{output=\"player-1/main\"} 1"),
        "{metrics}"
    );
    // The engine is untouched: the blocks keep counting and the flow still exists.
    let blocks = |m: &str| -> u64 {
        m.lines()
            .find_map(|l| l.strip_prefix("mxl_audio_player_audio_blocks_total "))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    let before = blocks(&metrics);
    std::thread::sleep(Duration::from_millis(300));
    let (_, metrics) = get(setup.web, "/metrics").unwrap();
    assert!(blocks(&metrics) > before);
    assert_eq!(flow_dirs(&setup.domain_dirs()[0]), 2);
    term(&child);
    assert_eq!(wait_code(&mut child), 143);
}
