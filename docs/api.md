# MXL Audio Player API

Everything the web UI can do runs through this open API. The web UI is a client like any other. It is meant for the audio mixer, bridges (for example a Fairlight panel, Stream Deck or Bitfocus Companion) and your own scripts.

- Base: `http://<host>:<WEB_PORT>/api/v1` (default port 8200)
- Machine readable: `GET /api/v1/openapi.json`
- Format: JSON. Errors come as `{"error":"…"}`. Success of a command: `{"ok":true}`
- Status codes: `400` invalid input, `401` token missing or wrong, `404` unknown ID, `409` wrong state (for example configuration in show mode), `503` audio engine not reachable

## Access and token

Reading (GET) is always open. If `API_TOKEN` is set, every change (POST, PUT, DELETE) needs the header `Authorization: Bearer <token>`. The token is compared in constant time. Every change may carry the optional header `X-Source: <name>` (letters, digits, `-`, `_`, at most 16 characters, e.g. `console`); the as-run log records it as the source of the action (default `api`).

```
curl -X POST -H "Authorization: Bearer $TOKEN" http://player:8200/api/v1/players/cl/go
```

## Modes

| Mode | Allowed |
|---|---|
| `edit` | everything |
| `show` | transport, pads, panic, live mute, start and stop timecode, gain and mute of a layer, monitor, downmix, preview, reading |

In show mode every configuration call returns `409` (outputs, cues, banks, panning, creating or deleting players, changing the library, loading a show, setting up timecode). Change the mode with `PUT /mode` and `{"mode":"edit"|"show"}`, read it with `GET /mode`.

Switching to show mode runs the preload check first and decodes every file of the cues and pads into RAM. If the check fails, the mode stays `edit` and `PUT /mode` answers `409`:

```json
{ "error": "not enough memory for the preload",
  "needed_bytes": 31680000, "to_load_bytes": 0, "loaded_bytes": 31680000, "other_bytes": 0,
  "available_bytes": 23683072, "limit_bytes": 8413474816, "reserve_bytes": 8388608000,
  "files": [ { "name": "bed.wav", "bytes": 23040000, "loaded": true } ],
  "files_total": 3, "missing": [], "unsupported": [] }
```

`error` is `files are missing or not supported` when `missing` or `unsupported` is not empty (these are reported before memory), else `not enough memory for the preload`. `files` lists the 10 largest files. `available_bytes` is the container memory limit minus the reserve (`PRELOAD_RESERVE_MB`); the show fits when `needed_bytes + other_bytes <= available_bytes`. With an unknown limit, `limit_bytes` and `available_bytes` are `null` and memory is not checked.

**Files that do not fit.** `PUT /players/{id}/cues`, `PUT /players/{id}/banks`, `PUT /show` and `POST /preview` decode files. A file that would go over the memory limit is refused with `409` and `{"error": "not enough memory for <file>: it needs <n> MB, other files use <n> MB, the limit is <n> MB"}`; nothing changes. In Edit mode `PRELOAD_RESERVE_MB` stays free, but at most a quarter of the limit.

`GET /preload` returns the same estimate for the current cues and pads, read-only, in edit and show mode: `{needed_bytes, to_load_bytes, loaded_bytes, other_bytes, available_bytes, limit_bytes, reserve_bytes, files (the 50 largest, with name, bytes, loaded), files_total, missing, unsupported, ok}`. `ok` is `true` when switching to show mode would be accepted.

## Reading the state

`GET /state` returns the whole state:

```json
{ "mode": "show",
  "outputs": [ { "key": "main", "label": "Main", "channels": 2 } ],
  "players": [ {
    "id": "cl", "name": "Cue-List", "kind": "cuelist",
    "cues": [ { "name": "Intro", "layers": [ … ] } ], "standby": 0,
    "banks": [], "state": "stopped",
    "active": [ { "voice": 7, "cue": 0, "pad": null, "state": "playing", "position": 96000, "length": 480000 } ],
    "timecode": { "value": "01:00:00:00", "running": true, … },
    "panning": "off", "group": 0, "live_mute": false } ] }
```

- `kind`: `cuelist` or `cartwall`
- `state`: `stopped`, `playing`, `paused`
- `position` and `length` are frames at 48 kHz (divide by 48000 for seconds)
- `active[].pad` is `[bank, index]` for cartwall pads, otherwise `null` (both from 0)
- Name of the standby cue: `players[i].cues[standby].name`

## WebSocket (feedback for LEDs, displays, bridges)

`ws://<host>:<port>/api/v1/ws`. Right after connecting the server sends the full state, then:

| `type` | When | Content |
|---|---|---|
| `state` | on every change (cues, mode, outputs, standby …) | the whole state like `GET /state`, replaces the previous one |
| `routing` | when the routing changes (about every 3 s at most) | `routing`: like `GET /routing` |
| `control` | when RTP-MIDI or OSC input arrives (only if `RTPMIDI_ENABLED` or `OSC_ENABLED`) | `source`: `rtpmidi` with `device`, `status`, `data1`, `data2` (note on and off, controller, pitch bend of a session), or `osc` with `device`, `address`, `value` (first numeric argument, `null` for a message without one); live input, not repeated and not part of the state. `state.control_inputs` is `{rtpmidi: port | null, osc: port | null}`; `state.version` is the version of the running player (e.g. `0.9.0`) |
| `tick` | 10 times per second | `players: [{id, state, active, timecode:{value,running}, live_mute, monitoring}]`, `meters: {outputKey: [dBFS per channel]}`, `monitor_listeners`, `sys` |

**System load (`sys` in `tick`).** `{cpu_pct, mem_used, mem_limit, audio_load_pct, late_blocks, preload_bytes, preload_limit}`, read once a second by a housekeeping task (never by the audio thread). `cpu_pct`: CPU of the whole container in percent of its limit (`cpu.max`, all CPUs without a limit) from the cgroup v2 file `cpu.stat`; without cgroup v2 `/proc/stat`. `mem_used`: `memory.current` minus `inactive_file` (the page cache that the kernel gives back), `mem_limit`: `memory.max`, the machine memory without a limit or without cgroup. `null` when the system offers nothing. `audio_load_pct`: the longest time the audio thread needed for one block in the last second, in percent of the block length (100 = a block takes as long as it lasts). `late_blocks`: xruns since the start. `preload_bytes` / `preload_limit`: decoded audio held in RAM for the cues and its limit (`null` = unlimited). The same values are in `/metrics` as `mxl_audio_player_container_cpu_percent`, `..._container_memory_used_bytes`, `..._container_memory_limit_bytes` and `..._audio_load_percent` (the first three only when readable); existing metric names are unchanged.

Recommendations for clients:
- Derive the state only from these messages, not from your own command ("server-driven").
- Reconnect with backoff when the connection drops. If nothing arrives for 3 seconds the connection is dead (the tick always runs).
- After every reconnect the first `state` message is the new truth.
- Anything the client sends over the socket is ignored; commands go through REST.

## Transport

All `POST /players/{id}/…`, without a body unless noted. They work in edit and show mode.

| Path | Effect |
|---|---|
| `go` | cue list: start the standby cue and move on to the next one |
| `play` | start the current cue |
| `pause`, `resume` | pause, continue |
| `stop` | stop (short fade, no click) |
| `next`, `prev` | move the standby cue |
| `select` | `{"cue":n}` choose the standby cue (from 0) |
| `seek` | `{"position":frames}` |
| `POST /players/{id}/cues/{index}/stop` | stop only this cue (short fade); the other running cues play on. A cue with `stop_advance` moves the standby on. Allowed in show mode and on own ports |
| `PUT /players/{id}/cue-point` | `{"cue"?:index,"position":frames\|null}`: where Play starts the cue (default: the standby cue) and where Stop returns to; `null` clears it. Shown as `cue_point:{cue,position}` in the state. Allowed in show mode and on own ports |
| `pads/{bank}/{index}/press` | press a cartwall pad (bank and index from 0, index = position in the grid, row by row) |
| `pads/{bank}/{index}/release` | release the pad (needed for gate and hold pads) |
| `timecode/start`, `timecode/stop` | start the player's timecode (optional `{"from":"HH:MM:SS:FF"}`) or stop it |

More calls, not tied to a transport:
- `POST /panic`: stop everything and empty the outputs (also in show mode)
- `PUT /players/{id}/live-mute` with `{"on":true|false}`: live mute. The player stays audible in the monitor and is off again after a restart.

## Configuration (edit mode only)

