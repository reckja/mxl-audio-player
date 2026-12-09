# Changelog

All notable changes are listed here. The release text is taken from the section of the tag.

## [Unreleased]

### Added
- Timecode and LTC per player: SMPTE 12M linear timecode at 24, 25, 29.97 (also drop-frame) and 30 fps on its own mono output (an NMOS sender per player), computed from the sample position so blocks join without a seam. Modes: follows the cue (start value plus position; pauses, seeks and ends with it, in the same block) or free-run (start and stop by API). Start value, frame rate and behaviour at Panic (stop or keep running) per player. `PUT`/`DELETE /api/v1/players/{id}/timecode`, `POST .../timecode/start|stop`; the value (`HH:MM:SS:FF`, `;` at drop-frame) is in the player state and in every WebSocket tick. Web UI: timecode display in the player, large display, settings dialog and a click-through wizard for new players (type, name, timecode).
- Preview listening (PFL): `POST /api/v1/preview` renders a library file (range, fades, level, optional single channel, start offset) as a stereo downmix, encodes it as Opus and publishes it to MediaMTX; the browser plays it via WHEP. One stream per browser session, never reaches an output or a meter, works in show mode, ends 15 s after the last keepalive. Built-in MediaMTX child process (supervised, ports 8964/8609/8209) or the stack's shared one (`PREVIEW_PUBLISH_URL`, `PREVIEW_WHEP_URL`); button «Vorhören» in the editor; the container image carries MediaMTX.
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
