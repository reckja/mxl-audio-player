# MXL Audio Player

Open-source multi-track audio player for the MXL platform. Working, not yet released (see the acceptance table in `IMPLEMENTATION_PLAN.md`).

Features: several players in one web UI (cue list and cartwall), mono up to 7.1.4+ plus stereo backing tracks, cues with several layers started sample-accurately together, LTC (start value per cue and tile), non-destructive waveform editing with level and pan curves (stereo and surround) and export of the edited range as WAV, main LTC with delay and mute, Auto Continue and repeat list (like a DJ CD player), control surface API for a Fairlight console (`docs/panel-api.md`), Fader Start over NMOS IS-07 or TSL tally, media library, edit and show mode with RAM preload, panic button, browser preview (WebRTC), MIDI (Web MIDI, RTP-MIDI), OSC and keyboard learn, open REST and WebSocket API, NMOS IS-04/IS-05 senders per output.

The full behaviour is described in [SPECIFICATION.md](SPECIFICATION.md) (German, normative). The plan and the platform contract table are in [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md).

## Status

All steps of the plan are built except the points listed under "Known open features" in `IMPLEMENTATION_PLAN.md`: engine and MXL output, NMOS node with IS-05 and routing display, REST and WebSocket API (`/api/v1`, OpenAPI at `/api/v1/openapi.json`, `docs/api.md`), web UI (English and German, light and dark, responsive), cue lists and cartwalls, editing, panning, LTC, library with chunked uploads, show export and import, monitor and PFL in the browser, widgets and a Bitfocus Companion module. Since 0.7 and 0.8 also: the cue popup with a routing matrix (channel list and matrix over all outputs of a player), the surround pan ring with the puck that moves to the centre, a stop button per running cue, a cue point in the position bar, file markers and a beat grid with BPM estimate (cue start on the next beat, bar or marker), WAV export of an edited layer, RTP-MIDI and OSC as input for Learn, a collapsible side bar and meter bridge, and a cleaner cartwall header. Tested against an nmos-cpp registry and the AMWA tests; not yet on real audio hardware.

Try it (needs libmxl; see `docker/Dockerfile` for how it is built):

```sh
mkdir -p /tmp/p/scan /tmp/p/state /tmp/p/lib   # put 48 kHz WAV files into /tmp/p/lib
LD_LIBRARY_PATH=/opt/mxl/lib HOST_ID=dev MXL_DOMAIN_SCAN_PATH=/tmp/p/scan STATE_DIR=/tmp/p/state \
  LIBRARY_DIR=/tmp/p/lib NMOS_HOST_ADDRESS=<your ip> target/release/mxl-audio-player
# then open http://localhost:8200
```

Audio files of a ZIP become cues with «Import from ZIP …» in the player menu (an optional `audio-files.csv` gives order and names; `POST /api/v1/players/{id}/import-zip`).

The show (outputs, players, cues, mode) is saved to `STATE_DIR/show.json` after every change and restored at start. `GET /api/v1/show` exports it, `PUT` loads it (the web UI has buttons). Audio files are not part of the JSON; the ZIP package with audio follows.

Every output belongs to exactly one player (since 0.2.0). You create the outputs when you create the player (and later with «Outputs» on the player): a kind (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC for the timecode) fixes the channel count, and the name is fixed too: `<player name> <kind>`, with a number when a player has several of one kind («Band Backing Stereo 2»). Each output is an MXL flow and an NMOS sender. The player mixes nothing: the audio mixer mixes the senders of all players. A layer, pad, stream or timecode can only use an output of its own player. Old shows and `STATE_DIR/outputs.json` files with shared outputs are converted when they are loaded: the first player that uses an output keeps it (and its NMOS ids), the other players get a copy of their own, and outputs that nobody uses are dropped.

Ports: web `8200` (`/livez`, `/readyz`, `/metrics`), NMOS `3352`. Exit codes: 75 (port or libmxl), 78 (configuration), 143 (SIGTERM).

## Symbols and colours

`docs/manual.md` (English) and `docs/manual.de.md` (German) explain every symbol and colour of the web UI: header buttons, player card, the end-of-cue symbols (continue, follow, loop, solo), colours of the time display, cartwall tiles, stream card and meter bridge.

## Design

