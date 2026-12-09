# MXL Audio Player

Open-source multi-track audio player for the MXL platform (work in progress, no functionality yet).

Planned: several players in one web UI (cue list and cartwall), mono up to 7.1.4+ plus stereo backing tracks, cues with several layers started sample-accurately together, LTC, non-destructive waveform editing, media library, edit and show mode with RAM preload, panic button, browser preview (WebRTC), MIDI and keyboard learn, open REST and WebSocket API, NMOS IS-04/IS-05 senders per output.

The full behaviour is described in [SPECIFICATION.md](SPECIFICATION.md) (German, normative). The plan and the platform contract table are in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md).

## Status

Step 0 (scaffold). The binary only prints its version.

## Build

```sh
cargo build --release
docker build -f docker/Dockerfile -t mxl-audio-player .
```

## Settings

All settings are listed in one table in [SPECIFICATION.md](SPECIFICATION.md), section "Einstellungen". The table moves here once the defaults are decided.

## Licence

MIT, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
