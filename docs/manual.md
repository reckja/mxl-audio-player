# Manual

Guide to aPlay (MXL Audio Player). Every symbol has a tooltip. Icons: [Lucide](https://lucide.dev) (ISC, see `THIRD_PARTY_NOTICES.md`). German: [manual.de.md](manual.de.md).

## Quick start

1. **+** (Player) creates a cue-list player, a cartwall or a stream player.
2. **Library** (books): upload WAV, FLAC, MP3, AAC/M4A or OGG and drag files onto cues and pads.
3. ⋮ → **Outputs**: add the outputs the player plays to (each is an NMOS sender). The audio mixer mixes.
4. Build cues and pads in **Edit** mode.
5. Switch to **Show**: structure locked, files in RAM. **GO** starts the standby cue. **PANIC**: tap twice.

## Header

From 901 px width the header is a bar on the left (the round arrow under the name shows the button names); narrow screens use the menu button.

| Symbol | What it does |
| --- | --- |
| **Edit / Show** | Edit: set up. Show: structure locked, files in RAM, safe for the performance |
| **PANIC** | Tap twice: stops everything with a short fade |
| <img src="icons/monitor.svg" width="22" height="22" alt=""> Headphones | Monitor: listen in this browser to everything the players play live; the slider next to it sets this browser's volume only |
| CPU, RAM, Audio | Container CPU, memory and audio-thread load (side bar only). Amber from 70 %, red from 90 %; the tooltip has the numbers, late blocks and RAM held for cues |
| **LTC mute** | Silences the Main LTC output, the timecode keeps running (only with a Main LTC). Red while muted |
| 🟢 Dot | Connected to the server (red or grey: not connected) |
| <img src="icons/library.svg" width="20" height="20" alt=""> Library | Upload, search, drag files onto cues and pads |
| <img src="icons/downmix.svg" width="20" height="20" alt=""> Downmix | Stereo downmix of the monitor (see Outputs) |
| <img src="icons/learn.svg" width="20" height="20" alt=""> Learn | Assign MIDI, RTP-MIDI, OSC and keys (see Control) |
| **Log** | As-run log (see Log and system) |
| <img src="icons/controls.svg" width="20" height="20" alt=""> Controls | Language (EN/DE), assignments, network inputs, **Editor keys**, preview latency, running version (Copy button; also the tooltip of «aPlay») |
| Manual | This manual in a new tab: contents, search (key `/`, Enter / Shift+Enter step through hits), Markdown download. PDF: browser *Print → Save as PDF* |
| <img src="icons/export.svg" width="20" height="20" alt=""> / <img src="icons/import.svg" width="20" height="20" alt=""> | Export show (JSON, or ZIP with the audio) / Load show (Edit mode, nothing playing) |
| <img src="icons/add-player.svg" width="20" height="20" alt=""> | Add a player |
| <img src="icons/theme-auto.svg" width="16" height="16" alt=""> <img src="icons/theme-light.svg" width="16" height="16" alt=""> <img src="icons/theme-dark.svg" width="16" height="16" alt=""> | Theme: auto, light, dark |

![Controls dialog](screenshots/controls-dialog.png)

**Monitor needs:** the browser connects through the player's web port (`POST /api/v1/whep/…`, works behind a reverse proxy). The audio runs over UDP: `MEDIAMTX_ICE_UDP_PORT` (default `8209`) must be reachable from the browser (in a container or pod publish it, e.g. `hostPort`) and `NMOS_HOST_ADDRESS` must be the address the browser reaches the host by. Without sound the page names the UDP port after about 10 s. Details: README.

## Players and cues

The ⋮ menu of a player card: **Rename**, **Outputs**, **Panning**, **Timecode**, **Auto Continue** and **Repeat list** (cue lists), **Web page**, **Delete player**; cartwalls and stream players have their own entries. **Live mute** and the headphones stay on the card.

| Symbol | What it does |
| --- | --- |
| **GO** | Starts the standby cue, the standby moves on |
| <img src="icons/c-prev.svg" width="16" height="16" alt=""> <img src="icons/c-play.svg" width="16" height="16" alt=""> <img src="icons/c-pause.svg" width="16" height="16" alt=""> <img src="icons/c-stop.svg" width="16" height="16" alt=""> <img src="icons/c-next.svg" width="16" height="16" alt=""> | Previous cue, play, pause, stop, next cue (icons only, at least 44 px) |
| **Live mute** | Player off the outputs, still audible in the monitor |
| **Stopped**, **Running**, **Paused** | State of the player. **Web · n**: browsers with the own page open |

- **Rename:** new names have up to 24 characters. On a platform the output labels change with the name and planned connections find senders by label, so the dialog warns when the player has outputs.
- **Outputs:** mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC. A player plays only to its own outputs.
- **Order:** (Edit) drag a card by its top bar; on touch hold it about 0.3 s first. Stored in the show.
- **Platform start:** with `PLAYERS_JSON` and no stored show, the listed players and outputs exist at start and are normal ones.
- **Pan:** off, fixed position or over time.
- **Timecode:** timecode and LTC of the player, on its own LTC output or the shared **Main LTC** (the player that started last drives it; all need the same frame rate). Each cue and tile can have its own **Timecode start** (empty = the player's value; equal values get a ⚠). **Delay (s)** (0–600) makes the LTC run behind the cue in mode *Follows playback*.
- **Web:** own page of the player: on/off, port, password.
- **Control surface:** shows the player on the Fairlight console: on/off, short name (24), position in the console list, consoles that see it (empty = all). See `docs/panel-api.md`.

### Cue rows

| Symbol | Meaning |
| --- | --- |
| <img src="icons/c-grip.svg" width="14" height="14" alt=""> | Drag to reorder (Edit) |
| <img src="icons/c-play.svg" width="14" height="14" alt=""> / <img src="icons/c-stop.svg" width="14" height="14" alt=""> | Play this cue now (standby stays); while it runs, stops only this cue |
| <img src="icons/c-edit.svg" width="14" height="14" alt=""> Pencil | Edit mode only: open the cue popup |
| **Standby** (blue) / **Running** (green, fill = position) / **Pause** (orange) | State of the cue |

The grey line shows layers and outputs. Time displays turn **orange** at 5 s left, **red** at 2 s (not paused cues, not looping pads). The list scrolls so the running cue is second.

![Cue popup](screenshots/cue-popup.png)

### Cue popup (Edit)

Cue fields on top, all layers below. The layer you edit is big and holds the waveform editor; the others are slim rows (click the number or the arrow). The arrow of the big layer folds it, so all layers are slim and you see how many there are. A cue with one layer opens with that layer big, a cue with several opens with all folded. Drag layers by the grip; **+ Layer** adds one. **Delete** (layer, cue) needs a second press within 3 s («Press again»). Changes save at once except the editor's range, fades and curves: **Save** / **Revert**; changing layer or closing asks first. **Done**, Esc or a click beside the popup close it. Rarely used fields are folded into **Advanced** (opens by itself when a field differs from the default; otherwise remembered).

- **Before this cue → Start:** *At once* (default) or *on the next beat / bar / marker of the running cue* (sample-accurate; needs a beat grid or markers in the first file of the running cue; falls back to *at once* with no such cue, a looping or paused one, or a place more than 30 s away; not for live music). Then **Running cue** and **Hand-over fade** appear: by default the running cue ends exactly where this one starts (2 ms fade against a click); choose hard cut (0), 20 ms, its own fade-out, or let it play on. A cue ended by a hand-over does not start its own follower.
- **After this cue:** *Like the player* (default), *Stop*, *Auto-Continue*, *Auto-Follow*, plus a wait.
- **Solo** and **Loop**, **Timecode start**, **When stopped by hand: continue with the next cue** (after Stop by hand, console or Fader Start closing; not Panic).

| Symbol | Setting | Effect |
| --- | --- | --- |
| (none) | Like the player | Follows Auto Continue of the player |
| (none) | Stop | Hold point: the next cue waits for GO |
| <img src="icons/c-cont.svg" width="14" height="14" alt=""> | Auto-Continue | The next cue starts with this one, after the wait (e.g. `+1.5 s`) |
| <img src="icons/c-follow.svg" width="14" height="14" alt=""> | Auto-Follow | The next cue starts when this one has ended |
| <img src="icons/c-loop.svg" width="14" height="14" alt=""> | Loop | Plays until stopped; no Auto-Follow |
| <img src="icons/c-solo.svg" width="14" height="14" alt=""> | Solo | Running cues stop with a 50 ms fade |

- **Auto Continue** (player): every cue set to *Like the player* is followed by the next when it ends on its own. Off: every cue waits for GO. Icon next to the headphones.
- **Repeat list:** after the last cue the standby returns to the first; nothing starts by itself (with Auto Continue the list runs endlessly). Both switches work in Edit mode.
- Only one copy of a cue runs: starting it again fades the running copy. Automatic starts are timed about every 100 ms; Stop, Panic or Solo cancel waiting cues; a paused player starts nothing.
- **Cue point:** a click in the position bar sets it; Play starts there, Stop returns there. **Shift+click** sets it without jumping; a marker tick works like that place. Forgotten when another cue is selected or played; not stored.
- **Loop by double-click** (Edit mode, player stopped): a double-click in the position bar switches the loop of the standby cue, a double-click between In and Out in the waveform editor that of the open cue. The bar shows the loop symbol. A looping cue plays In to Out in a circle without a gap; where the jump would click, 2 ms are crossfaded.
- **Mono file on a stereo output:** the player asks *Both channels* (`1,1`) or *Left only*.

### Import from ZIP

⋮ → **Import from ZIP …** (Edit mode, player stopped). The audio goes into a library folder named like the ZIP (equal files are reused). Cues are appended or replace the list; a switch adds files the list does not name. An optional `audio-files.csv` gives order and names:

```
Number,Type,Name,File Target
1,audio,Intro,audio/intro.wav
,section,Break,
2,audio,"Song, live",audio/song.wav
```

Rows without a target or with a `Type` other than `audio` are skipped; targets are found by path, ignoring case, by path end or file name; missing ones are listed. Without a CSV every audio file becomes a cue in natural order (`2 …` before `10 …`). Each cue plays on the first fitting output. A summary shows what was added or left out. API: `POST /api/v1/players/{id}/import-zip`.

### Save memory

⋮ → **Save memory …** (Edit mode, off by default): in Show mode only a window of cues stays decoded (default 3: the standby cue and two after it, wrapping with Repeat, plus running cues and the one after each; 1–64). The next cues load in the background, the ones behind are let go, and the Show-mode check counts only the window. A jump to a cue not yet loaded shows **Loading …** and starts when ready. A chip on the card shows the option.

### Stream player

Play / Stop, Level (also in Show), green bar = buffer, two thin bars = stream level L/R, status (Stopped, Connecting, Buffering, Playing, «stream missing» with the reason). A lost connection reconnects by itself.

## Layers, editor and markers

A cue has several layers that start together, sample-accurately. The **top layer is the master**: the beat grid and markers for *Start on beat* come from its file, and the cue ends with its longest layer. A lower layer longer than the master shows «This layer is longer than the master (+x s)» with **Set Out to master end** and a «Master» line in its waveform; nothing is cut, saving is never blocked. **Delay (ms)** in the layer row (also in the editor) starts a layer later. In and Out only trim the file. The level of a layer has a slider and a dB field (Enter applies; double-click the slider, Alt + click or Delete: 0 dB, as on every fader with a default).

The **waveform editor** sits in the big layer (not in Show mode). It never changes the file. The level box shows peak and integrated loudness (LUFS) of the whole file.

| Element | What it does |
| --- | --- |
| Fade handles | Fade-in and fade-out with a curve |
| In, Out | Played range: click the time to type it, drag the borders, or *Set In* / *Set Out* at the cursor. The fade row appears when a fade is set or a fade handle is selected |
| <img src="icons/c-loop.svg" width="14" height="14" alt=""> **Loop** (`L`) | Repeats the preview: the marked part, or In to Out when nothing is marked. **Mark a part:** drag on the time ruler, or Shift + drag on the waveform (a plain drag, also with one finger, while Loop is on). Marking switches Loop on; drag the edges to change the part, click beside it to remove it. In, Out and the edges can be moved while it plays. A part outside In..Out plays without fades and level curve. Only for listening: the cue itself loops with **Loop** in the cue popup |
| **Selection to In/Out** | The marked part becomes the played range (saved with *Save*) |
| Number fields | In, Out, Start delay, Level, Fade-in, Fade-out, Wait, Delay, Tempo, Beats per bar, the target value of Normalize and the fades in the pad settings work alike: type and press Enter (Escape drops the typing), arrow keys step (Shift: large step, Alt: small step, Page Up/Down: large step), drag the word or the unit sideways to change the value (right is more; Shift coarse, Alt fine), double-click the word: back to the default (0; Out: the end of the file, Beats per bar: 4, Normalize: −1 dBFS or −23 LUFS, Fade-out of a pad: 10 ms). The mouse wheel never changes a value. Times are written `m:ss.mmm` (hours only past an hour) |
| Level, **Normalize** | One level per layer in dB (steps 0.5 dB, Shift 5 dB, Alt 0.1 dB; double-click «Level»: 0 dB). It acts **live**: a running preview follows at once (ramped, no click); it is saved with *Save*. In the layer row a running cue follows the slider live. Normalize (collapsed block) sets it from measured peak or loudness. Quick buttons follow the target: loudness «R128 −23» (EBU R128), −16, −14 LUFS; peak −1, −6, −9 dBFS (sample peak, not true peak). A click only fills the value (the matching button is shown pressed); «Apply level» sets the level. Switching the target changes the value to −1 dBFS or −23 LUFS only if it was the default of the other mode. The measurement of the whole file runs only when you click «Measure» in the block (not when the editor opens; a very big file needs much memory and time); until then «Apply level» is off. If it fails, «Measurement failed» and «Measure again» appear (no automatic retry) |
| **Level curve** | Level over time: click to add a point, drag, double-click to delete (bottom = −∞). **Shift** while dragging a point = a quarter of the speed, **Ctrl/Cmd** = no rounding of the level. Straight in dB between points, on top of level and fades; the preview plays it |
| **Pan curve** | Stereo position over time, same handling; mono = constant power, stereo = balance. The preview does not play it |
| **Pan curve (surround)** | On surround outputs (3, 6, 8, 10, 12 channels, mono or stereo file, panning on): azimuth over time (−180° … +180°). **Click a point** for the speaker ring: azimuth, height (10/12 ch), spread, divergence, LFE. Drag the puck around the ring (azimuth) or to the centre (divergence; centre = equal level = 100 %). Keys: Left/Right azimuth, Up/Down divergence (Shift ×10). «Fixed position» = one point |
| **Clear curve** | Removes all points |
| **Split at cursor** | Cuts the layer into two cues (cue list); the second is «name 2»; curves are cut too |
| **Export …** | Renders the range as it plays (fades, curves, level, layer channels; no routing or pan) to WAV 24-bit or 32-bit float, 48 kHz. *Download*, or *Save to library* (Edit; asks before replacing, never a file cues use); *Use this file in the layer* plays the new file whole. Over 4 GiB is refused |
| **Beat grid** | For steady recorded music: **Tempo** (bpm), **Tap**, or **Detect** (estimate from the first 150 s; check by ear, half/double tempo offered), **First beat** (*At cursor*), **Beats per bar**. **Snap to grid** (Shift while moving a marker switches off). Belongs to the **file**, saved by itself (Edit) next to the markers |
| **Marker** (`M`) | Per **file**, up to 64, only for looking and jumping. Name and time in the list; ⏵ cursor, ✕ delete. Click a label: cursor; drag: move (Shift: finer); Delete/Backspace on a marker deletes it. Saved by themselves in `.<name>.markers.json`. Ticks in the cue's position bar: click = jump (running) or cue point (stopped) |

![Beat grid and markers](screenshots/editor-markers-grid.png)

**Preview and keys:** a red playhead runs through the waveform; the level box shows the preview peak. **Space** starts/pauses the preview at the cursor, **L** switches the loop, **1** and **2** zoom out and in, **M** sets a marker (typing in a field is never taken as a key). The keys are changeable under **Editor keys** in Controls (same for all players). The playhead follows the measured audio delay; **Compensate delay** switches it off (shows e.g. «≈ 180 ms»); Controls has an optional *Preview latency (ms)*.

## Cartwall and pads

Drag a file from the library onto a tile (Edit). Tap a tile in Edit mode for its settings; the triangle plays a test.

**Move a pad** (Edit): drag the bar with the dots at the top of the tile onto another tile (mouse, finger or pen); the rest of the tile still opens the settings. An empty tile takes the pad, a used one swaps places with it; all settings go along. For another bank hold the pad over its tab until the bank opens, then drop it on a tile; dropping anywhere else or Escape leaves everything as it was. If the cartwall is playing, a question comes first: *Stop and change*. Pads move only within their own player. Keys, MIDI, OSC and other controls stay with the place in the grid, not with the pad.

| Symbol or colour | Meaning |
| --- | --- |
| Tile colour | Set in the pad settings |
| **Ready** / **Running** (green, bar at the bottom; orange and red at the end) / **Fading out** (orange) / **Missing** (file not in the library) | State |
| <img src="icons/c-gear.svg" width="14" height="14" alt=""> | Pad settings: file, output, level, mode, fades, group |
| <img src="icons/c-more.svg" width="14" height="14" alt=""> | Cartwall menu: **+ Bank**, **Rename bank**, **Grid size…**, **Delete bank**, **Fullscreen**, then player entries |
| <img src="icons/pad-gate.svg" width="14" height="14" alt=""> **Gate** | Plays only while held |
| <img src="icons/pad-toggle.svg" width="14" height="14" alt=""> **Toggle** | Press to start, again to stop |
| <img src="icons/pad-loop.svg" width="14" height="14" alt=""> **Loop** | Plays until stopped |
| **One-Shot** | Plays once |

**On repeated press:** *Restart* (default), *Ignore* or **Overlay**: every press starts a new instance on top (applause gets fuller; up to 16, then the oldest fades out). There is no limiter, leave headroom.

**Fader Start of a pad** (pad settings → *Advanced* → **Fader Start …**): same sources as for a player. Fader opens: start the pad or nothing (every opening adds an instance with Overlay). Fader closes: the instances the fader started fade out (with the pad's fade-out), stop at once or play on; a pad started by hand plays on. Pads and players with the same source share one connection.

![Pad settings](screenshots/pad-dialog.png)

![Cartwall menu](screenshots/cartwall-menu.png)

## Show mode and read-only

Show mode locks the structure (no pencils, no editor, no import, upload or export); playing, levels, monitor and assignments work. A cue popup open at the switch closes.

**Position bar of the own page** (`/player/<id>`, cue list): it shows the waveform of the top layer with its range In to Out and its fades; click and Shift+click work as in the main view. A double-click switches the loop of the standby cue: Edit mode, player stopped, Read-only off. In Show mode only the loop symbol shows. On the player's own port there is neither the waveform nor the double-click.

**Read-only view** (own page of one player, `/player/<id>`, never in the main app): the small «Read-only» button (eye) in the corner makes this browser only watch in Show mode. GO, transport, cue and pad buttons, levels, monitor and keys are dimmed and do nothing; positions, meters and times stay live; the button becomes a «READ-ONLY» badge (tap to turn off). No effect in Edit mode. Per browser, default off. It is a convenience, not a lock: the server API stays open.

## Outputs, monitor, routing and downmix

**Meter bridge** (right side, bottom on narrow screens; the round handle steps *normal*, *narrow*, *hidden*, remembered): one frame per player in its colour (the card's top bar has the same colour), a grey frame for **Main LTC**, one group per output, no meter for an unused output.

| Element | Meaning |
| --- | --- |
| Bars | One per channel, −60 … 0 dBFS, white line = peak hold; green, yellow, red = normal, high, near full scale |
| Red ring around a bar | This channel reached 0 dBFS or more (clipping) while the page was open. It stays until you click the meter of the output (hold per browser; point at it to see the channels) |
| Channel names | M, L R, L R C, 5.1 = L R C LFE Ls Rs, 7.1 = … Lss Rss Lrs Rrs, +Ltf Rtf Ltr Rtr for .4; others numbered |
| Headphones at an output | Listen to this output in the browser: its stereo downmix as sent (mono on both sides). Several can be on, summed by a soft limiter. A player on *Live mute* is not heard there |
| **Stream** | Own audio level of a stream player, before the output |
| «→ name» | Receivers connected to the output's sender (NMOS registry), or «not connected» |

**Routing matrix.** In the cue popup the big layer has **Routing …**: a channel list with one row per file channel, its targets (output · channel, level in dB, remove with ×) and **+ Target**; the triangle in front of «Channel routing» folds the list. One channel can feed several targets, also on several outputs, sample-aligned. **Matrix …** is the expert view: file channels as rows, all outputs of the player as columns. Click a cell for on (0 dB) / off; double-click or type, or the mouse wheel (Shift: coarser), for the level. Presets (1:1, ITU 5.1, Film 5.1 for L C R Ls Rs LFE, Mono → Stereo, Stereo → Mono) fill the output chosen next to them; **Done** saves. **Clear routing** goes back to one output with the channel field. It replaces the simple channel choice and the pan of that layer; at least one cell is needed. API: `routing` of a layer, `POST /api/v1/routing/preset`.

![Routing matrix](screenshots/routing-matrix.png)

**Downmix** (header): the preset the monitor uses, as in the audio mixer: name, *Matrix from [format] into [stereo]* and a table (rows = output channels, columns = input channels). Cells are dB: type −120 … +24, `off` or `-inf`; arrows move between rows. Framed cells differ from the ITU-R BS.775 reference; «Edited pairs» lists them. **Apply** (live at once), **Undo**, **Pair to reference**, **Export** (mixer format), **Import …** (preset or whole mixer settings), **Back to reference**. One preset is active; it becomes «Custom» after a change.

## Control

- **Learn:** click a control, then press a key, a MIDI note or fader, an RTP-MIDI or OSC message (Edit mode). Assignments belong to this browser, not the show; they work in Show mode, only learning and changing are locked. **Change key** edits a learned key. Controls lists them and the network inputs (RTP-MIDI, OSC).
- **Fader Start** (cue-list player, ⋮ menu): the player follows a mixer fader. Source: NMOS IS-07 event source (`ws://…`, source id) or TSL UMD tally 3.1/5.0 (port, screen, display index, lamp, colour; the mixer sends to the player). Opens: play the standby cue, Go, or nothing. Closes: stop, pause or nothing. The dialog shows the connection and the fader state; at connect nothing starts. Thresholds, TSL screen and so on are under *Advanced*.
- **Control surface** and **API:** `docs/api.md` (REST and WebSocket, also `GET /fader-start`), `docs/panel-api.md` (console).

![Fader Start dialog](screenshots/fader-start.png)

## Library, import and export

- **Library:** upload by button or drag; files stay as uploaded (no conversion). In Show mode all cue files are decoded into RAM (resampled to 48 kHz if needed); the check uses `PRELOAD_RESERVE_MB`.
- **Channels** (files with two or more channels, Edit mode): what is on which channel, set once for the file and used by every player. A stereo file without a layout is a stereo pair and plays as one stereo layer, as before. With two channels that are really two signals (for example commentary left, atmosphere right) put each into its own mono group: the file then becomes two layers, one per mono output.
  - **Listen** at a channel plays only this one in your browser, mono on both ears (no output). *Several* or Shift + click adds channels: you hear their sum. Nothing chosen: all channels together. **Play / Pause** (Space); click or drag on the time ruler or a waveform to jump. For listening the whole file is loaded into RAM, as in the editor.
  - The matrix: rows are the channels, columns the places of the groups. Click a cell to put a channel there. Give each channel a **name** (free, or from the list L R C LFE …).
  - **Groups** (below, **+ Group**): name and kind of output (mono, stereo, 5.1 …). One group is meant for one output, for example «Stereo mix» = 1-2, «Commentary» = 3. Every place needs a channel; channels without a group are listed and are not played.
  - The dialog opens with a suggestion; **Detect** makes it again. It comes from the channel mask of the WAV file, the track names and the audio: silent channels and copies (`= 3`: the same as channel 3) stay out, neighbours that are alike become a stereo pair. For two channels it says «Stereo», unless one channel is silent or both are the same (then one mono group), or they are unrelated and clearly different in level (then two mono groups). It can be wrong: check it by listening. On a long file it takes a while (the whole file is read once).
  - **What it does:** a file dragged into a cue list (or added with **+ Cue** / **+ Layer**) gets one layer per group, each on the output of its kind (several groups of one kind: on several such outputs, as long as there are any). The layer shows the name of its group. Without a layout the dialog opens first (**Save and go on**); a stereo file without a layout is not asked and stays one stereo layer.
  - **Warning «No … output in this player»:** the player has no output of that kind. The layer is made anyway and plays on another one: in order, as many channels as fit (mono on both sides of a stereo output). Set output and channels in the layer (*Channels* or *Routing …*), or add the output and drag the file again.
  - **Cartwall:** a pad has one layer and plays the biggest group that fits an output of the cartwall; a notice names the groups that are left out.
  - **Save** stores it next to the file (`.<name>.markers.json`, together with markers and beat grid). The audio file is not changed. Cues that exist already are not changed.

![Dialog Channels: listen to channels and put them into groups](screenshots/channels-dialog.png)

![Dropped into a player without a mono output: notice and warning](screenshots/channels-drop.png)

- **Export show / Load show:** JSON or ZIP with the audio (Edit mode, nothing playing).
- **Import from ZIP:** see Players and cues.

## Log and system

**Log** (header, off by default): with **Record the log** every start, stop by hand, natural end and panic of a cue or pad is written with date and time, timecode, player, cue, files and trigger (screen, API, fader, automatic, MIDI, key, or the `X-Source` header). **Only log in Show mode** (on by default): nothing is written in Edit mode; the dialog says «Waiting for Show mode». Limits: days kept (30), size (50 MB, oldest days go first), stop below free space (100 MB); at a limit the log pauses and says so. Download today, 7 days or all (CSV), or all (JSON); filter by player and date; delete (Edit mode, asks first); «Warnings and errors» lists the last program messages. It lives in the state folder and is not part of the show.

![Log dialog](screenshots/log-dialog.png)

## Troubleshooting

| Problem | Check |
| --- | --- |
| No sound in the monitor | UDP port `MEDIAMTX_ICE_UDP_PORT` reachable, `NMOS_HOST_ADDRESS` correct; wait about 10 s for the message |
| Show mode will not start | The dialog says why (missing files, not enough memory); try **Save memory** |
| «not enough memory for …» when a file is added | Files in cues and pads are held in RAM, decoded: about 23 MB per minute in stereo, 92 MB with 8 channels. Remove cues, shorten the file, or have the memory limit of the player raised |
| A cue does not start | Player paused or *Live mute*; file missing (**Missing**); *Read-only view* on the own page |
| Fader Start does nothing | Connection state in the Fader Start dialog; at connect nothing starts by itself |
| "Server not reachable (503)" | The server or the proxy in front of it is restarting or down (502, 503, 504); wait a moment. The waveform editor has **Try again**; nothing is retried automatically |
| Late blocks | Audio bar above 70 %; check CPU, RAM and the late-block count in the tooltip |
