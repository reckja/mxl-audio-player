# MXL Audio Player

Open-source multi-track audio player for the MXL platform (work in progress, no functionality yet).

Planned: several players in one web UI (cue list and cartwall), mono up to 7.1.4+ plus stereo backing tracks, cues with several layers started sample-accurately together, LTC, non-destructive waveform editing, media library, edit and show mode with RAM preload, panic button, browser preview (WebRTC), MIDI and keyboard learn, open REST and WebSocket API, NMOS IS-04/IS-05 senders per output.

The full behaviour is described in [SPECIFICATION.md](SPECIFICATION.md) (German, normative). The plan and the platform contract table are in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md).

## Status

Steps 0 to 4 (first part): engine core, NMOS node, outputs with Apply, health and metrics, REST and WebSocket API (`/api/v1`, OpenAPI at `/api/v1/openapi.json`, described in `docs/api.md`), a first web UI at `/` (outputs and Apply, cue-list players, Go and transport, meters, file library with upload). Cartwall, waveform editing, timecode, preview, show save/load and MIDI follow.

Try it (needs libmxl; see `docker/Dockerfile` for how it is built):

```sh
mkdir -p /tmp/p/scan /tmp/p/state /tmp/p/lib   # put 48 kHz WAV files into /tmp/p/lib
LD_LIBRARY_PATH=/opt/mxl/lib HOST_ID=dev MXL_DOMAIN_SCAN_PATH=/tmp/p/scan STATE_DIR=/tmp/p/state \
  LIBRARY_DIR=/tmp/p/lib NMOS_HOST_ADDRESS=<your ip> target/release/mxl-audio-player
# then open http://localhost:8200
```

The show (outputs, players, cues, mode) is saved to `STATE_DIR/show.json` after every change and restored at start. `GET /api/v1/show` exports it, `PUT` loads it (the web UI has buttons). Audio files are not part of the JSON; the ZIP package with audio follows.

Outputs come from `STATE_DIR/outputs.json` until the show exists, for example:

```json
[{"key": "player-1/main", "label": "Main", "channels": 6}]
```

Ports: web `8200` (`/livez`, `/readyz`, `/metrics`), NMOS `3352`. Exit codes: 75 (port or libmxl), 78 (configuration), 143 (SIGTERM).

## Build

```sh
cargo build --release
docker build -f docker/Dockerfile -t mxl-audio-player .
```

## Settings

All settings are listed in one table in [SPECIFICATION.md](SPECIFICATION.md), section "Einstellungen". The table moves here once the defaults are decided.

## Real time and resources

- **User and file system.** The image runs as uid/gid 1000 with a read-only root file system. Writable: `STATE_DIR` (`/config`, also the configuration of the built-in MediaMTX), `LIBRARY_DIR` (`/data/library`, uploads), the MXL root and `/tmp`. The examples in `deploy/compose/` and `deploy/k8s/` set this up.
- **Real time (opt-in).** `PLAYER_RT_PRIORITY=1..49` puts the audio thread on SCHED_FIFO (never above 49; the kernel IRQ threads run at 50). The image carries `cap_sys_nice+p` as a file capability; the player raises `CAP_SYS_NICE` to effective before it starts the audio thread. Without the capability the thread stays on SCHED_OTHER, the log has one warning and `mxl_audio_player_realtime` is 0. Do not set `no-new-privileges` / `allowPrivilegeEscalation: false`: they disable file capabilities.
- **CPU.** The audio thread is pinned to a CPU from the process's own affinity mask (never a fixed number), preferably to a whole core (all SMT siblings in the mask). All other threads (analysis, meters, Opus encoding, MediaMTX child) are kept on the other CPUs of the mask. With one CPU in the mask nothing is pinned. Metrics: `mxl_audio_player_audio_cpu` (-1: not pinned) and `mxl_audio_player_cpu_pinned`. Use Kubernetes Guaranteed QoS with whole CPUs (even number, 4 preferred, at least 2); a CPU limit without it is throttled.
- **Memory and the Show mode.** Switching to Show decodes all files of the cues and pads into RAM. The preload check first reports missing and unsupported files, then compares the decoded size (48 kHz, float32) with the container memory limit (cgroup v2 `memory.max`, cgroup v1 `memory.limit_in_bytes`, else `MemTotal`) minus `PRELOAD_RESERVE_MB` (default 512, in MiB; name and default are proposed, see IMPLEMENTATION_PLAN.md, open decision O1). If it does not fit, `PUT /api/v1/mode` answers `409` and the web UI shows a dialog with the numbers and the largest files. `GET /api/v1/preload` gives the same estimate at any time. Rule of thumb: one hour of stereo is about 1.4 GB.
- **Metrics.** `mxl_audio_player_preload_bytes`, `..._memory_limit_bytes`, `..._show_mode`, `..._player_state{player,state}`, `..._sender_enabled{output}`, `errors_total{cause="preload_refused"}`. There is no `buffer_fill`: the audio thread has no queue to measure; `audio_late_blocks_total` is the underrun signal.

## Licence

MIT, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