| Call | Purpose |
|---|---|
| `GET /routing` | receivers connected to our senders, read from the registry's Query API: `{available, ok, error?, outputs:{outputKey:[{id,label}]}}`. `available` is false without `NMOS_REGISTRY_ADDRESS` or `NMOS_QUERY_ADDRESS`; `ok` is false when the last poll (every 3 s) failed |
| `GET`/`PUT /outputs` | outputs `{outputs:[{key,label,channels,player,kind,ltc?}]}`; every output belongs to one `player` and has a `kind` (`mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4`, `ltc` with the generator in `ltc`, or `<n>ch`). PUT is "Apply" with the complete list: an entry without `key` is new (the server makes `<player>/<kind>-<n>`), `channels` and `label` are set by the server (`<player name> <kind> [n]`); it creates or removes NMOS senders and flows. 400 without a player or with an unknown kind, 409 when a player uses the output of another one. Renaming a player renames its outputs, deleting it removes them (nothing may play) |
| `GET /players`, `POST /players` | create a player `{id,name,kind}` |
| `PUT`/`DELETE /players/{id}` | rename, delete |
| `PUT /players/{id}/cues` | replace the cue list `{cues:[{name,layers:[{file,output,gain,mute,in_frame,out_frame,channels,pan,env,…}],after,after_wait_ms,looping,solo}]}`; `after` is `player` (default: follows `auto_continue` of the player: off, the next cue waits for Go; on, it starts when this one has ended; shows and clients of older versions that send `stop` are read as `player`), `hold` (a hold point: the next cue waits for Go, also with Auto Continue), `continue` (the next cue starts with this one) or `follow` (the next starts when this one has ended), `after_wait_ms` the wait (0 to 600000), `looping` plays until stopped (not with `follow`), `start_quant` (`immediate` default, `beat`, `bar` or `marker`) starts the cue, while another cue of the player plays, on the next beat or bar of the beat grid of that cue's first layer file (`PUT /grid`) or on the next marker of that file: sample-accurate, inside the audio block. It starts at once when no cue plays, the running cue loops or is paused, the file has no grid or marker, or the place is behind the end of the running cue or more than 30 s away (Cue-list players, not for live music), `handover` (`ends` default, `keeps`) and `handover_fade` (`micro` default 2 ms, `hard`, `short` 20 ms, `cue` the longest fade-out of the running cue) say what happens to the running cue at that place: it ends on the same frame the new cue starts (an ended-by-hand-over cue does not start its own follower); both are only written when not default, `stop_advance` (default false) moves the standby to the next cue when the cue is stopped by hand (not by Panic, not when it ends by itself; the last cue stays, with Repeat the standby goes to the first), `solo` stops the other running cues with a 50 ms fade when this one starts |
| `PUT /players/{id}/banks` | replace the cartwall banks `{banks:[{name,rows,cols,pads:[{index,label,color,cue,mode,retrigger,group,fade_in_ms,fade_out_ms}]}]}`; `mode`: `oneshot`, `loop`, `gate`, `toggle`; `retrigger`: `restart`, `stop`, `ignore`, `overlay` (every press starts a new instance on top of the running ones, up to 16, then the oldest fades out; a toggle pad still toggles); a pad may carry `fader` (see Fader Start) |
| `POST /players/{id}/import-zip` | import a ZIP as cues (raw body, edit mode, player stopped, cue-list player with at least one output). Query: `name` (the ZIP file name; the files go to the library folder of that name), `mode` `append` (default) or `replace`, `append_unlisted` (`true`: audio files that `audio-files.csv` does not name are appended in natural order). `audio-files.csv` has the columns `Number,Type,Name,File Target` (found by the header; `;` as separator and a BOM are fine): one cue per row with a file, named by `Name`; rows without a file target are counted in `ignored_rows`, rows whose `Type` is not `audio` in `skipped_types`; the target is matched by path, without regard to case, by the end of the path or by file name. Without the list every audio file is a cue in natural order. Answer `{ok,folder,cues_added,replaced,files_extracted,files_reused,missing:[targets],ignored_rows,skipped_types,unlisted,unlisted_appended,failed:[…]}`. 400 for a bad ZIP (also for a path that leaves the folder, more than 10 000 entries, files above the size limits), 409 in show mode or while the player plays. Not available on own player ports |
| `PUT /players/{id}/cues/{cue}/layers/{layer}` | level and mute of a layer `{gain,mute}`, also in show mode; a running voice follows in a 15 ms ramp (no click) |
| `PUT /players/{id}/save-memory` | «Save memory» of a cue-list player `{on, window?}` (edit mode; window 1 to 64, default 3). In show mode only the standby cue and the ones after it (`window` cues in all, wrapping with Repeat), the running cues and the one after each, and cues that wait to start by themselves stay decoded; the next cues are decoded in the background, those behind the window are let go. The preload check and `GET /preload` count only the window (other files must exist). `POST /players/{id}/go` and `/play` answer `{voice, state}`: `state` is `started`, or `loading` when the cue is not in memory yet (`voice` is null; it starts as soon as it is ready). The state has `save_memory`, `memory_window`, `loading` (cue index or null) and `load_error` (a file could not be decoded; the cue did not start). Show file: `save_memory` and `memory_window` (omitted when off / 3) |
| `GET /log?from&to&player&limit&format&download` | as-run log: events of the local days `from` to `to` (`YYYY-MM-DD`, ISO UTC time or unix seconds), optionally of one player, as JSON `{events, truncated}` (oldest first) or `format=csv` (`download=true` sends it as a file). Event: `t` (UTC), `local`, `ms`, `tc`, `player`, `player_name`, `cue`, `cue_name`, `files`, `event` (`start`, `stop`, `end`, `panic`), `source` |
| `DELETE /log` | delete all days of the log (edit mode) |
| `GET /log/settings`, `PUT /log/settings` | `{enabled, retention_days, max_mb, min_free_mb, show_only}` (defaults off, 30, 50, 100, true; 0 days = until the size limit, 0 free = no check; `show_only`: write only while the program is in Show mode, a missing field in an older `log-settings.json` counts as true); PUT needs edit mode and writes `STATE_DIR/log-settings.json` |
| `GET /log/status` | `{enabled, files, entries, bytes, oldest, newest, free_bytes, paused}`; `paused` says why writing stopped (size limit, low disk, write error) |
| `GET /log/events` | the last 200 warnings and errors of the program (memory only) |
| `PUT /players/{id}/panning` | `{mode:"off"|"static"|"timed"}`; the keys are in `layer.pan` (`frame, azimuth_deg, elevation_deg, spread_pct, divergence_pct, lfe_db, lfe_only`) |
| `PUT`/`DELETE /players/{id}/timecode` | LTC generator `{generator,output,fps,start,mode,on_panic,delay_ms}`; `delay_ms` (0–600000, only with `mode` follow) lets the LTC run that long behind the cue (see below for the Main LTC): it starts at the start value minus the delay and reaches the start value after the delay |
| `GET`/`PUT /show` | get or load the whole show (outputs, players, cues, banks); the files must be in the library |
| `GET /config/export` | the whole configuration as one JSON document: `{format:"mxl-audio-player-config", version:1, settings, outputs, players, files:[{name,size,sha256}]}`; no audio, no secrets; edit mode only |
| `POST /config/import` | restore such a document (the old bare show works too). 409 with `{missing:[…], mismatch:[{name,expected,found}]}` and no change when the library does not match; `?ignore_checksum=1` accepts changed files |
| `GET /config/package` | ZIP with `config.json` and `audio/<name>` for every used file (unchanged), streamed |
| `POST /config/package` | import a ZIP (raw body). Files already in the library with the same SHA-256 are skipped. A file with the same name and other content gives 409 `{conflicts:[…]}`, or with `?on_conflict=rename` it is stored under a free name (`a-2.wav`) and the references are rewritten |