The UI follows the design guideline in [docs/DESIGN.md](docs/DESIGN.md), inspired by [audio/ui](https://www.audio-ui.dev) (MIT). No code of that project is used.

## Screenshots

The web UI in edit mode (dark theme; there is also a light theme and an automatic one). A cue-list player and a cartwall, with the meter bridge on the right (one frame per player) and the header bar on the left:

![Web UI, dark theme](docs/screenshots/ui-dark-edit.png)

The same in the light theme:

![Web UI, light theme](docs/screenshots/ui-light.png)

Every player has its own web page for the person who operates only that player (here a cue list and a cartwall on a laptop, a stream player on a phone):

![Own page of a cue-list player](docs/screenshots/page-cuelist.png)

![Own page of a cartwall](docs/screenshots/page-cartwall.png)

![Own page of a stream player on a phone](docs/screenshots/page-stream-phone.png)

The waveform editor with the level curve (points on the line change the level over time; the file stays unchanged; **Loop** repeats the marked part while you listen and move its edges):

![Waveform editor with a level curve](docs/screenshots/editor-level-curve.png)

The pan curve of the same editor for a stereo output (the blue line moves the signal between left and right; the level curve stays visible in the background):

![Waveform editor with a pan curve](docs/screenshots/editor-pan-curve.png)

On a surround output (here 7.1.4) a click on a point of the pan curve opens the speaker ring with the whole position at this point. Drag the puck around the ring for the direction and towards the centre for divergence (centre = equal level on all speakers):

![Surround pan of one point](docs/screenshots/editor-surround-pan.png)

The cue popup: the cue fields on top, below them the layers (slim rows; the arrow opens a layer with its waveform editor):

![Cue popup](docs/screenshots/cue-popup.png)

A layer can send every file channel to any channel of any output of the player: the channel list and, for experts, the matrix:

![Channel list of a layer](docs/screenshots/routing-channels.png)

![Routing matrix](docs/screenshots/routing-matrix.png)

The channels of a multichannel file: listen to them one by one and put them into groups, once for every player:

![Dialog Channels](docs/screenshots/channels-dialog.png)

The editor with a beat grid and markers of the file (and «Export …» for a rendered WAV file):

![Beat grid and markers](docs/screenshots/editor-markers-grid.png)

![Export dialog](docs/screenshots/export-dialog.png)

The manual is built in: the «Manual» button in the header opens it in a new tab (`/manual`, print it to get a PDF).

The cartwall menu holds bank, grid size and fullscreen, and the Controls dialog shows where RTP-MIDI and OSC listen:

![Cartwall menu](docs/screenshots/cartwall-menu.png)

![Controls dialog](docs/screenshots/controls-dialog.png)

«Control surface» in the player menu offers a player to the Fairlight console and chooses which consoles see it:

![Control surface dialog](docs/screenshots/control-surface.png)

The screenshots show demo data made from generated sounds (the stream URL is a placeholder). The web UI is English by default with German as the second language.

## Build

```sh
cargo build --release
docker build -f docker/Dockerfile -t mxl-audio-player .
```

## Settings

Order of the sources: environment, then the JSON file named by `PLAYER_CONFIG_FILE`, then the default. Players, outputs, layout and cues are not settings; they are part of the show. A wrong value stops the start with exit code 78 and names the setting.

| Setting | Default | Meaning | Takes effect |
| --- | --- | --- | --- |
| `HOST_ID` | host name | Instance name; default for `NMOS_LABEL` and the start of `NMOS_SEED` | restart |
| `STATE_DIR` | `/config` | State directory: show, outputs seed, downmix, NMOS connections (JSON files, V11, D5) | restart |
| `LIBRARY_DIR` | `/data/library` | Media library: original files (V11); chunked uploads go to `.uploads/` | restart |
| `WEB_PORT` | `8200` | Web UI, REST, WebSocket, `/livez`, `/readyz`, `/metrics`, widgets | restart |
| `NMOS_PORT` | `3352` | NMOS node (IS-04, IS-05); the NMOS WebSocket is on `NMOS_PORT`+1 | restart |
| `NMOS_SEED` | `<HOST_ID>-player` | Base of all NMOS and flow IDs (UUIDv5) | restart |
| `NMOS_LABEL` | `<HOST_ID>` | Label of the NMOS node | restart |
| `NMOS_TAGS` | `{}` | JSON object tag name → list of strings, on node and device | restart |
| `NMOS_HOST_ADDRESS` | first non-loopback IPv4 | IP literal that is announced (V5). It is also the address offered to the browser for the monitor audio (UDP, see `MEDIAMTX_ICE_UDP_PORT`) | restart |
| `NMOS_REGISTRY_ADDRESS` | unset | Address of the registration API; unset: no registration | restart |
| `NMOS_REGISTRY_PORT` | unset | Port of the registration API | restart |
| `NMOS_QUERY_ADDRESS` | registry address | Address of the Query API | restart |
| `NMOS_QUERY_PORT` | registration port + 1 | Port of the Query API | restart |
| `NMOS_DNS_SD` | `false` | `false` turns discovery and the mDNS announcement off (V4) | restart |
| `MXL_DOMAIN_SCAN_PATH` | `/Volumes/mxl` | Parent directory of the MXL domains | restart |
| `MXL_OUTPUT_DOMAIN_DIR` | `<scan path>/player-<first 8 hex of the domain id>` | Own output domain, directly below the scan path | restart |
| `MXL_OUTPUT_DOMAIN_ID` | UUIDv5 of `NMOS_SEED` | ID of the own output domain | restart |
| `MXL_HISTORY_DURATION_NS` | `200000000` (200 ms) | History duration of the flows in nanoseconds | restart |
| `MXL_CLEANUP_ON_EXIT` | `false` | Remove the own output domain on SIGTERM (as the mixer does) | restart |
| `SHUTDOWN_TIMEOUT_S` | `10` | Time for a clean shutdown (V8) | restart |
| `PLAYER_RT_PRIORITY` | off | SCHED_FIFO priority of the audio thread, at most 49 (V12) | restart |
| `PLAYERS_JSON` | (empty) | Players and outputs of the platform, made at start and locked in the UI, see «Players and outputs from the platform» | restart |
| `PLAYERS_FILE` | (empty) | The same list in a file (for example a ConfigMap); `PLAYERS_JSON` wins when both are set | restart |
| `PRELOAD_RESERVE_MB` | `512` | Memory in MiB the preload check leaves free (V12); name and default are open decision O1 | restart |
| `API_TOKEN` | unset (off) | If set, mutating calls need `Authorization: Bearer <token>`. A secret: never in the log, the exports or `GET` answers | restart |
| `WIDGET_FRAME_ANCESTORS` | `'self'` | Origins that may embed widgets (V13) | restart |
| `PREVIEW_PUBLISH_URL` | unset | RTSP base of a shared MediaMTX. Unset: built-in MediaMTX | restart |
| `PREVIEW_PATH_PREFIX` | `mxl-audio-player` | Path prefix of all preview streams | restart |
| `PREVIEW_WHEP_URL` | unset | Public WHEP base for the browser; unset with the built-in MediaMTX: the browser asks the player's own web port (`POST /api/v1/whep/<path>`), which passes it on to MediaMTX | restart |
| `MEDIAMTX_API_URL` | unset | API of a shared MediaMTX, to count listeners | restart |
| `MEDIAMTX_RTSP_PORT` | `8964` | RTSP port of the built-in MediaMTX (127.0.0.1 only) | restart |
| `MEDIAMTX_WHEP_PORT` | `8609` | WHEP port of the built-in MediaMTX (the built-in MediaMTX listens on `127.0.0.1` only; only the player itself talks to it, the browser does not need it and the port needs no opening or publishing) | restart |
| `MEDIAMTX_ICE_UDP_PORT` | `8209` | WebRTC ICE UDP port of the built-in MediaMTX. The monitor audio travels over it, so it must be reachable by the browser (container: publish it, for example a `hostPort`, see `deploy/k8s/audio-player.yaml`) and `NMOS_HOST_ADDRESS` must be an address the browser can reach. Only the offer goes through the web port; without this UDP path the monitor stays silent | restart |
| `MEDIAMTX_BIN` | `mediamtx` | Program of the built-in MediaMTX | restart |
| `MAX_PREVIEW_STREAMS` | `8` | Maximum number of simultaneous preview paths | restart |
| `RTPMIDI_ENABLED` | `false` | Listen for RTP-MIDI (AppleMIDI session protocol) as input for the Learn mappings, see «RTP-MIDI and OSC input» | restart |
| `RTPMIDI_PORT` | `5004` | RTP-MIDI control port (UDP); the data port is this port + 1 | restart |
| `OSC_ENABLED` | `false` | Listen for OSC messages (UDP) as input for the Learn mappings | restart |
| `OSC_PORT` | `8000` | OSC UDP port | restart |
| `CONTROL_INPUT_BIND` | `0.0.0.0` | IPv4 address the RTP-MIDI and OSC inputs listen on | restart |
| `PLAYER_CONFIG_FILE` | unset | JSON object with any of these settings; the environment wins over the file | restart |

## RTP-MIDI and OSC input

Besides Web MIDI and the keyboard, the Learn mappings (gear button, «Learn») can use **RTP-MIDI** and **OSC**. Both are off by default (`RTPMIDI_ENABLED`, `OSC_ENABLED`). The server receives them on UDP and passes each event to the open web pages over the WebSocket (message `control`); the page maps it with the mappings of its own browser, like a key. So the mappings stay in the browser and work **while a page is open**; nothing is stored on the server and nothing works without a page.

- **RTP-MIDI** (RFC 6295, AppleMIDI session protocol): the control port `RTPMIDI_PORT` (5004) and the data port next to it (5005). Add the player by address in the RTP-MIDI driver (macOS Audio MIDI Setup «Network», rtpMIDI on Windows, `rtpmidid` on Linux): host and control port, then connect. Bonjour announcement is not done. Note on and off, controllers and pitch bend are used; system exclusive, realtime messages and the recovery journal are ignored. In Learn it shows as «RTP-MIDI <name of the peer>».
- **OSC** 1.0 (messages and bundles): the address and the first numeric argument (`i`, `f`, `h`, `d`; `T` is 1, `F` is 0). A message without a number is a trigger. For a level the value is read as 0 to 1. A mapping learned from `/cue/1/go` matches exactly that address; in an imported mapping file `*` and `?` work as wildcards.
- **Security:** both inputs are unauthenticated control inputs, like a MIDI cable. Open the ports only on the control network (`CONTROL_INPUT_BIND`, pod network policy, firewall). At most 2000 events per second are passed on; broken packets are dropped.
- Not done: LED feedback to RTP-MIDI or OSC devices (feedback works for Web MIDI outputs only), headless mappings on the server.

## Routing matrix

What is on the channels of a multichannel file is set once, at the file: `GET`/`PUT /api/v1/channels?file=` (names and groups such as «Stereo mix» = channels 1-2, stereo), kept in a hidden sidecar next to it. `GET /api/v1/analysis/channels?file=` suggests it from the channel mask, the track names and the audio. In the web UI: library, **Channels** at the file (listen to single channels, name them, group them in a matrix); a file dragged into a player then gets one layer per group on the output of its kind. See `docs/api.md`.

A layer can route the channels of its file freely: `routing` lists cells «file channel → channel of an output» with a level in dB, across **all outputs of the player** (a 5.1 mix, a stereo backing and a mono output from one layer; a mono file on both sides; L C R put into L R C). It replaces `channels`, `pan` and `balance` of that layer and plays sample-aligned on every output. `POST /api/v1/routing/preset` returns cells for common cases. In the web UI, open the cue popup and use «Routing …» on a layer: a channel list (one row per file channel, several targets, level in dB) and a matrix view with presets. The API is described in `docs/api.md`.

## Own web page per player

Every player has its own page at `/player/<id>` that only operates that player: GO, Play, Pause, Stop, cue selection, a click in the position bar (it turns orange 5 s and red 2 s before the end of the track, as does the Cartwall tile), Monitor (cue list) or the pads and banks (cartwall). Keys: Space or Enter = GO, `P` pause or resume, `S` stop, arrow keys move the standby cue; on a cartwall the keys `1`–`0`, `q`–`p`, `a`–`l`, `z`–`m` press the pads of the open bank.

The position bar of this page shows the waveform of the cue's top layer with its range In to Out and its fades. A double-click switches the loop of the standby cue (Edit mode, player stopped, Read-only off); this is the only edit the page can do. On an own port (below) the bar has no waveform and no double-click, because that port lets no cue changes through.

**Read-only view.** The own page of a player (`/player/<id>`) has a small «Read-only» button: it makes one browser only watch while the app is in Show mode (nothing can be operated from it, the badge «READ-ONLY» says so). The main app is never affected. It is a convenience of the web page, kept in the browser, not a lock: the server API is unchanged.

In edit mode the **Web** button of a player switches the page off (it then answers 404), sets one password for it (no users; stored as a PBKDF2 hash in the show) and gives it an **own port** (from 1024, one player per port, for example 8201). An own port serves only that page and what it needs, so only that port has to be opened in the firewall. Ports below 1024 are not accepted; put a proxy in front for port 80. The password protects the page and the own port, **not** the open API on the main port: set `API_TOKEN` or keep the main port closed (`docs/api.md`).

## Cue behaviour

In the open cue of a cue-list player (edit mode) **After this cue** sets what follows: *Like the player* (the default: the next cue starts by itself when **Auto Continue** of the player is on, otherwise it waits for GO), *Stop* (a hold point: the next cue waits for GO, also with Auto Continue), *Auto-Continue* (the next cue starts together with this one) or *Auto-Follow* (the next cue starts when this one has ended), both with an optional wait in seconds. **Loop** repeats the cue until it is stopped, **Solo** stops the cues that run (50 ms fade) when this cue starts. **When stopped by hand: continue with the next cue** moves the standby to the next cue when this cue is stopped by hand (Stop, a console, the Fader Start closing; not Panic); the next cue does not start by itself. At the last cue the standby stays, or goes back to the top with Repeat. The two switches of the player header (and its menu) decide how a list runs: **Auto Continue** lets the cues follow each other by themselves, **Repeat list** only sends the standby back to the first cue when the last one is over (with both on the list runs endlessly). Symbols in the cue row show these settings. The list scrolls so that the running cue is in the second place and the next one stays in view; with little room the running cue is on top (not while a cue is open for editing); the position bar, the big clock and the Cartwall tile turn orange with 5 s left and red with 2 s left. Automatic starts are timed by a poll ten times a second (about 100 ms), not on the sample; a stop, a panic or a solo cancels cues that are waiting to start.

A cartwall pad can follow a mixer fader too (pad settings, *Advanced*, **Fader Start …**; NMOS IS-07 or TSL tally). Every time the fader opens the pad starts; with **On repeated press: Overlay** each opening (and each press) adds a new instance on top of the running ones, like applause (up to 16, then the oldest fades out). When the fader closes, only the instances the fader started fade out. See `docs/manual.md`.

## Stream player

A player of type **Stream** (`+ Player`, then «Stream») plays an internet stream from one URL to one output: web radio (Icecast, Shoutcast), HTTP streams in MP3, AAC, Ogg Vorbis, FLAC or PCM (WAV, `audio/L16`). It buffers before it starts (default 2 s, 0.5 to 10 s), converts to 48 kHz, and has Play, Stop, a level, Live mute and Monitor. When the connection drops, the player shows «stream missing» and the reason, plays out what is buffered, fades out quickly and reconnects by itself. There is no pause, position or seeking. Spotify and other services that need their own login are not supported. The player opens the URL from the server's own network position, also addresses inside your network; only people who may edit the show can set it, so keep the API closed or use `API_TOKEN`. Two level bars (left and right) on the card show that audio really arrives. See SPECIFICATION.md «Stream-Player» and `docs/api.md`.

## Real time and resources

- **User and file system.** The image runs as uid/gid 1000 with a read-only root file system. Writable: `STATE_DIR` (`/config`, also the configuration of the built-in MediaMTX), `LIBRARY_DIR` (`/data/library`, uploads), the MXL root and `/tmp`. The examples in `deploy/compose/` and `deploy/k8s/` set this up.
- **Real time (opt-in).** `PLAYER_RT_PRIORITY=1..49` puts the audio thread on SCHED_FIFO (never above 49; the kernel IRQ threads run at 50). The image carries `cap_sys_nice+p` as a file capability; the player raises `CAP_SYS_NICE` to effective before it starts the audio thread. Without the capability the thread stays on SCHED_OTHER, the log has one warning and `mxl_audio_player_realtime` is 0. Do not set `no-new-privileges` / `allowPrivilegeEscalation: false`: they disable file capabilities.
- **CPU.** The audio thread is pinned to a CPU from the process's own affinity mask (never a fixed number), preferably to a whole core (all SMT siblings in the mask). All other threads (analysis, meters, Opus encoding, MediaMTX child) are kept on the other CPUs of the mask. With one CPU in the mask nothing is pinned. Metrics: `mxl_audio_player_audio_cpu` (-1: not pinned) and `mxl_audio_player_cpu_pinned`. Use Kubernetes Guaranteed QoS with whole CPUs (even number, 4 preferred, at least 2); a CPU limit without it is throttled.
- **Renaming and deleting players on a platform.** The platform plans connections by the **label** of an NMOS sender (`<Player> <Kind> [n]`). Renaming a player changes the labels of its outputs, and deleting a player or an output removes its senders; planned connections then do not find them. The web UI says so in the rename and delete dialogs of a player with outputs. Do not rename or delete players with connected outputs without telling the platform operator.
- **Players and outputs from the platform (start of a production).** The platform plans the connections before a show exists, so it needs the NMOS senders in advance. `PLAYERS_JSON` (or `PLAYERS_FILE`) lists the players and the kinds of their outputs: `[{"id":"p1","name":"Player 1","kind":"cuelist","outputs":["5.1","stereo"]},{"id":"cw","name":"Cartwall","kind":"cartwall","outputs":["stereo"]}]`. `kind` is `cuelist` (default), `cartwall` or `stream`; an output kind is `mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4` or `<n>ch` and may be listed more than once (a stream player gets its output from the list too). When the player starts **with no stored show**, it makes the players and outputs. Keys, labels and NMOS ids are the same as when somebody makes them in the web UI: key `<player>/<kind>-<n>` (`5.1` becomes `5-1`, so `p1/5-1-1`, `p1/stereo-1`, `cw/stereo-1`), label `<name> <kind>` (`Player 1 5.1`, `Player 1 Stereo`; numbered when a kind repeats), sender id from `NMOS_SEED` and the key. The ids are the same on every start, also with an empty state directory. This is only the start: afterwards everything can be changed in the web UI and the API (rename, outputs and their kinds, options, more players, streams and cartwalls, remove players), and the NMOS senders follow. As soon as a show is stored, the list is ignored (a line in the log), so it does not bring back what somebody removed. To start again from the list, remove the stored show. Without the variable everything is as before. A wrong list stops the start with exit code 78 and the reason.
- **As-run log.** Off by default; turn it on with the «Log» button in the side bar or `PUT /api/v1/log/settings`. It writes one line per start, stop, end and panic of a cue or pad (who/what triggered it included) to `STATE_DIR/log/` (one file per day), keeps 30 days and at most 50 MB by default and stops with a warning instead of filling the disk (default: below 100 MB free). Download as CSV or JSON, delete and filter in the dialog or through `GET/DELETE /api/v1/log`. The log lives in the state folder only and is not part of «Save state» or the show export. A control surface can name itself with the request header `X-Source` (e.g. `console`).
- **Memory and the Show mode.** Switching to Show decodes all files of the cues and pads into RAM. The preload check first reports missing and unsupported files, then compares the decoded size (48 kHz, float32) with the container memory limit (cgroup v2 `memory.max`, cgroup v1 `memory.limit_in_bytes`, else `MemTotal`) minus `PRELOAD_RESERVE_MB` (default 512, in MiB; name and default are proposed, see IMPLEMENTATION_PLAN.md, open decision O1). If it does not fit, `PUT /api/v1/mode` answers `409` and the web UI shows a dialog with the numbers and the largest files. `GET /api/v1/preload` gives the same estimate at any time. Rule of thumb: one hour of stereo is about 1.4 GB. A cue-list player can turn on «Save memory» (⋮ menu, `PUT /api/v1/players/{id}/save-memory`): only a window of cues (default 3) is kept decoded, the next ones are decoded in the background, and the check counts only the window.
- **How much memory a pod needs.** Every file in a cue or pad is decoded into RAM, in Edit mode, too: seconds × 48000 × channels × 4 bytes. One minute is about 23 MB in stereo, 92 MB with 8 and 138 MB with 12 channels; 8 channels for 35 minutes are 3.2 GB. Add `PRELOAD_RESERVE_MB` and, for files that are not 48 kHz, once more the size of the largest one (for the conversion). A file that does not fit is refused with a message; the waveform, the tempo detection and the export need no more than a few megabytes. If the web UI shows errors 502 or 503 and the player comes back after a while, look for a restart: `kubectl describe pod` (`Last State: Terminated, Reason: OOMKilled`) and `kubectl logs --previous`.
- **Metrics.** `mxl_audio_player_preload_bytes`, `..._memory_limit_bytes`, `..._show_mode`, `..._player_state{player,state}`, `..._sender_enabled{output}`, `errors_total{cause="preload_refused"}`, `..._container_cpu_percent`, `..._container_memory_used_bytes`, `..._container_memory_limit_bytes`, `..._audio_load_percent` (system load, also shown in the side bar of the web UI). There is no `buffer_fill`: the audio thread has no queue to measure; `audio_late_blocks_total` is the underrun signal.

## Licence

MIT, see [LICENSE](LICENSE). Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
