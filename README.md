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

## Licence

MIT, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