## Players and outputs from the platform

With `PLAYERS_JSON` or `PLAYERS_FILE` (see the README) a player that starts with no stored show makes these players and outputs. This is the start of a production only: there is no lock and nothing in the state marks them. Everything can be changed, added and removed with the calls above, and the NMOS senders follow.

## Library

- `GET /library`: `{files:[{name,channels,sample_rate,frames,duration,size,playable,converted,tracks,layout}]}`; `tracks` holds the iXML track names of multichannel files, `layout` the channel layout (see `/channels`) or `null`
- `PUT /library/{name}`: upload, the body is the raw file, edit mode only. The file is written to the hidden `.uploads` directory and moves into the library only after it was analysed. Chunks: send `Content-Range: bytes <first>-<last>/<total>`; every chunk but the last answers `202 {received,total}`, the last one `200`. A chunk that does not follow the data received gives `409` with the header `Content-Range: bytes */<received>` and `{received}`, so the client can resume
- `GET /uploads/{name}`: `{received}`, how many bytes of an unfinished upload the server holds (0 when none)
- `DELETE /library/{name}`
- `GET /markers?file=…`, `PUT /markers?file=…` `{markers:[{position, name?}]}`: the markers of a library file (frames at 48 kHz; at most 64, name at most 40 characters, positions inside the file, none twice; sorted by the server). `PUT` needs Edit mode. Kept in a hidden sidecar `.<file>.markers.json` next to the file; made for the frame count of the file, so a replaced file of another length shows none. Deleting the file deletes the sidecar. `GET` and `PUT` also return the `grid` of the file (or `null`, see below); saving markers keeps it.
- `PUT /grid?file=…` `{grid:{bpm, first_beat, beats_per_bar} | null}`: the beat grid of a library file (steady recorded music only): `bpm` 20 to 400, `first_beat` in frames at 48 kHz inside the file, `beats_per_bar` 1 to 16; `null` removes it. Edit mode. Stored in the same sidecar as the markers (an optional field, older sidecars still load); the markers stay. The editor draws and snaps to it, and a cue with `start_quant` uses it.
- `GET /channels?file=…`: what is on the channels of a library file: `{file, channels, frames, mask, layout, suggestion}`. `layout` is `{names:[…], groups:[{name, channels, kind}]}` or `null` when nobody has set one: `names` has one entry per channel (may be empty), `channels` of a group counts **from 1** in the order of the output, `kind` is `mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4` or `<n>ch` (the kind of output, not its name, so it fits every player). `mask` is the speaker mask of an extensible WAV file or `null`. `suggestion` has the same shape and comes from the header only (mask, number of channels, track names), so it is quick for a file of any size.
- `PUT /channels?file=…` `{layout:{names, groups} | null}`: set or remove it. Edit mode. At most 32 groups, names at most 40 characters, a group has as many channels as its kind; a channel may be in several groups. Kept in the same sidecar as the markers (an optional field, older sidecars still load); markers and beat grid stay, a replaced file of another length or with another number of channels has none. The answer is that of `GET`.
- `GET /analysis/channels?file=…`: looks at all channels in one pass: the fields of `GET /channels` plus `envelopes` (per channel min and max for 600 buckets), `levels` (per channel `{peak_db, rms_db, silent, same_as}`; silent = peak below −60 dBFS; `same_as` = the first channel, from 1, with the same audio), `correlation` (channel n with channel n+1, −1 to 1) and a `suggestion` made from the audio: silent channels are in no group, of equal channels only the first one is, neighbours with a correlation of 0.4 or more become a stereo pair, and a surround mix is dropped when its LFE holds more than bass. A file with two channels gets «stereo» unless one channel is silent (the other is `mono`), both are the same (one `mono`, the first) or they are unrelated (correlation under 0.15) and 4 dB or more apart in level (two `mono` groups). Layout, scan and listening work for stereo files like for any other file. Read from the disk block by block, the file is not loaded; the last 16 results are remembered until the file changes. Saves nothing.
- `POST /analysis/bpm?file=…`: an estimate of the tempo and a beat place: `{file, candidates:[{bpm, score}] (best first, at most three, at least 3 % apart; score 1.0 for the best), first_beat (frames, 0 up to one beat, or null)}`. Analyses the first 150 s (onset autocorrelation); empty `candidates` when there is no steady beat. Only an estimate for steady recorded music, saves nothing; confirm it with `PUT /grid`.
- `POST /export` `{file, in_frame?, out_frame?, fade_in_ms?, fade_out_ms?, curve?, channels?, env?, gain?, format: "pcm24"|"f32", target: "download"|"library", name?, overwrite?}`: renders one layer as the editor shows it (range, fades, level envelope `env`, level `gain`, `channels`) to a WAV file, 48 kHz, no routing and no pan. `download` answers with the file (`audio/wav`, attachment); `library` stores `<name>.wav` in the library (Edit mode; `name` is a relative path, default `<file>-edit`; `409` if it exists unless `overwrite` is true, and never over a file that cues use) and answers `{ok, name}`. The original is not changed. Runs off the audio thread; `400` for a bad range, channels, name or fades, and for a result over 4 GiB (RF64 is not written).
- `GET /analysis?file=…&from=&to=&buckets=&channel=&stats=1`: waveform envelope (`channel`, 0-based: only that channel of the file, otherwise all together) (min and max per bucket, default 1000, at most 20000) and, with `stats=1`, peak and loudness (LUFS). A file that no cue holds in memory is read from the disk block by block and is not loaded; whole-file passes run one at a time, peak and loudness are remembered until the file changes

