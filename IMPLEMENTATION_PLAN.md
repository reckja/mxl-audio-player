# Implementation plan

Milestones follow the order in SPECIFICATION.md ("Reihenfolge"). Each milestone ends with measured acceptance criteria and a report to the owner.

| Step | Content | Status |
| --- | --- | --- |
| 0 | Scaffold: licence, README, specification, agent rules, CI, release workflow, container image | Done (image build runs in CI; release workflow not run, no tag yet) |
| 1 | Engine core with MXL output, output assignment, cues with layers | Done (engine, MXL writer, sync test; see below) |
| 2 | NMOS registration and IS-05, Apply, health, metrics, clean shutdown | Done; checked against an nmos-cpp registry and the AMWA tests (V4, V9) |
| 3 | API and WebSocket (transport, meter, panic) | Done (see below) |
| 4 | Web UI (layout, players, playlists, meters, routing display, edit and show mode) | Done: fixed fields without scrolling on Full HD, pinnable library, meters per player. Open: fields the user can rearrange or resize |
| 5 | Library, upload, analysis, preload check, show save/load/export/import, restore after restart | Done (V10, V11, V12) |
| 6 | Cartwall | Done |
| 7 | Editing functions | Done |
| 8 | Browser preview and PFL (WebRTC) | Done here; audio over WHEP with real MediaMTX and a browser on another host waits for hardware. PFL buttons on single cues and tiles open |
| 9 | Timecode and LTC | Done here (generator, LTC output, display); LTC against a real decoder waits for hardware; timecode track from a file open |
| 10 | MIDI and keyboard learn | Done here with the keyboard and synthetic events; real MIDI devices wait for hardware |
| 11 | Widgets | Done |
| 12 | Fader Start and panel control (after agreement with the mixer) | Control: open API and `docs/api.md` (the owner's bridge does the panel). Panel: `GET /api/v1/panel/players` and `…/cues` (`docs/panel-api.md`). Fader Start: built as an NMOS IS-07 client (D10) and as a TSL UMD tally listener (D11) in the player; the open question with the mixer maintainer is whether the mixer offers IS-07 event sources, until then the push path through the transport API works as before |
| 12d | Cue end behaviour, running cue in view, end-of-track colours, stream meter (ideas from the owner, 13 Dec) | Done: per cue Stop / Auto-Continue / Auto-Follow with wait, Loop, Solo (`after`, `after_wait_ms`, `looping`, `solo`); symbols in the cue row; show mode scrolls to the running cue with the next one below; position bar, clock and tile turn orange at 5 s and red at 2 s; level bars (`peak_db`) on the stream card. Deviation D7 below |
| 12c | Stream player (idea from the owner, 11 Dec) | Done: `kind: stream`, URL, buffer, fade-out and «stream missing», PCM; SPECIFICATION.md «Stream-Player». Not tested against a real web radio or on hardware |
| 12b | Own web page per player (idea from the owner, 11 Dec) | Done: `/player/<id>`, password, switch, own port; SPECIFICATION.md «Eigene Webseite pro Player» |
| 13 | Acceptance V1 to V14, then v1.0.0 | Acceptance table below; the tag waits for the owner's OK |

## Platform contract V1 to V14

Status: Fulfilled / Gap / N/A. Evidence: `file:line`.

| Rule | Summary | Status | Evidence |
| --- | --- | --- | --- |
| V1 | Configuration via env and JSON file, exit code 78, one settings table, STATE_DIR / LIBRARY_DIR, no secrets in log or export | Fulfilled | `src/config.rs:108` (env, file, defaults, exit 78, secret hidden); `src/state.rs:21`. Export without secrets: `GET /config/export` carries no token (`src/api.rs` test `the_export_lists_files…` checks the JSON for `token`); `Config` Debug hides `API_TOKEN` (`src/config.rs`). All settings in one table in README (checked against the code: every name in the table is read by `src/config.rs` or by `mxl-nmos` `apply_env`, every name read in `src/config.rs` is in the table) |
| V2 | MXL domains and flows, history duration, float32 48 kHz, flows created and removed on Apply, TAI check | Fulfilled | `src/mxlio/domain.rs:123`, `src/outputs.rs:136`, `src/main.rs:82`; `tests/apply.rs`. TAI warning: log, `/readyz` (`timing_trusted`), metric `timing_trusted` and a banner in the web UI (`web/index.html` `#timingWarn`, EN/DE; the UI reads `/readyz` at every connect). Not tested with a host whose TAI offset is wrong (the banner path was checked in the browser by faking the `/readyz` answer) |
| V3 | Stable NMOS IDs from NMOS_SEED and stable output keys, labels, NMOS_LABEL, NMOS_TAGS | Fulfilled | `src/mxlio/mod.rs:51`, `src/outputs.rs:51,136`; `tests/apply.rs` (same key keeps its id, other count needs a new key) |
| V4 | Registry without DNS-SD | Fulfilled | `mxl-nmos` crate via `Config::nmos_settings` (`src/config.rs`). Run on 11 Dec 2026 against an nmos-cpp registry built from the upstream sources (Registration API 8010, Query API 8011, DNS-SD off): the node, device, senders, flows and sources appear in the Query API and stay registered; after the registry was stopped and started again `/readyz` went 503 and back to 200 within 2 s and the node was registered again with the same ids |
| V5 | IP literals only in announced addresses | Fulfilled (one interface) | `NMOS_HOST_ADDRESS` of `127.0.0.1` or a name exits 78 (run, and unit test in `src/config.rs`). In the real registry the node `href`, `api.endpoints[].host`, the device `controls[].href` are the IP literal (checked in the Query API). Not tested on a multi-homed host |
| V6 | All ports configurable, exit code 75 on bind failure | Fulfilled | `src/main.rs:17-19,55-65`; `tests/process.rs` (busy port exits 75, no domain left) |
| V7 | /livez, /readyz, /metrics with prefix mxl_audio_player_ | Partly | `src/server.rs` (`render_metrics`); unit tests in `src/api.rs` (`metrics_show_mode_players_memory_and_pinning`, label escaping, `preload_refused`); `tests/process.rs`. Now exported: state per player, show/edit mode, preload bytes, memory limit, errors by cause incl. `preload_refused`, `sender_enabled`, `audio_cpu`, `cpu_pinned`. Gap: buffer fill is not available (the audio thread has no queue to measure; `audio_late_blocks_total` is the underrun signal), so the rule is not fully met; the owner decides whether late blocks are enough (O2). `/readyz` unchanged (outputs and registration) |
| V8 | Clean shutdown on SIGTERM, exit code 143 | Fulfilled | `src/main.rs` (runtime ends with `shutdown_timeout`, web drain capped at 2 s); `tests/process.rs`: SIGTERM exits 143 and removes the domain, `a_stalled_upload_does_not_delay_the_exit`, `the_built_in_mediamtx_is_terminated_with_the_player`; `src/rt.rs` unit test: a running blocking job does not hold the runtime. Real registry (11 Dec): after SIGTERM the node left the Query API (DELETE), the own domain directory was removed with `MXL_CLEANUP_ON_EXIT=true`, exit within 2 s. Limit: a job that holds the session lock is waited for until `SHUTDOWN_TIMEOUT_S` (none is long today) |
| V9 | IS-05 (BCP-007-03), routing display via Query API | Fulfilled (O3 open) | `master_enable` false is applied as "reported inactive": the `mxl-nmos` node keeps it and reports it in IS-04 `subscription.active` and IS-05 `/active`; the activation hook logs it; metric `sender_enabled`. The audio engine and the flow are not stopped by design (a player must not stop for a routing change; owner may revise, O3). Test: `tests/process.rs` `master_enable_false_reports_the_sender_inactive_and_the_engine_keeps_running`. Routing display: `src/routing.rs` polls the registry's Query API every 3 s (`GET /receivers`, paging links followed), keeps the receivers whose `subscription.sender_id` is one of our senders and publishes `GET /api/v1/routing` and the WebSocket message `routing`; the UI shows "→ receiver, …" under each output meter (EN/DE). No new dependency (a small HTTP/1.0 client). Unit tests with a local mock Query API (two pages, errors, dead registry). Run against nmos-cpp with a receiver registered by a script: connected receivers appeared in the UI, a disconnect showed within one poll. AMWA nmos-testing (IS-04-01, IS-05-01, IS-05-02, BCP-007-03-01, DNS-SD off, 11 Dec): 150 Pass, 0 Fail; the rest is `Test Disabled`/`Could Not Test` because the player has no receivers, uses no IS-10 and DNS-SD was off. Only `http://` Query addresses are supported
| V10 | Config export and import (JSON), package export (ZIP) | Fulfilled | `src/config_io.rs`, `src/api.rs` (`/config/export`, `/config/import`, `/config/package`); tests in `src/api.rs` (`the_export_lists_files…`, `import_reports_missing…`, `a_package_round_trips…`, `bad_packages_are_refused`). Package endpoints are the owner's open `TODO_` in the spec: `GET`/`POST /api/v1/config/package`, owner to confirm. Not tested: a package of many GB |
| V11 | State and library separated, SQLite online backup, chunked uploads | Fulfilled (D5) | `docs/state.md`; `src/api.rs` (`put_library`, `.uploads`); test `uploads_in_chunks_resume_and_leave_nothing_behind`, `stale_uploads_are_removed_at_start`. D5: JSON files instead of SQLite |
| V12 | Non-root uid 1000, opt-in real time (max priority 49), CPU pinning, preload check against cgroup limit | Partly | Done and tested here: affinity choice (`src/rt.rs`: SMT pairs, no SMT, one CPU, empty mask, sysfs fixture), capability raise logic (`raise_in`) and the real `capget`/`capset` call, SCHED_FIFO with warning and `realtime` 0 as fallback (`src/engine.rs`), cgroup v2/v1/meminfo parsing with fixture files, preload estimate and refusal, `409` bodies, `GET /preload` (`src/preload.rs`, `src/api.rs` tests), `PRELOAD_RESERVE_MB` (`src/config.rs`). Image: uid/gid 1000, `setcap cap_sys_nice+p` (checked by reading, `docker build` not run here). `deploy/compose` with `read_only` and `tmpfs`, `deploy/k8s/audio-player.yaml`. Run on 11 Dec 2026 on a real kernel: the binary with `setcap cap_sys_nice+p`, started as uid 1000 with only `SYS_NICE` in the bounding set (as Kubernetes does): the audio thread ran SCHED_FIFO priority 49, pinned to one CPU, `realtime` 1; with an empty bounding set: warning in the log, `realtime` 0, the player kept running. Note: a binary with a file capability ignores `LD_LIBRARY_PATH`, libmxl must be on the linker path (the image installs it so). Waits for hardware: SCHED_FIFO under load and with CPU isolation, real cgroup limits and Guaranteed QoS in Kubernetes, `docker build` run by hand (CI builds the image; Docker Hub is not reachable from the test machine) |
| V13 | Widgets: /widgets and /widget/<id>, frame-ancestors, CORS, postMessage | Done (automated tests + headless render; embedding test in a real panel open) | – |
| V14 | Acceptance table and v1.0.0 | Table written (section "Acceptance V1 to V14"); v1.0.0 not tagged, waits for the owner's OK | see below |

## Acceptance V1 to V14

State of 10 December 2026. "Here" means shown by tests or by running the program in the build environment (no audio hardware, no real registry, no real MXL network). "Waits for hardware" means it can only be shown on a real target. Nothing below is a claim for a real show.

| Rule | Done and shown here | Waits for hardware or for a decision |
| --- | --- | --- |
| V1 | Settings from env and file, exit 78 with the setting named, one table in README, no token in log, export or `GET` | – |
| V2 | Domains and flows created and removed on Apply (`tests/apply.rs`, 12 libmxl tests with `--ignored`; also seen in the registry), TAI warning in log, `/readyz`, metric and UI banner; foreign `domain_def.json` is kept and an error is logged | – |
| V3 | Stable IDs and keys (`tests/apply.rs`); in the real registry: same ids after a restart, reordering changes no id, a label change is registered at once with a new version, a different channel count for a key is refused (400), `NMOS_TAGS` on node and device | – |
| V4 | Registration, re-registration after a registry restart, `/readyz` 503 and 200, against nmos-cpp with DNS-SD off | – |
| V5 | IP literals only (checked in the registry), loopback and names refused with exit 78 | A multi-homed host |
| V6 | Ports from settings, exit 75 on a busy port (`tests/process.rs`) | – |
| V7 | `/livez`, `/readyz`, `/metrics` with the prefix, labels escaped | `buffer_fill` (O2, decision) |
| V8 | SIGTERM exit 143, node removed from the registry (DELETE), domain removed, stalled upload and MediaMTX child tests | – |
| V9 | IS-05 staged/active and `master_enable` against the real registry (the registry shows `subscription.active`), routing display via the Query API, AMWA `nmos-testing` IS-04-01, IS-05-01, IS-05-02, BCP-007-03-01: 150 Pass, 0 Fail | `master_enable=false` semantics (O3, decision) |
| V10 | Export, import, package round trip, bad packages refused | A package of many GB |
| V11 | Chunked, resumable uploads, nothing left after an abort, atomic state files (D5) | – |
| V12 | Affinity choice, capability raise, cgroup parsing, preload refusal and `409` bodies, compose and Kubernetes examples; real SCHED_FIFO 49 as uid 1000 with a file capability, and the fallback without it | SCHED_FIFO under load, CPU isolation, Guaranteed QoS, a cluster run |
| V13 | Five widgets, CSP `frame-ancestors`, CORS, `postMessage`, headless render | Embedding in a running panel |
| V14 | This table | The tag `v1.0.0` waits for the owner |

Also waiting for hardware or a real counterpart (not tied to one rule): real MIDI devices, LTC against a hardware decoder, the Companion module in a running Companion, listening tests of panner and monitor, comparison of the pan law with the mixer's, real iOS and Android browsers, an RF64 file over 4 GB, WHEP audio through the platform's MediaMTX.

Not tested with a real counterpart: a real Receiver connecting through IS-05 (the player has none; a script registered a receiver with a subscription), the mixer's crosspoint tool, nmos-js.

Known open features (no hardware needed, not built): several backing outputs per player in the wizard, free arrangement of the fields by the user (the fixed fields are built), PFL buttons on single cues and tiles, a pan control for cartwall layers in the UI (API only), a timecode track from a file, per-cue timecode start from the BWF `time_reference`, translated server error messages in the German UI, touch drag of library files into cues (use "+ Cue").

## Idea from the owner: stream player (built, see CHANGELOG and SPECIFICATION.md "Stream-Player")

The owner's decisions (11 Dec): the usual public codecs, one URL per player, on a lost connection a quick fade-out and the message «stream missing» in the player, a buffer in the player (best practice), and PCM as well. Built: HTTP client (`ureq`), MP3, AAC, Ogg Vorbis, FLAC (`symphonia`), PCM (WAV and raw `audio/L16/L24/L8`, own reader), streaming 48 kHz converter, ring buffer with a 50 ms guard fade, reconnect with back-off. Spotify stays out of scope (no audio access for other software, terms of use).

## Idea from the owner: panning (built, see CHANGELOG and SPECIFICATION.md "Panning")

A stereo (or mono) layer on a multichannel output (for example 5.1) with a pan position, and a pan that moves over the clip (automation, rear to front). Needs a decision: pan law and layout per output (5.1 front/rear axis, 7.1.4 height), automation as keyframes with curve per layer, editor UI (pan pad plus timeline lane), engine: per-layer gain matrix updated per block. The owner agreed (9 Dec): panning is a choice when creating the player (off by default, so simple stereo/mono players stay simple); constant-power pan law. To be added to SPECIFICATION.md before building.

## Idea from the owner: new-player wizard (agreed in principle, 9 Dec)

A small click-through dialog when adding a player, replacing the plain name prompt. Questions: kind (cue list or cartwall), name, colour; main output layout (mono to 7.1.4) and backing-track layout (stereo, none); click track (yes/no); timecode (yes/no, own mono LTC sender); panning (no / static / over time); Fader Start (yes/no, and which fader triggers it, once step 12 is agreed with the mixer); default behaviour after a cue (play next automatically or wait for the next Go). Each answer maps to a field of the player in `show.json` (new fields with defaults, so old shows still load) and the outputs it needs are created together with it. Built in pieces: the wizard shell with the answers that already exist (kind, name, colour, layouts, after-cue behaviour) comes with step 9, timecode with step 9, panning, click and Fader Start when their steps land (those questions stay hidden until then).

## Idea from the owner: several backing tracks, BWF and compressed files (9 Dec)

- A player may have several backing-track outputs (each stereo or mono), not just one.
- Broadcast WAV: read the `bext` and iXML chunks; a polyphonic file (for example 5.1 main plus stereo backing plus click) is split by a track map per file (channel to output, taken from iXML track names when present, otherwise chosen in the import dialog and kept with the file in the library). Wave-Format-Extensible and RF64 for files over 4 GB.
- MP3 and AAC (also in m4a): decode with the pure-Rust `symphonia` crate (MPL-2.0, used as an unmodified dependency, listed in THIRD_PARTY_NOTICES), together with FLAC and OGG. Needs a resampler for files that are not 48 kHz (`rubato`, MIT), done once at import into the cache, so the show never resamples live. AAC decoding may need a patent licence in some countries; noted in the notices.
Order: resampling and FLAC/MP3/AAC first (small), BWF track map with the wizard.

## Idea from the owner: monitoring the live playback in the browser (10 Dec, built: see CHANGELOG)

The owner's answers (10 Dec): «Live stumm» is always off after a restart; several browsers may listen at once, with a display of how many listen now; the downmix to stereo is a JSON parameter like in the mixer (defaults ITU). Built as sketched below, hub thread in `preview/monitor.rs`, JSON in `downmix.rs` (format of the mixer's downmix preset since 10 Dec; channel orders confirmed by the owner with the mixer's table on 10 Dec).

Wanted: a «Monitor» button per player or cartwall, and one for the whole browser window. With it on, a normal Play sounds live (on the MXL outputs) and also in this browser. A second button «Live stumm» per player keeps the sound off the live outputs while it is still heard in the browser (rehearsal, check before the cue goes out).

Sketch: the engine writes a stereo downmix of each player's voices (after layer gain and mute, before the output routing) into a lock-free ring; a monitor thread per listening browser session encodes it as Opus and publishes it through the same MediaMTX and WHEP path as the file preview. «Live stumm» is a flag of the player in the engine (its voices skip the output buffers, the monitor ring still gets them; state in the show file, shown in red on the card and in the meter bridge, available in show mode but behind a deliberate press; the LTC is not affected). The monitor is not sample-aligned with the outputs (tens of milliseconds late) and is for listening only. Open questions for the owner: should «Live stumm» survive a restart or always come back off; one browser per monitor or several at once; downmix of 5.1 and 7.1.4 to stereo (ITU or just front plus half of the centre).

## Formats status

Done: decoders and resampler (see CHANGELOG). Broadcast WAV: per-layer channel selection and iXML track names are done (see CHANGELOG). The split dialog («Spuren» in the library) is done. RF64, BW64 and `bext` are done (the `bext` time reference is shown in the API only, not yet used as a start time); decoding runs when a clip is loaded into RAM (long MP3s take a moment at the first load; the length shown in the library is remembered per file).

## Step 10 status

Done: controls module in `web/index.html` (parse, learn, bind, run, key and MIDI input, feedback, import and export with checks, dialog). Tested in a headless browser with injected MIDI and real key presses (learn, run, level, mute, pad, panic); not tested with a physical controller or the Web MIDI permission flow (the headless browser refuses MIDI).

Open: PFL targets (the PFL buttons on cues and tiles are still missing); a file format name agreed with the mixer (ours is `mxl-audio-player-controls`, version 1; the control part is the mixer's, plus `type: "key"`); motor-fader feedback for layer levels; per-device channel filter.

## Step 9 status

Done: `ltc` module (frame counting incl. drop-frame, label conversion, 80-bit word with polarity correction, biphase-mark signal; tested by decoding the signal back at all five rates, rendered in odd block sizes), generators in the engine (`Output::ltc`, commands TcRun/TcStop/TcReset/TcUnlink, voices that drive a generator), session (config per player, follow and free-run, panic behaviour, checks against outputs and players, Apply keeps the LTC output), API, UI (display, large display, settings, wizard).

Limits: no playback of a timecode track from a file (the specification calls it optional); start value per cue and tile since D12; LTC edges are hard (no rise-time shaping); not yet checked with a hardware reader or a second program decoding the MXL flow; 24 h wrap only through the label.

## Step 8 status

Done: preview module (own thread per browser session: render, stereo downmix, Opus 10 ms at 128 kbit/s, RTSP publish), MediaMTX supervision and shared mode, preview API, «Vorhören» in the editor (WHEP client with retry), Dockerfile stage with a checksum-pinned MediaMTX.

Not tested here: against a real MediaMTX and a real browser (no binary or network in the build sandbox); the RTSP publisher is tested against a fake server, the WHEP client up to the connection attempt. To check by hand: open the editor, press «Vorhören».

Open: PFL buttons on cues and pads, keyboard trigger for PFL.

## Step 7 status

Done: layer in/out, fades with curves (engine), analysis module (peak, LUFS per BS.1770-4 with K-weighting and both gates, tested against the 997 Hz calibration), editor dialog, thumbnails, normalise to peak or LUFS.

Limits: loudness is measured over the whole file, not the played range; the envelope is computed on request from the decoded file (no cache on disk, long files take a moment); channel weights known for mono, stereo, 5.1 and 7.1, otherwise all channels count equally. Preview listening comes with step 8.

## Step 6 status

Done: pads and banks in the show (`kind: cartwall`), modes oneshot/loop/gate/toggle, retrigger restart/stop/ignore, choke groups, fades, press/release API, UI with tiles, settings dialog, library drop, fullscreen. Loop and fade-in are engine features (`PlayOpts`).

Not yet: PFL button on tiles, keyboard and MIDI triggers (step 10), several layers and in/out points per pad in the UI (the API accepts them), moving pads by drag, RAM preload check for the show mode (done, see V12). "Ausklingend" is shown by the browser for the fade-out time.

## Step 5 status

Done: show file (`show.json`, version 1) saved atomically after every change, restored at start with missing files tolerated (playing such a cue says which file is missing), `GET`/`PUT /api/v1/show`, UI buttons. `outputs.json` is only the seed while no show exists (D3 ends here).

Open: ZIP package with audio and checksums, analysis (peak/LUFS), chunked upload, resampling and FLAC/MP3 decoding, layout in the show (with the free layout in step 4).

## Step 4 status

First version of `web/index.html` (one file, no CDN, German): header with Edit/Show and double-tap Panic, outputs dialog with templates and Apply, cue-list players (Go, transport, seek, standby, layers with level/mute, reorder), meters, library with search, upload and delete, token dialog, WebSocket with reconnect. Also `GET/PUT/DELETE /api/v1/library`.

Not yet: free layout with drag and resize, cartwall, waveform, cue fades and follow-on behaviour, per-player Panic/timecode settings, routing display, keyboard shortcuts, touch drag and drop (up/down buttons and "+ Cue" work). Gain slider is -60..+12 dB (left end = off). Tested with Playwright at 1440x900 and 1024x768, not on a real touch device.

## Step 3 status

Done: `session.rs` (players, cue lists, standby/Go, transport, mode, Apply guard, Panic), `api.rs` (REST, WebSocket, token, OpenAPI), engine fade/layer/position additions. Tested with a fake output backend (unit) and with real flows in the process test.

Decisions and limits:
- Cues exist in memory only until step 5 (show storage); outputs persist in `outputs.json` (D3). Audio comes from `LIBRARY_DIR` as 48 kHz WAV; decoded when the cue list is set, never at play time.
- Several cues of one player may run at once (Go does not stop the previous cue); Pause, Resume, Stop and Seek act on all of them.
- Show mode locks structure (players, cues, Apply); transport, level and mute stay usable.
- Apply is refused while a layer uses a removed output or while something plays.
- Token: calls that change something need it; reading (state, WebSocket, OpenAPI) is open. Revisit if the platform wants reads protected.
- Review findings fixed: Apply waits for fade tails, voice limit answers 409, resume shows the intended state. Known: a parallel `PUT cues` on another player can evict freshly loaded files (retry works).
- Not yet: timecode per player (step 9), show load/export (step 5), WebRTC (step 8).

## Step 2 status

Done: settings from environment and JSON file with exit 78 and 75 (`src/config.rs`), NMOS node through the `mxl-nmos` crate (IS-04, IS-05 for MXL, registration, persistence of connections), Apply of outputs at run time (flows and senders created, removed and relabelled, ids follow the stable key, a changed channel count needs a new key), `/livez`, `/readyz`, `/metrics`, clean shutdown with exit 143. Measured: `tests/apply.rs` (2 tests) and `tests/process.rs` (4 tests) pass against real libmxl; unit tests for the settings.

Not tested: registration against a real registry (none in the sandbox; the crate has its own registry tests), AMWA nmos-testing (the mixer's `ci/amwa.sh` is the template, to add), real-time scheduling, `master_enable` false on a sender.

## Platform review (12 Dec) and what was done

Fixed in this repository: password hash never output and cookie signed with a process secret; used output keys remembered (a removed key cannot come back with another channel count); cues checked against the file they play now, replacing a file that cues use refused, `/livez` fails when the audio thread stands still; release manifests; clock jump back and silence after a stall; ZIP size limits; documentation of the stream URL (opens any address from the server's network); repository hygiene (no request document to a person, no names, provenance of the test files). Not in this repository (owner): make the image public or give the platform pull access, branch protection on `main`, the release `0.1.0` (no tag without the owner).

## Deviations from the specification

The numbered deviations (D1 to D9) are listed in the section «Step 1 status» at the end of this file.

## Open decisions (numbered, for the owner)

- **O1: name and default of the preload reserve.** SPECIFICATION.md says `PRELOAD_RESERVE` = `TODO_`. The agent proposes `PRELOAD_RESERVE_MB` (MiB, integer, 0 allowed) with the default `512`. It is in the settings table in code and README only, not in SPECIFICATION.md. Owner to confirm or rename; then the specification table is updated.
- **O2: buffer fill metric (V7).** The audio thread renders each block just before its deadline and has no queue, so there is no real fill level. Not exported instead of inventing a value. `audio_late_blocks_total` is the underrun signal. Owner decides whether this meets the rule or whether another measure (for example the margin to the deadline) is wanted.
- **O3: `master_enable` false on a sender (V9).** Applied as "reported inactive", the flow keeps being written and the engine keeps playing. The alternative, stopping the MXL writer for that output, would silence a running show on a routing change; not done without a decision.
- **O4: CPU placement of other threads.** The runtime workers and the blocking pool (analysis, decoding, Opus encoding) and the MediaMTX child are restricted to the CPUs of the mask that the audio thread does not use. The audio thread keeps its own core only by convention: nothing else is pinned to it, but the kernel may still run interrupts there. With a one-core SMT mask the audio thread takes one sibling and the rest shares the other.
- **O5: memory estimate unit and scope.** Sizes are decoded 48 kHz float32 (frames x channels x 4); `MB` in the UI is MiB. The check counts each show file once, plus clips in memory that no cue uses; it does not count the process's own heap (the reserve covers it). It runs on `PUT /mode` to show only; a show restored in show mode after a restart is not re-checked (its files are loaded at start).

## Platform facts (mxl-stack, 9 December 2026)

Port pair 8200 and 3352 is free in the stack's port plan. Preview uses the stack's shared MediaMTX (`PREVIEW_*`, prefix `stack/audio-player`); the built-in MediaMTX is for standalone use. Registry (nmos-cpp, 3210 to 3212) and crosspoint (8099) are the routing tools: every output, including the LTC output, appears there as a sender. Compose example: `deploy/compose/audio-player.yaml`. To do at release: a README entry and a compose block in `LeeO86/mxl-stack` (a request to its maintainer).

## Open values (`TODO_`)

Ports, `NMOS_SEED`, `NMOS_LABEL`, `MXL_OUTPUT_DOMAIN_DIR`, MediaMTX ports, config file name, endpoints for panic, mode, show and package export, `GET /api/v1/outputs`, DMF details. These are asked from the owner before step 1 and 2 start. The example manifests in `deploy/` follow once the ports are decided.

## Step 1 status

Done: audio thread on the TAI block clock, outputs with fixed channel counts (slots, set and removed at run time), voices with layers started at one common index, pause, resume, seek, stop, peak meter, garbage ring (no free in the audio thread), MXL flow writer and flow definition, WAV decoding (48 kHz). Measured: `tests/mxl_sync.rs` writes a 5.1, a stereo and a mono flow from one cue and finds the click at the same sample index in all 9 channels (5 runs, all passed; needs libmxl, run with `--ignored`). Unit tests drive the engine block by block.

Open in step 1:
- Resampling of 44.1 and 96 kHz files and more decoders (FLAC, MP3) in the preload step; WAV at 48 kHz only for now.
- Fade-out on stop and panic (step 3), RMS and LUFS meters, `PLAYER_RT_PRIORITY` from the config (step 2; the engine already takes `rt_priority`).
- Test on real-time scheduling and on a host with a correct TAI offset (the sandbox host has none; the test only needs both sides on the same clock).

Deviations:
- D1: libmxl is built with the system `fmt` and `spdlog` here (vcpkg downloads are blocked in the sandbox). CI and the image use `scripts/build-mxl.sh` as in the mixer.
- D3: Until the show is stored (step 5), the outputs come from `STATE_DIR/outputs.json` (a list of `{key, label, channels}`). Apply exists in the library (`Outputs::apply`) but has no HTTP endpoint before step 3.
- D4: `HOST_ID` (default: host name) is a setting; the defaults of `NMOS_SEED` and `NMOS_LABEL` use it, as in the mixer.
- D5: State is a few JSON files written atomically (tmp, fsync, rename) instead of an SQLite database (V11). A plain file copy of `STATE_DIR` is consistent per file and no file depends on another (`show.json` wins over `outputs.json`, which is only a seed), so no online-backup API is needed. Revisit if a database appears; then use SQLite's online backup.
- D6: Export, package and import of a show are refused in show mode (the spec locks save, load, export and import there), unlike the older `GET /api/v1/show`, which stays readable.
- D7: Auto-Continue and Auto-Follow are started by the session poll (ten times a second), so the next cue starts within about 100 ms of its due time, not on the sample. Loop is sample-exact (engine). A paused player starts nothing by itself; a wait that ends during the pause fires at Resume.
- D2: Start index `S` is the start of the next block the thread writes (about now), not now plus one commit. All layers share it, which is what the specification requires.
- D8: Outputs belong to exactly one player (0.2.0). Every output has an owner and a kind (`src/ownership.rs`); the kind sets the channel count; the label is made by the server (`<player> <kind> [n]`); a layer, pad, stream or timecode may only use an output of its own player; there is no global output editor and no routing inside the player (the audio mixer mixes). Shows and `outputs.json` from 0.1.0 are migrated when loaded (first user keeps the key and the NMOS ids, other users get a copy with a new key, unused outputs are dropped). `PUT /outputs` takes the complete list with `player` and `kind`. The specification says nothing about shared outputs; it is a decision of the owner (13 Dec).
- D9: Main LTC (exception to D8). One LTC output, key `main/ltc`, label «Main LTC», belongs to no player. A player can choose it instead of an own LTC output (wizard, Timecode dialog, or `PUT /players/{id}/timecode` with `output` = `main/ltc` and the generator of that output). All players on it share one generator and need the same frame rate; the player that started last drives it (the engine already hands a generator to the newest voice), and it keeps running when another player's cue ends. Changing between own LTC, main LTC and none needs the player stopped. It is a decision of the owner (13 Dec); the specification has no shared outputs.
- D10: Fader Start over NMOS IS-07 (extends the specification, which has the mixer call the API). The player is the IS-07 WebSocket client (`src/events.rs`): per cue-list player a setting with the address `ws://…`, the event source id, what to do when the fader opens (play the standby cue, Go, nothing) and closes (stop, pause, nothing). Boolean events, and number events with a threshold. The state after a connect (and every `reboot` message) is only the starting point; nothing starts by itself at connect. Subscription and health commands as in IS-07; reconnects with backoff; plain `ws://` only. Not done: the player is not registered as an IS-07 receiver in the IS-04 registry and has no IS-05 connection for it, because the node library `mxl-nmos` 0.1.1 only knows the MXL transport. The address and source id are set by hand (or by the mixer's team); an IS-05 receiver would need that library extended (what it needs: `docs/is07-receiver-request.md`). `PUT /players/{id}/fader-start`, `GET /fader-start`. The address is opened from the server's network position, like the stream URL (edit mode, `API_TOKEN`).
- D11: Fader Start over TSL UMD tally, because the mixer team sends TSL today and not IS-07. The player listens (`src/tsl.rs`, `src/events.rs`) on one port for UDP and TCP and understands TSL 3.1 (18 bytes) and 5.0 (little-endian; TCP framed with `0xFE 0x02` and doubled `0xFE`). The setting names port, screen (5.0), display index, lamp (any or 1 to 4; 5.0: right hand, left hand, text) and colour (5.0). The state change is handled like IS-07: the first state is only the starting point. Own parser, no new crate. The 5.0 framing and byte order are written from the public descriptions of the protocol and checked only against packets the tests build themselves, not against a real mixer. 4.0 is read as 3.1 (the extra bytes are ignored). `PUT /players/{id}/fader-start` gets the new fields; `url` and `source_id` are not used with TSL.
- D12: LTC start per cue and tile (the specification has one start value per player). `tc_start` on `CueDef` (so on tiles too). The timecode that follows playback uses it as the start label of the cue, else the player's `start`; the delay is applied on top. Follow mode is allowed for cartwall players (until now cue lists only): the tile that starts last drives the generator. Labels are checked against the frame rate when cues are saved and when the timecode is set. `duplicate_starts` in the state is a warning only. A timecode track from a file is still not done.
- D13: players and outputs from the platform configuration (`PLAYERS_JSON`, `PLAYERS_FILE`; not in the specification's settings table). The platform plans the sender connections before a show exists. `src/seed.rs` reads and checks the list; `Session::provision` makes the missing players and outputs through the same paths as the UI (so keys, labels and ids are identical). It runs only at a start with no stored show: the list is the start of a production, not a lock. Everything can be changed afterwards and a stored show is never touched, so removed players do not come back. (A first version locked the listed players and outputs; the owner decided against it.) Outputs without a player from before 0.2.0 that nobody uses are dropped when the list is applied.
- D14: markers on a file (the specification lists «Marker und Cue-Punkte in der Datei» as possible later). Positions with an optional name, at most 64 per file, kept by the server in a hidden sidecar `.<file>.markers.json` next to the audio file (`src/markers.rs`; the audio file is never changed, the scan skips hidden files). The sidecar holds the frame count it was made for; a replaced file of another length shows none. `GET`/`PUT /api/v1/markers?file=` (PUT in Edit mode). They are only for looking at and jumping to (editor, thumbnail, position bar with seek or cue point); they do not change playback. Cue points in the file are not done: the cue point of PR #90 is a runtime position of the player.
- D15: routing matrix per layer (extends the specification, which has channel lists and the surround panner). `LayerDef.routing` holds sparse cells `{file_ch, output, out_ch, gain_db}` over all outputs of the player (`src/session.rs`). `Session::build_cue` turns one layer into one engine layer per output inside the same `Cue`, so all outputs start in the same render block (sample-aligned, one voice, one `active` entry). `LayerSpec.matrix` makes the engine add each file channel to its output channel with the cell gain (no allocation in the audio thread, zero cells are dropped when the cue is built). The live layer fader maps the layer index to the range of engine layers. Not together with `channels`, `pan` or `balance`; the show file keeps version 1 because the field is optional. Presets are pure functions in `src/route_presets.rs` (`POST /api/v1/routing/preset`). The UI is in the cue popup: «Routing …» turns the old output and channels into equivalent cells (a mono file on a stereo output with channels `1,1` becomes the cells 0→L and 0→R), the channel list shows one row per file channel with its own envelope (`GET /analysis` got `channel=`), «Matrix …» is the expert view; «Clear routing» goes back to the old fields. A pan curve is dropped after a question when routing is switched on. The pan disc follows in a later step.
- D16: RTP-MIDI and OSC as input for the browser mappings. The specification says the server knows nothing about MIDI and keyboard («Das Web UI übersetzt Eingaben in API-Befehle, auf dem Server läuft dafür nichts»). Network MIDI and OSC cannot reach a browser, so the server now has two optional UDP receivers (`src/control_in.rs`, in-tree, no new dependency): RTP-MIDI with the AppleMIDI session protocol (invitation, clock sync, goodbye; MIDI accepted only from invited peers, at most 16) and OSC 1.0. They only parse and relay; the mapping and the API calls stay in the browser, so the mappings still belong to the browser profile and work while a page is open. Relay: WebSocket message `control` on its own broadcast channel (a slow client loses live input instead of getting a full state), token bucket of 2000 events per second. Off by default, settings `RTPMIDI_ENABLED`, `RTPMIDI_PORT`, `OSC_ENABLED`, `OSC_PORT`, `CONTROL_INPUT_BIND`. Never touches the audio thread or the session. Not done: feedback to the devices, mappings on the server (headless), Bonjour announcement of the RTP-MIDI session, OSC pattern matching beyond `*` and `?` in imported mappings.
- D17: Export of an edited layer as WAV (waveform editor). The specification has no export; the editor stays non-destructive, the result is a new file. `POST /api/v1/export` renders one layer offline in a worker thread with `engine::shape_gain` (the audio thread's own fade and envelope function), `src/export.rs` writes 24-bit PCM or 32-bit float with `hound`, always at 48 kHz (the player's rate; files of another rate were converted when loaded). RF64 is not written: a result over 4 GiB is refused. Library writes follow the upload rules (Edit mode, `API_TOKEN`, hidden scratch file then rename, never over a file that cues use, no hidden path parts); a download needs no mode. Not done: rendering with routing or pan (an output matter), mixing several layers or a whole cue, a progress bar for very long files.
- D18: temporary start point (cue point) in the position bar of a cue list player (extends the specification, which starts a cue at its start or at the cue's own start value). A click in the position bar of the standby or the running cue sets a point and jumps there (Shift+click sets it without jumping); Play and Stop return to this last clicked point, GO starts from it once. Playing or selecting another cue, or editing the cues, clears it. It is not saved in the show and not part of the cue: `Player.cue_point (cue, frames)`, `PUT /api/v1/players/{id}/cue-point`, `cue_point` in the state. Built with PR #90, #92/#93 and #101.
- D19: beat grid on a file and quantised cue start (extends the specification, which starts a cue when told). The grid (`bpm`, `first_beat`, `beats_per_bar`) is an optional field of the marker sidecar (`.<file>.markers.json`, version stays 1, older sidecars load), set with `PUT /api/v1/grid`; `POST /api/v1/analysis/bpm` estimates tempo and a beat place from the first 150 s (onset autocorrelation, 60 to 200 bpm, an estimate for steady recorded music only). The cue option `start_quant` (`immediate`, `beat`, `bar`, `marker`, additive, default not written) makes the engine start the cue at the next place of the reference voice (the cue of the player that started last, not looping, playing): the session sends the grid or marker places in the time of the reference cue with the `Play` command (`quant`, a box made on the control side and handed back as `Garbage::Quant`, so nothing is allocated or freed on the audio thread) and the audio thread sets the new voice's base to the place inside the render block, so it is sample-aligned; nothing found or more than 30 s away means an immediate start. Tempo drift is not modelled (a regular grid), so it is not for live music. Built with the PR for D19.
- D20: run modes of a cue list (extends the specification, which lets each cue say what follows). The player gets a switch **Auto Continue** (`Player.auto_continue`, show field `auto_continue`, default off and omitted when off, `PUT /players/{id}/auto-continue`); **Repeat list** now only sends the standby back to the first cue when the last one is over and starts nothing by itself (before, it let the whole list run through). The per-cue `after` gets the values `player` (default, follows the switch) and `hold` (a hold point); `stop` of older shows and clients is read as `player`, so nothing changes for them while Auto Continue is off (the show version stays 1; a show saved with `player` or `hold` is not readable by older versions). A start of a cue that already runs fades the old copy out first, so there is one copy per cue.
- D21: downmix matrix editor in the Downmix dialog of the monitor (extends the specification). The data model keeps ONE active preset in `downmix.json`, so the dialog shows and edits the name of that preset but has no preset list; editing the reference stores it as id `custom`. Pairs the preset lacks are shown from the reference (new `GET /api/v1/downmix/reference`); the monitor uses the matrices into stereo. Gains are limited to −120 (= off) … +24 dB in the UI; the server refuses NaN, `inf` and above +24 dB.
