# Changelog

All notable changes are listed here. The release text is taken from the section of the tag.

## [Unreleased]

### Added
- Non-destructive editing: in/out points, fade-in and fade-out with linear, logarithmic or S curves per layer, gain, normalising to a peak or LUFS target; waveform editor with zoom and thumbnails in the web UI. `GET /api/v1/analysis` returns the waveform envelope, peak and integrated loudness (ITU-R BS.1770, written for this project).
- Cartwall player: banks with a free grid, pads with one-shot, loop, gate and toggle modes, retrigger behaviour (restart, stop, ignore), choke groups, fade-in and fade-out; `PUT /api/v1/players/{id}/banks`, `POST .../pads/{bank}/{index}/press|release`; web UI with fullscreen view. Engine: looping voices and fade-in.
- Show storage: players, cue lists, outputs and mode are saved to `STATE_DIR/show.json` after every change and restored at start (also when the library is not mounted yet); `GET`/`PUT /api/v1/show` export and load, buttons in the web UI. A bad show changes nothing; loading is refused while anything plays.
- Web UI (first version) at `/`: outputs and Apply, cue-list players, Go and transport, meters, library with upload; library API under `/api/v1/library`.
- Engine core: audio thread on the TAI block clock, outputs, cues with layers started at one common sample index, MXL flow writer, WAV decoding.
- Settings from environment and JSON file (exit 78, 75), NMOS node (IS-04, IS-05 for MXL) via the `mxl-nmos` crate, Apply of outputs at run time, `/livez`, `/readyz`, `/metrics`, clean shutdown (exit 143).
- REST and WebSocket API under `/api/v1` (transport, standby/Go, layer level and mute, mode, Apply of outputs, Panic with a 100 ms fade, OpenAPI at `/api/v1/openapi.json`), optional `API_TOKEN` for calls that change something, WebSocket `/api/v1/ws` with state changes and ten ticks a second (positions, meters in dBFS).
- Engine: fade-out on stop and panic, live layer level and mute, voice positions.
- Timecode display in the web UI (specification).
- Repository scaffold: licence, specification, agent rules, CI and release workflows, container build.