## Preview and monitor (WebRTC)

Preview (PFL) and monitor deliver audio to the browser through WHEP. Both need their own session ID, chosen by the client (random, per browser; the PFL and monitor IDs must differ).

- `GET /preview`, `POST /preview` `{session,file,in_frame?,out_frame?,gain?,fade_in_ms?,fade_out_ms?,curve?,env?,loop?,channel?,channels?,offset?}` (`channels`: listen to the sum of these channels of the file, counted from 0, mono on both ears, instead of the downmix; several add up as power; `PUT /preview/{session}/channels` `{channels:[…] | null}` changes them while it plays; `env`: the level curve of the layer, `{frame,db}` points in frames into the range, followed by the preview; `loop`: `{from,to}` in frames of the file, inside the range: this part is played in a circle, sample-exact, with a 2 ms crossfade where the jump would click), `GET`/`DELETE /preview/{session}` (the status has `state`, `position` (frames into the range), `frame` (the same place in the file), `length`, `paused`, `error` and `peak`, the highest sample since the last poll, linear 0 to 1), `POST /preview/{session}/keepalive|pause|resume|seek`, `PUT /preview/{session}/gain` `{gain}` (linear 0 to 16: changes the level of the running preview, ramped within 10 ms), `PUT /preview/{session}/range` `{in_frame?,out_frame?,fade_in_ms?,fade_out_ms?,curve?,env?,loop?}` (replaces all of these on the running preview, a missing field is its default: it plays on from the same place of the file; with `loop` it stays in that part, without it plays to the end of the range)
- `POST /whep/{stream path}` with the SDP offer (`application/sdp`): passed to the built-in MediaMTX, the answer comes back (`404` while the stream is not there yet, `503` while MediaMTX is not up; `404` with a shared MediaMTX, see `PREVIEW_WHEP_URL`). On an own port it is allowed, too.
- `GET /monitor`, `PUT /monitor/{session}` `{all?:bool, players?:[id], outputs?:[key]}` (`outputs`: the stereo downmix of those outputs as they go out, several add up with a soft limiter; an unknown key is `400`; `GET /monitor` also lists `outputs: {key: listeners}`), `DELETE /monitor/{session}`; keepalive through `/preview/{session}/keepalive`
- Downmix for the monitor: `GET`/`PUT`/`DELETE /downmix`, same format as in the audio mixer (a preset with one matrix per format pair, `gains_db[output][input]`, `"-inf"` is off). `GET /downmix/reference` returns the reference preset (ITU-R BS.775) whatever is stored. A gain is a number up to +24 dB or `"-inf"`; anything else (`"inf"`, text, +24.5, wrong matrix size) is `400`. The monitor uses the stored matrices to stereo

## Own web page per player

`GET /player/{id}` is the web UI for that one player (see SPECIFICATION.md). Setting it up (edit mode only):

`PUT /players/{id}/web` with any of `{"enabled": true|false, "port": 8201 | null, "password": "text" | null}`. Absent keeps a value, `null` removes the port or the password. The state shows `web: {enabled, port, password_set, port_error?}`, never the hash. Ports must be 1024 or higher and unique per player. The password hash never leaves the server: `GET /show`, the configuration export and the package do not contain it (only the show file in the state directory does), and loading a show keeps the hash of the player with the same id. The login cookie is an HMAC with a secret that exists only in the running process, so it cannot be made from anything the API shows, and a restart logs everyone out.

