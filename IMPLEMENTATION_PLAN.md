# Implementation plan

Milestones follow the order in SPECIFICATION.md ("Reihenfolge"). Each milestone ends with measured acceptance criteria and a report to the owner.

| Step | Content | Status |
| --- | --- | --- |
| 0 | Scaffold: licence, README, specification, agent rules, CI, release workflow, container image | In progress |
| 1 | Engine core with MXL output, output assignment, cues with layers | In progress (engine, MXL writer, sync test done; see below) |
| 2 | NMOS registration and IS-05, Apply, health, metrics, clean shutdown | Open |
| 3 | API and WebSocket (transport, meter, panic) | Open |
| 4 | Web UI (layout, players, playlists, meters, routing display, edit and show mode) | Open |
| 5 | Library, upload, analysis, preload check, show save/load/export/import, restore after restart | Open |
| 6 | Cartwall | Open |
| 7 | Editing functions | Open |
| 8 | Browser preview and PFL (WebRTC) | Open |
| 9 | Timecode and LTC | Open |
| 10 | MIDI and keyboard learn | Open |
| 11 | Widgets | Open |
| 12 | Fader Start and panel control (after agreement with the mixer) | Open |
| 13 | Acceptance V1 to V14, then v1.0.0 | Open |

## Platform contract V1 to V14

Status: Fulfilled / Gap / N/A. Evidence: `file:line`.

| Rule | Summary | Status | Evidence |
| --- | --- | --- | --- |
| V1 | Configuration via env and JSON file, exit code 78, one settings table, STATE_DIR / LIBRARY_DIR, no secrets in log or export | Gap | – |
| V2 | MXL domains and flows, history duration, float32 48 kHz, flows created and removed on Apply, TAI check | Gap | – |
| V3 | Stable NMOS IDs from NMOS_SEED and stable output keys, labels, NMOS_LABEL, NMOS_TAGS | Gap | – |
| V4 | Registry without DNS-SD | Gap | – |
| V5 | IP literals only in announced addresses | Gap | – |
| V6 | All ports configurable, exit code 75 on bind failure | Gap | – |
| V7 | /livez, /readyz, /metrics with prefix mxl_audio_player_ | Gap | – |
| V8 | Clean shutdown on SIGTERM, exit code 143 | Gap | – |
| V9 | IS-05 (BCP-007-03), routing display via Query API | Gap | – |
| V10 | Config export and import (JSON), package export (ZIP) | Gap | – |
| V11 | State and library separated, SQLite online backup, chunked uploads | Gap | – |
| V12 | Non-root uid 1000, opt-in real time (max priority 49), CPU pinning, preload check against cgroup limit | Gap | – |
| V13 | Widgets: /widgets and /widget/<id>, frame-ancestors, CORS, postMessage | Gap | – |
| V14 | Acceptance table and v1.0.0 | Gap | – |

## Deviations from the specification

None yet. Number each deviation here (D1, D2, ...).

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
- D2: Start index `S` is the start of the next block the thread writes (about now), not now plus one commit. All layers share it, which is what the specification requires.