The WebSocket accepts `?page=<id>`; the connection then counts as an open page of that player (`viewers` per player in the `tick` message). Own ports count their pages themselves.

`POST /player/{id}/login` `{"password"}` sets the login cookie (`204`, `401` when wrong). On an own port the same is `POST /login`, and the page is `GET /`. An own port answers `404` to everything except the page, the login, `GET /api/v1/state` and `/ws` (only that player), `GET /api/v1/library`, `GET /api/v1/monitor`, `PUT`/`DELETE /api/v1/monitor/{session}`, `POST /api/v1/preview/{session}/keepalive`, and the transport calls `go play pause resume stop seek select next prev`, `pads/{bank}/{index}/press|release` and `PUT live-mute` of that player.

## Control surface (Fairlight console)

A player is offered to a control surface with `PUT /players/{id}/panel` `{"enabled":true,"label":"Band","order":1}` (edit mode; `label` up to 24 characters, empty = player name; `order` = position, empty = after the numbered ones; `surfaces` = names of the consoles that see the player, up to 8 names of up to 24 letters, digits, spaces, `_` or `-`, empty = every console). The state shows `panel: {enabled,label,order?}` per player.

- Several consoles: a console passes its name, `GET /panel/players?surface=Fairlight 1` and `GET /panel/players/{id}/cues?surface=Fairlight 1` (names are not case-sensitive). It then sees the players that list its name and those without any name; another player answers `404`. Without `surface` all offered players are listed. The name only filters what the console is shown; it is not a login, the transport calls stay open to everyone who may use the API (with `API_TOKEN` set, changes need the token).
- `GET /panel/players` → `{"players":[{id,name,label,kind,state,standby,repeat,cue_count,running}]}` in console order, only enabled players.
- `GET /panel/players/{id}/cues` → `{id,label,kind,state,standby,cues:[{index,name,state,looping,position,length}],pads:[{bank,index,label,color,state,position,length}]}`; `state` is `idle`, `standby` (the next Go starts it), `playing` or `paused`; `position`/`length` in frames at 48 kHz, 0 while idle. Cue-list players fill `cues`, cartwalls `pads`. `404` when the player is not offered.

Operate the players with the normal transport calls. A complete briefing for implementers is in `panel-api.md`.


## Fader Start (NMOS IS-07 or TSL tally)

A cue-list player can follow a mixer fader. It connects, as a WebSocket client, to an NMOS IS-07 (Event & Tally) sender and subscribes to one event source (a boolean such as «fader open», or a number such as a level).

`PUT /players/{id}/fader-start` (edit mode) with `{"enabled":true,"url":"ws://192.0.2.10:3002/x-nmos/events/v1.0/","source_id":"<uuid>","on_open":"start","on_close":"stop","threshold":0}`:
- `on_open`: `start` (continue when paused, else play the standby cue, the standby stays), `go` (continue when paused, else Go), `none`.
- `on_close`: `stop`, `pause` or `none`.
- `threshold`: number events count as open above this value (boolean events ignore it).
- `url` must start with `ws://` (`wss://` is not supported) and is opened from the server's network position, like the stream URL. Only people who may edit the show can set it.

The value that is there right after a connect, and every `reboot` message, is only the starting point: nothing starts or stops by itself at that moment. After that, every change acts. A fader that opens while the player plays, or closes while it is stopped, does nothing. The player sends the subscription and health commands of IS-07 and reconnects with a growing pause (1 to 10 s) when the connection drops.

`GET /fader-start` lists the players and pads with Fader Start switched on: `{"players":[{"player","config","status":{"connected","open","error"}}],"pads":[{"player","bank","index","config","status"}]}`. The setting is also in the state (`fader`) and in the show.

### Fader Start of a cartwall pad

`PUT /players/{id}/pads/{bank}/{index}/fader-start` (edit mode) takes the same source fields (`source`, `url`, `source_id`, `threshold`, `tsl_*`) with `on_open`: `start` (default) or `none`, and `on_close`: `fade` (default: the pad's fade-out time), `stop` (a 5 ms fade) or `none` (keep playing). The setting is also part of the pad in `PUT /players/{id}/banks` (`fader`) and in the show (additive, optional).

Every time the fader opens, the pad starts. With `retrigger: overlay` each opening adds a new instance on top of the running ones (applause); with `restart` the run starts again, with `ignore` a running pad is left alone, and a fader that opens never toggles or stops a pad. When the fader closes, only the instances **the fader started** are ended; an instance you started by hand plays on. A pad plays at most 16 instances at once; then the oldest fades out. The voices are summed in float without a limiter, so many overlays get louder: leave headroom in the mixer. Pads and players with the same source share one connection (IS-07: same address, source id and threshold; TSL: same port, screen, index, lamp and colour); each keeps its own `on_open`/`on_close`. Starts and stops from a fader are logged with the trigger `fader`.

### Source TSL UMD tally

If the mixer sends TSL UMD tally (3.1 or 5.0) instead of IS-07, set `"source":"tsl"`. The player then listens, on one port for UDP and TCP, and the mixer is set up to send to the player's address and that port. Several players may use the same port.

`{"enabled":true,"source":"tsl","tsl_port":20000,"tsl_screen":0,"tsl_index":3,"tsl_lamp":1,"tsl_colour":"any","on_open":"start","on_close":"stop"}`
- `tsl_port`: port to listen on, 1 to 65535 (below 1024 needs rights).
- `tsl_index`: the display. 3.1: the address 0 to 126. 5.0: the display index 0 to 65534 (`0xFFFF` in a packet means every display). `tsl_screen`: 5.0 screen 0 to 65534, ignored for 3.1.
- `tsl_lamp`: the lamp that means «open»: `0` any lamp, `1` to `4`. 3.1: tally 1 to 4. 5.0: 1 right hand, 2 left hand, 3 text, 4 not used.
- `tsl_colour` (5.0): `any` (every colour but off), `red`, `green` or `amber`. 3.1 has no colours: a lamp that is on counts.
- `url`, `source_id` and `threshold` are not used. `on_open` and `on_close` work as above.

Transports: UDP (one packet per datagram) and TCP (3.1: packets one after the other; 5.0: framed with `0xFE 0x02`, a `0xFE` inside is doubled). 5.0 numbers are little-endian. The text of the displays is ignored. The first state of the display that arrives after the setting is saved is only the starting point (like the first IS-07 value), so a mixer that sends only on change starts to act from its second message. In the status, `connected` means «listening»; a port that is taken shows as `error`.

Not done: the player does not register as an IS-07 receiver in the IS-04 registry and has no IS-05 connection for it; address and source id are set by hand (what the NMOS library would need for that: `is07-receiver-request.md`).

## Stream player

**The player fetches the URL it is given from the server's own network position**, also addresses inside your network (`http://10.…`, a metadata service, an internal web page). It only plays what decodes as audio and shows nothing else, but it does open the connection. Only people who may edit the show can set a URL (edit mode; with `API_TOKEN` set only with the token). Keep the API closed to people you do not trust, and run the container in a network that only reaches what it needs.

`POST /players` `{"id","name","kind":"stream"}` creates one. `PUT /players/{id}/stream` (edit mode, not while it plays) with any of `{"url": "https://…", "output": "key", "gain": 1.0, "buffer_ms": 2000}`; the URL must be `http://` or `https://`, `buffer_ms` 500 to 10000, `gain` 0 to 4. `POST /players/{id}/go` (or `play`) starts it, `POST /players/{id}/stop` stops it; `pause`, `resume` and `seek` answer `409`. `PUT /players/{id}/stream/level` `{"gain"}` also works while it plays and in show mode (and on the own page of the player).

The state has `stream: {url, output, gain, buffer_ms, phase, error, format, fill_ms, underruns, peak_db}` (`peak_db`: `[left, right]` level of the playing audio in dBFS, -120 for silence; `phase`: `idle`, `connecting`, `buffering`, `playing`, `missing`; `error` reads `stream missing: <reason>`), and the `tick` message carries it too, for displays and bridges.

## Widgets

`GET /widgets` (list, parameters as JSON Schema) and `GET /widget/{id}?…` (a page to embed in an `<iframe>`), see the widgets section of SPECIFICATION.md. Outside of `/api/v1`.

## Other endpoints (outside `/api/v1`)

- `GET /livez`: `200`, or `503` when the audio thread has produced no block for 3 s (the process is alive but silent). `GET /readyz`: health
- `GET /metrics`: Prometheus
- `GET /manual?lang=en|de`: the manual as one HTML page (built into the binary, read-only, no login, also in Show mode; contents sidebar, client-side full-text search, print layout: use *Print → Save as PDF* in the browser, the build makes no PDF). `GET /manual.md?lang=en|de`: the same as raw Markdown. `GET /manual/img/{screenshots|icons}/{file}`: the pictures of the manual. `lang` defaults to `en`.
- NMOS: IS-04/IS-05 on `NMOS_PORT`

## Example for a bridge

```js
// keep the state
const ws = new WebSocket('ws://player:8200/api/v1/ws')
let state
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data)
  if (m.type === 'state') state = m.state
  else if (m.type === 'tick' && state) for (const t of m.players) Object.assign(state.players.find(p => p.id === t.id), t)
  // Play LED = state.players[i].state === 'playing'
}
// Play key -> command
fetch('http://player:8200/api/v1/players/cl/play', { method: 'POST', headers: { Authorization: 'Bearer ' + token } })
```

## Stability

Paths, field names and state values on this page are stable from v1.0.0. New fields may be added; clients should ignore unknown fields.

**LTC start per cue and tile.** A cue (`PUT /players/{id}/cues`) and the cue of a tile (`PUT /players/{id}/banks`) can have `tc_start`: `"HH:MM:SS:FF"`. When the player's timecode is in `follow` mode, the timecode starts at this label when that cue or tile plays; without `tc_start` it starts at the `start` of the player's timecode. The delay (`delay_ms`) applies on top. A label that does not fit the frame rate of the timecode is refused (`400`); changing the frame rate with such labels set is refused too. Follow mode now also works for cartwall players: the tile that starts last drives the timecode (like several players on the Main LTC).

The state of a cue-list player with follow timecode has `timecode.duplicate_starts`: groups of cue numbers (from 0) that start the timecode at the same value, for example `[[0,2]]`. It is only a warning; nothing is blocked. A group counts only when at least one of its cues has its own `tc_start` (cues without one all share the start of the player).

**LTC mute.** `PUT /ltc-mute` with `{"on":true}` silences the Main LTC output; the generator and the timecode shown keep running. Allowed in show mode; `409` without a Main LTC. The state has `ltc_mute`.

**Main LTC.** `PUT /outputs` accepts one entry without `player`: `{"key":"main/ltc","kind":"ltc","ltc":<generator>}` (name «Main LTC»). A player uses it with `PUT /players/{id}/timecode` and `"output":"main/ltc"`, `"generator"` = the `ltc` of that output. All players on it share the generator, need the same `fps`, and the player that started last drives it.

**Order of the players.** `PUT /players/order` with `{"ids":["a","b",…]}` (edit mode): every player exactly once. Display order only; it is stored in the show and used by `GET /players`, the state, the WebSocket and the control surface list (`panel.order` still wins there).

**Repeat list.** `PUT /players/{id}/repeat` with `{"on":true|false}` (edit mode, cue-list players): when the last cue is over (it ends on its own, or Go was pressed on it) the standby goes back to the first cue. Nothing starts by itself; with Auto Continue on, the first cue follows the last one (endless run). The state and the show carry `repeat`.

**Auto Continue.** `PUT /players/{id}/auto-continue` with `{"on":true|false}` (edit mode, cue-list players): every cue set to `player` that ends on its own (not looping, not stopped by hand) is followed by the next one, after its `after_wait_ms`; a cue set to `hold` stops the run. The state and the show carry `auto_continue` (default false, omitted from the show when false).

**One copy of a cue.** `POST /players/{id}/play`, `go` and every other start of a cue that already runs fade the running copy out (the normal stop fade, without the effects of a stop by hand such as `stop_advance`) and start it anew; there is never a second copy on top.

**Layer name.** A layer can carry `name` (at most 40 characters, only for the display): the UI sets the group of the file's channel layout it was made from. Absent when empty.

**Start delay.** A layer can carry `offset_ms` (0 to 3600000): it starts that long after the start of the cue, with silence in front of it. The cue is longer by that time (fades, the level curve and panning count from the start of the layer).

**Level curve.** A layer can carry `env: [{"frame":<frames in the played range>,"db":<-100..12>}]` (at most 64 points, strictly in time order, none behind the end of the range). The level moves in a straight line in dB between two points and keeps the first and last value outside them; `-100` is silence. It acts on top of `gain` and the fades. Empty or missing: no curve.

**Pan curve.** A layer on a stereo output can carry `balance: [{"frame":<frames in the played range>,"pos":<-1..1>}]` (−1 = left, 0 = centre, 1 = right; at most 64 points, strictly in time order, none behind the end of the range). Between two points the position moves in a straight line. A mono layer is panned with constant power, a stereo layer gets a balance (the louder side stays untouched). Not allowed together with the surround `pan` of the same layer, and only for mono or stereo layers on an output with exactly two channels. Empty or missing: no curve.

**Routing matrix.** A layer can carry `routing: [{"file_ch":<from 0>,"output":"<key>","out_ch":<from 0>,"gain_db":<-120..24>}]`: sparse cells «channel of the file → channel of an output of the player» (`gain_db` is in dB, 0 when left out; −120 means off). The columns are all audio outputs of the player, so one layer can feed several outputs, e.g. a 5.1 mix, a stereo backing and a mono output at once. The layer's `output` stays required (use one of the routed outputs); it only names the main output. Missing or `null`: the layer plays as before. At most 4096 cells, no cell twice, no timecode (LTC) output, every output must belong to the player, `out_ch` must exist on its output and `file_ch` in the file (checked again when the cue starts, as for `channels`). Not allowed together with `channels`, `pan` or `balance` of the same layer, and an empty list is refused. A layer whose cells are all off stays silent but keeps its length. All outputs of one layer start in the same render block (sample-aligned), count as one cue in `active`, and the layer fader (`PUT …/layers/…`), meters, monitor, PFL and Panic act on all of them. The show file stays at version 1; `routing` is an optional field that older shows do not have.

`POST /routing/preset` with `{"preset":"one_to_one|itu_5_1|film_5_1|mono_to_stereo|stereo_to_mono","file_channels":<n>,"output":"<key>"}` returns `{"preset","routing":[…]}` with the cells for that output, ready to put into a layer (`400` if the preset does not fit the file or the output). `film_5_1` maps a file in the order L C R Ls Rs LFE onto an output in the order L R C LFE Ls Rs; `mono_to_stereo` and `stereo_to_mono` use −3 dB per channel.

