# Changelog

All notable changes are listed here. The release text is taken from the section of the tag.

## [Unreleased]

### Added

- **Playhead and level of the editor preview match what you hear.** The browser measures how late the preview audio arrives (jitter buffer plus half the round trip, from the WebRTC statistics, smoothed) and draws the playhead and the peak that much behind the server position. The switch «Compensate delay» next to Preview (on by default, kept in the browser, shows the estimate in ms) turns this off to compare with the plain server position. Controls has an optional «Preview latency (ms)» that replaces the measurement; empty is automatic.
- **Listen per output.** Every output on the meter bridge has its own headphone button: the browser plays the stereo downmix of that output as it goes out (7.1.4 and other multichannel outputs folded with the Downmix settings, LTC and mono on both sides). Several outputs can be on and are added with a soft limiter. The headphone button on the player cards is gone; the general headphones on the left stay. `PUT /api/v1/monitor/{session}` takes `outputs: [key]` (additive, `all` and `players` work as before).
- **Waveform editor polish.** While the preview plays, a playhead runs through the waveform and the Level box follows the preview peak. The preview now follows the level curve of the layer. Markers are bigger (handle on the ruler, name on hover, drag from the ruler or the line). Editor keys: Space (play/pause at the cursor), 1 and 2 (zoom), M (marker); all of them, and the learned keys of the players, can be changed in Controls. The preview status of the API has `peak`; `POST /preview` takes `env`.

### Changed

- **Run modes of a cue list, like a DJ CD player.** New switch **Auto Continue** (German «Durchlaufen») next to the headphones of a cue-list player and in its menu: the cues follow each other by themselves. **Repeat list** only sends the standby back to the first cue when the last one is over and no longer lets the whole list run through by itself. With both on the list runs endlessly. The per-cue setting «After this cue» is now **Like the player** (default for new cues: follows the switch), **Stop** (a hold point, also with Auto Continue), Auto-Continue and Auto-Follow. Shows and clients of older versions that say `stop` are read as «Like the player», so they behave as before while Auto Continue is off. New: `PUT /api/v1/players/{id}/auto-continue`, `auto_continue` in the state and the show, `player` and `hold` for `after`. See D20.
- **The time on the left of the position bar is gone** (it only repeated the cue point); the remaining and total time stay on the right.
- **Built-in MediaMTX: WHEP listener on `127.0.0.1` only.** The browser reaches it through the player's web port (`POST /api/v1/whep/…`), so port 8609 (`MEDIAMTX_WHEP_PORT`) no longer listens on all addresses and needs no opening. The ICE UDP port stays on all addresses.
- **Rename and delete dialogs of a player with outputs** warn that the labels of its NMOS senders change or the senders go away, and that connections planned by label will not find them (the dialogs still go ahead).
- **Menus stay inside the window** (web UI): the three-dot player menu opens downwards when there is room, upwards otherwise, is shifted into the window and scrolls when the window is very low; it is no longer cut off by the card. Esc, a click outside, scrolling or resizing close it.
- **Narrow cards** (web UI): the cartwall header wraps (the bank tabs move to their own line and scroll sideways) instead of overlapping the timecode field; in cue lists the name keeps the row and the time and state sit under it.
- **Transport buttons are icons only** at every width (tooltip and accessible name stay), sharing the card width evenly with at least 44 px touch targets.
- **Hints removed**: no text next to «+ Cue» under the cue list; the cartwall hint under the grid shows only while the cartwall has no file at all.
- **Player and cartwall names** may have at most 24 characters when created or renamed (API: 400). Names that already exist stay as they are; long names are cut with «…» and shown in full as tooltip.

- **Cue popup regrouped.** Name, Timecode start and «Delete cue» on top; below them the dropdowns **Before this cue** (start at once / on the next beat / bar / marker of the running cue) and **After this cue**, then «When stopped by hand: continue with the next cue», **Solo** and **Loop** as plain switches. The «Advanced» section of the cue is gone.
- **The waveform editor is part of the cue popup** (in the big layer, no second dialog). «Cancel» became «Revert»; switching layer or closing with unsaved changes asks first. The In/Out and level fields of the big layer are the editor's.
- **Cue rows show more properties:** a down arrow (continue when stopped by hand), a stop sign (explicit «Stop») and a grid (start on beat, bar or marker), each with a tooltip.
- The level box of the editor also shows the **loudness (LUFS)** of the whole file after the layer's level.

### Fixed

- **Play, Go, MIDI and the API no longer start a second copy of a cue that already runs.** Pressing Play again stopped nothing and layered another copy on top. Now the running copy fades out and the cue starts anew (from the cue point, if one is set). Repeat list also no longer overrides «Stop» of a cue.
- The field **Wait** in the cue popup now really hides when it does not apply (a style rule kept it visible).
- **Big time display of a cue list card** ran into the timecode field at window widths below about 1900 px. The clock now fits its box, and in a narrow card the timecode field moves below GO and the clock.

- Documentation and screenshots brought up to date with 0.8.0: new screenshots (overview in dark and light, own pages, cue popup, routing channel list and matrix, editors with the puck inside the ring, beat grid and markers, export, cartwall menu, controls, Fader Start, control surface), the monitor requirements (UDP port, `NMOS_HOST_ADDRESS`) in the manuals, removed the up and down arrows of the cue row from the symbol tables, and the OpenAPI document lists the routes `GET /routing`, `/ws`, `/openapi.json`, `/config/export`, `/config/import`, `/config/package`, `/uploads/{name}`, `POST /whep/{path}` and `PUT /players/{id}/web`.


## [0.8.0] - 2026-12-16

### Changed

- **Fewer fields at first sight**: rarely used fields sit in a collapsible «Advanced» section: Solo, «When stopped by hand», Start and Timecode start in the cue; Group, fades and Timecode start in the pad settings; the number threshold and the TSL details in Fader Start. A section is open when one of its fields is not at its default, otherwise the browser remembers whether it was left open.

### Added

- **Beat grid on a file** (waveform editor): tempo (typed, tapped, or estimated by «Detect» from the first 150 s), first beat and beats per bar; shown as lines in the waveform, with «Snap to grid» for the cursor, In, Out and moved markers. Stored in the hidden sidecar next to the markers (an optional `grid`, older sidecars load unchanged): `PUT /api/v1/grid`, `POST /api/v1/analysis/bpm` (an estimate for steady recorded music only, not for live music), `grid` in `GET`/`PUT /api/v1/markers`. See D19.
- **Cue option «Start»**: a cue can start on the next beat, bar or marker of the cue that is already playing, sample-accurate (`start_quant`: `immediate` default, `beat`, `bar`, `marker`; cue-list players). At once when nothing runs, the file has no grid or markers, the running cue loops or pauses, or the place is more than 30 s away. See D19.

- **Move markers with the mouse or finger** (waveform editor): drag the marker label sideways (Shift: ten times finer), press Delete or Backspace with the cursor on a marker to delete it. A click without moving still puts the cursor on the marker. Saved when released.
- **Keyboard for the surround pan ring**: click or tab to the ring, Left/Right change the azimuth, Up/Down the divergence (Shift: steps of 10); focus ring and screen-reader value text.
- **Touch: reorder players** (web UI, edit mode): press and hold the top bar of a player card for about 0.3 s, then move the finger; moving earlier scrolls as usual.
- **Monitor over a container network**: the example `deploy/k8s/audio-player.yaml` now lists the UDP port of the monitor audio (8209), and the README says that this port and `NMOS_HOST_ADDRESS` must be reachable by the browser.
- **Export from the waveform editor** («Export …»): the played range of a layer, rendered as it plays (fades with their curve, level curve, level, chosen channels) to a WAV file (24-bit or 32-bit float, 48 kHz, no routing or pan). Download it, or save it in the library (Edit mode, replacing only after a question and never a file that cues use), and optionally use the new file in the layer. `POST /api/v1/export`. The same gain function as the audio thread, rendered in a worker thread; results over 4 GiB are refused. The original file is never changed. See D17.

### Tests

- The pan curve is covered for a mono file doubled to both sides («Both channels»): engine and validation tests (it worked already).

### Fixed

- German UI: the Fader Start dialog («Wenn der Fader öffnet/schliesst»), the control surface dialog, its title, the Outputs «Anwenden» button and a few titles and hints are translated.
- A cartwall without a bank no longer shows an error when «Rename bank», «Grid size» or «Delete bank» is chosen; it says to create a bank first.

## [0.7.1] - 2026-12-16

### Changed

- **Surround pan puck moves inside the ring** (layer dialog and point popup of the waveform editor): the distance from the centre is the divergence (ring = 0 %, centre = 100 %, equal level on all speakers), the angle stays the azimuth, in the exact centre the azimuth is kept. The Divergence slider and the puck follow each other. Before, the puck could only be dragged around the ring. No change in the show format (`divergence_pct`).

## [0.7.0] - 2026-12-16

### Added

- **RTP-MIDI and OSC as input for Learn**: the server can listen for RTP-MIDI (AppleMIDI session protocol, control port and data port + 1) and OSC 1.0 (UDP, messages and bundles) and pass each event to the open web pages, where Learn and the mappings treat it like Web MIDI or a key («RTP-MIDI <peer>», «OSC /address»). Off by default: `RTPMIDI_ENABLED`, `RTPMIDI_PORT` (5004), `OSC_ENABLED`, `OSC_PORT` (8000), `CONTROL_INPUT_BIND`. New WebSocket message `control`, `control_inputs` in the state, the Controls dialog shows what listens. The mappings stay in the browser and work while a page is open. Unauthenticated inputs: control network only; 2000 events per second at most. No LED feedback and no Bonjour announcement. See D16.

- **Meter bridge size** (web UI, desktop): a round handle at the left edge of the bridge steps through normal, narrow (bars only, no names) and hidden (a slim strip with the handle). The players get the freed width. The choice is remembered in this browser; narrow screens keep the bridge at the bottom.

- **Routing in the cue popup** (web UI): a layer gets «Routing …». The channel list shows one row per file channel with its own waveform strip, its targets (output · channel, level in dB) and a «+ Target» menu of all outputs of the player, so a channel can go to several places (e.g. mono to L + R). «Matrix …» opens the expert view: file channels as rows, all outputs of the player as column groups (collapsible), a cell shows its dB; click switches it on or off, double-click or typing and the mouse wheel set the level; presets (1:1, ITU 5.1, Film 5.1, Mono → Stereo, Stereo → Mono) and «1:1» fill the cells of one output; wide matrices scroll sideways. Existing output and channels become equivalent cells when routing is switched on; «Clear routing» returns to the single output. `GET /api/v1/analysis` takes `channel=` (0-based) for the waveform of one file channel.

- **Stop per cue**: in a cue-list player the Play triangle of a running (or paused) cue row turns into a stop square («Stop this cue»); a click fades out only that cue, the other running cues play on. With «continue with the next cue» set, the standby moves on as for Stop. `POST /api/v1/players/{id}/cues/{index}/stop` (show mode and own ports allowed). Panic and the player Stop are unchanged.

- **Stop continues with the next cue** (per cue option «When stopped by hand: continue with the next cue»): when such a cue is stopped by hand (Stop button, console, MIDI, Fader Start closing), the standby moves to the next cue; it does not start by itself. Panic is not affected; at the last cue the standby stays (with Repeat it goes to the first). Optional field `stop_advance` of the cue; old shows load unchanged.

- **Routing matrix** (server part): a layer can carry `routing`, sparse cells «file channel → channel of an output of the player» with a level in dB (−120 to +24). One layer can feed several outputs (e.g. 5.1 mix, stereo backing and a mono output); the cue plays them in the same render block, so they are sample-aligned, and the layer fader, meters, monitor, PFL and Panic act on all of them. Not together with `channels`, `pan` or `balance`; cells are checked (output belongs to the player, channels exist, at most 4096, no duplicates, no LTC output). Optional field of the show file (version stays 1, old shows load unchanged). `POST /api/v1/routing/preset` gives cells for 1:1, 5.1 (ITU and film order), mono to stereo and stereo to mono. The web UI follows in a later step. See D15.

- **Markers on a file** (waveform editor): mark places (name optional) to look at and jump to. They belong to the file, so they are the same in every show; they do not change playback. Key `M` or the «Marker» button sets one at the cursor; they show in the editor, as lines in the layer thumbnail and as ticks in the position bar (a click jumps there, or sets the cue point when stopped). `GET`/`PUT /api/v1/markers?file=`, stored in a hidden sidecar next to the audio file.

- **Cue point**: click in the position bar of a stopped cue-list player to choose where Play starts the standby cue; Stop returns there instead of the start. Shift + click while playing sets it without jumping. `PUT /api/v1/players/{id}/cue-point`, `cue_point` in the state. Runtime only (not stored in the show); forgotten when another cue is selected or played (it then starts from the top again), the cues change or GO uses it.

- **Mono file on a stereo output**: when a mono file is put on a stereo output (a cue, a layer or a cartwall pad), the web UI asks whether it should play on both channels. «Both channels» sets the layer channels to `1,1` (the server already accepted this); «Left only» keeps the old behaviour. No server change.

- **Order of the players**: hold a player card at its top bar and drag it (edit mode). The order is stored in the show and is the same in the UI, the state, the show file and the control surface list; `PUT /api/v1/players/order`. Display order only, no processing changes.

### Changed

- **Cartwall header decluttered**: «+ Bank», rename bank, rows and columns (now a «Grid size…» dialog), delete bank and Fullscreen moved from the card header into the three-dot menu. The header keeps name, state, bank tabs, Monitor and Live mute, so nothing overlaps at narrow widths.

- **Cue popup**: the pencil on a cue row opens a window-filling popup instead of the in-row panel: cue fields on top, then the layers. The layer being edited is big (large waveform, range, level, channels; «Waveform / Edit» still opens the editor), the others are slim rows; layers are reordered by dragging the grip (mouse and touch). Saving is unchanged (every change is saved at once). Adapts to the browser window (desktop to phone).
- **Collapsible side bar** (screens 901 px and wider): a round arrow button under the name widens the bar so every button shows its label, and narrows it back to icons only. Remembered in the browser; phones are unchanged.
- **Settings rows on one line**: in the dialogs, the text of an on/off setting sits on the left and a switch on the right (controls dialog, own web page, Fader Start, control surface, LFE only), like the language row.
- **Cue point follows the last click**: a click in the position bar of a running or paused cue now also sets the cue point (besides jumping there), so Stop returns to the place clicked last. Shift + click still sets it without jumping.

- The «Move up» / «Move down» buttons of the cue rows are gone: the grip at the left of a row (mouse, touch and pen) does the same.

### Fixed

- The cue popup opened with an error for players with timecode in follow mode (a variable was missing); the output list of «Add layer» no longer starts with an empty «(missing)» entry after the file is changed.
- The label under PANIC («tap twice» / «doppelt tippen») wraps onto two lines in the narrow side bar instead of touching the edges.

- **Listening (monitor / PFL) behind a reverse proxy or HTTPS**: the browser no longer connects to `<page host>:8609`. It sends the WHEP offer to the player's own web port (`POST /api/v1/whep/<path>`), which passes it on to the built-in MediaMTX. Before, a page served under a host name through a proxy got no audio (the extra port was not reachable, or blocked as mixed content). Only the WebRTC audio (UDP, `MEDIAMTX_ICE_UDP_PORT`, `NMOS_HOST_ADDRESS`) still has to be reachable. If no audio connection comes up within 10 s, the UI now says so and names the UDP port and the address to check, instead of staying silent.

- The theme switch (Auto / Light / Dark) no longer shows overlapping labels in the narrow side bar on very wide screens: icons only there, the labels stay in the phone menu.

- **Repeat list** now plays the whole list through: every cue that ends on its own is followed by the next one (like Auto-Continue), and after the last cue the list starts again at the top. Before, only the last cue restarted the list, so lists whose cues were set to «Stop» seemed to ignore Repeat.

## [0.6.0] - 2026-12-14

### Added
- **Players and outputs from the platform configuration** (deviation D13): `PLAYERS_JSON` (or `PLAYERS_FILE`) lists players and output kinds. When the player starts with no stored show, it makes them, with the same keys, labels and NMOS sender ids as the web UI. It is only the start of a production: everything can be changed, added and removed afterwards, and the NMOS senders follow. A stored show is never touched.

## [0.5.0] - 2026-12-14

### Added
- **LTC start per cue and tile** (deviation D12): `tc_start` (`HH:MM:SS:FF`) on a cue and on a tile; with a follow timecode it starts at this label, else at the start of the player. Fields «Timecode start» in the cue and tile settings, label in the cue row. A cue label that does not fit the frame rate is refused. Follow mode now works for cartwall players too (the tile that starts last drives the timecode). The state has `timecode.duplicate_starts` and the UI shows ⚠ when two cues start at the same value (warning only).

## [0.4.0] - 2026-12-13

### Added
- **Fader Start over TSL UMD tally** (deviation D11): the source of Fader Start can also be TSL UMD 3.1 or 5.0 (UDP and TCP, own parser, no new dependency). The player listens on a port, follows one display and one lamp (with colour for 5.0) and acts like with IS-07. Several players can share a port. Dialog «Fader Start» has a source choice; new fields `source`, `tsl_port`, `tsl_screen`, `tsl_index`, `tsl_lamp`, `tsl_colour` in `PUT /api/v1/players/{id}/fader-start`.
- `docs/is07-receiver-request.md`: what the NMOS library `mxl-nmos` would need so that aPlay can be an IS-07 receiver with IS-05 (request for its maintainer).
- **Fader Start over NMOS IS-07** (deviation D10): a cue-list player connects to an IS-07 event source (boolean or number) and starts, pauses or stops when a mixer fader opens or closes. Player menu «Fader Start» (address `ws://…`, source id, action on open and close, threshold), `PUT /api/v1/players/{id}/fader-start`, `GET /api/v1/fader-start` (connection status), `fader` in the state and the show. The value at connect is only the starting point. Not done: registration as an IS-07 receiver in IS-04/IS-05 (the node library only knows the MXL transport). New dependencies: tokio-tungstenite and futures-util.

## [0.3.0] - 2026-12-13

### Added
- New screenshots (pan curve, surround pan popup, control surface dialog) and all others renewed; README and both manuals show them.
- **Repeat list** for cue-list players: when the last cue ends on its own (not a looping cue, not stopped), the first cue starts again (after the wait of the last cue); Go on the last cue sets the standby back to the first. Player menu entry «Repeat list» (✓ when on); `PUT /api/v1/players/{id}/repeat {"on":true}` (edit mode), `repeat` in the player state and in the show.
- **Layer start delay** (`offset_ms` in the layer, 0 to 3600 s): the layer starts that long after the start of the cue, silence in front of it (the cue gets longer by that time). Waveform editor: field «Start delay (ms)». **Split at cursor** in the editor cuts a layer of a cue-list player into two cues at the cursor (the second cue is named «<name> 2», a level curve is cut with its value at the cut on both sides).
- New screenshots in the README (header bar on the left, meter bridge on the right, Main LTC, level curve editor).
- Manual: the real icons of the UI as images (`docs/icons/`), a German version `docs/manual.de.md`, and the sections for the waveform editor, Main LTC and LTC mute. German texts for the level curve in the editor.
- **Level curve** (gain envelope) per layer: points with a level in dB (−∞ to +12 dB); between two points the level moves in a straight line in dB, before the first and after the last point it keeps the value of that point. It acts on top of the level and the fades. Layer field `env: [{frame, db}]` (frames in the played range, at most 64, in time order). Web UI: «Level curve» in the waveform editor (click adds a point, drag moves it, double-click deletes it). The preview in the editor does not play the curve yet.
- **Pan curve** per layer for stereo outputs (`balance` points, −1 left … 1 right): the position moves in a straight line between the points; mono layers use constant-power panning, stereo layers a balance. Edited in the waveform editor next to the level curve; split at cursor cuts it too.
- **Surround pan curve in the waveform editor**: on outputs with 3, 6, 8, 10 or 12 channels the pan curve sets the `pan` key points (azimuth over time); a click on a point opens a popup with the speaker ring (azimuth, height, spread, divergence, LFE) for exactly this point. Needs panning switched on for the player. Split at cursor cuts the points too. The labels of the curves are readable in the light theme now.
- **Control surface (Fairlight console) API**: per player «Control surface» in the player menu (on/off, display name up to 24 characters, position), `PUT /api/v1/players/{id}/panel`, `GET /api/v1/panel/players` (the offered players in console order) and `GET /api/v1/panel/players/{id}/cues` (cues or pads with state `idle`/`standby`/`playing`/`paused`, position and length, for the console display). Briefing for implementers: `docs/panel-api.md`.
- **Several consoles**: per player the consoles that see it (`surfaces`, names); a console asks with `?surface=<name>` and only gets its players, the others answer 404.
- **LTC mute**: `PUT /api/v1/ltc-mute {"on":true|false}` silences the Main LTC output (the generator and the timecode keep running); also in show mode; `ltc_mute` in the state. Web UI: the left bar has a button «LTC mute» under Panic (only when a Main LTC exists), and the Monitor button moved there, bigger.
- **Main LTC** (deviation D9): one shared LTC output (`main/ltc`, «Main LTC», own meter frame) that players can use instead of an own LTC output. Chosen in the wizard step «Timecode» and in the Timecode dialog (own LTC, main LTC or none; changing it needs the player stopped). The player that started last drives the generator; all players on it need the same frame rate. API: `PUT /outputs` accepts the entry `{"key":"main/ltc","kind":"ltc","ltc":<generator>}` without `player`; `PUT /players/{id}/timecode` with `output` `main/ltc` and that generator.
- LTC delay: a player's timecode in follow mode can run 0–600 s behind the cue (`delay_ms` in the timecode API, field «Delay (s)» in the wizard and the Timecode dialog). At the cue start the LTC shows the start value minus the delay (hours wrap at 24) and reaches the start value after the delay.

### Fixed
- Web UI: the big time display no longer runs into the timecode box on narrow player cards; it scales with the card.

### Changed
- Web UI: the player buttons Rename, Outputs, Panning, Timecode, Web page and Delete are in a menu behind three dots on every card (cue-list player, cartwall, stream player). Monitor and Live mute stay on the card.

## [0.2.0] - 2026-12-13

### Changed
- **Outputs belong to exactly one player** (deviation D8). You create them with the player (wizard step «Outputs») or with the **Outputs** button of the player. The kind (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC) fixes the channel count; the name is fixed: `<player name> <kind>`, numbered when a player has several of one kind. A layer, pad, stream or timecode can only use outputs of its own player; there is no routing in the player, the audio mixer mixes. The global «Outputs / Apply» dialog is gone. Renaming a player renames its outputs; deleting a player removes them. Old shows and `outputs.json` are migrated when loaded (the first user keeps the output and its NMOS ids, the other players get an own copy with a new key, unused outputs are dropped, so **NMOS senders of a shared output change for the second player**).
- API: `GET`/`PUT /outputs` carry `player` and `kind` (see `docs/api.md`); `PUT` needs the complete list; entries without `key` are new.
- Web UI (desktop, 901 px and wider): the header is a slim bar on the left with the name «aPlay», Edit/Show, Panic and the icon buttons stacked; the meter bridge is a column on the right (a frame per player, vertical bars; as wide as the widest output needs, at most 12 meters in a line). The players get the full height. Narrow screens keep the menu button and the bridge at the bottom.
- Meter bridge: the channels of multichannel outputs carry their names (3: L R C; 6: L R C LFE Ls Rs; 8: L R C LFE Lss Rss Lrs Rrs; 10 and 12 with Ltf Rtf Ltr Rtr); other channel counts stay numbered.
- Meter bridge: no «Not used» frame any more; an output that no player uses has no meter.
- Monitor: while you listen, a volume slider appears next to the headphones button. It sets the volume in this browser only and is remembered there.
- Learn is a piano keyboard icon (a bit larger). New `docs/manual.md`: what every symbol and colour of the UI means.
- The Monitor button of every player is a headphones icon (the number of listeners stays next to it); Learn has a keyboard-and-music icon.
- The cue list puts the running cue in the second place (the cue before it on top) when that and the next cue fit in the list; with less room the running cue is on top. The next cue is always in view.
- Header: the buttons (Library, Monitor, Downmix, Learn, Controls, Waveform, Export show, Load show, Outputs / Apply, + Player) are icons from the open-source set Lucide (ISC); the name stays as tooltip and shows in the menu of small screens. Controls has a gear. The language switch (EN/DE) moved into the Controls dialog, so the header fits one row.
- The symbols for loop, solo, auto-continue and auto-follow sit at the end of the grey line of a cue (after the layers and outputs).

### Added
- Cue end behaviour per cue (cue-list players): **Auto-Continue** (the next cue starts together with this one), **Auto-Follow** (the next cue starts when this one has ended), each with a wait in seconds, **Loop** and **Solo** (the cues that run stop with a 50 ms fade when this one starts). API: `after` (`stop`, `continue`, `follow`), `after_wait_ms`, `looping`, `solo` on each cue. Symbols in the cue row, controls in the open cue. A stop, a panic or a solo cancels cues that are waiting to start.
- The cue list scrolls so that the running cue is on top and the next one stays in view (in edit mode too, but not while a cue is open for editing or a field has the focus).
- Meter bridge: every player has its frame, so a cartwall and a stream player show their outputs too (an output that several players use is shown in each of their frames). A stream player also shows the level of its own audio.
- Stream player: level bars (left and right) on the card; `stream.peak_db` in state and tick.
- Web UI: the last seconds of a running track are shown in colour. With 5 s or less left the position bar, the big clock and the Cartwall tile turn orange, with 2 s or less red. Paused cues and looping pads are not coloured.

### Fixed
- Web UI: a running player kept the green running colour on its top bar instead of its player colour, so it no longer matched the colour of its meter frame. The top bar now always shows the player colour.

### Changed
- Release workflow: if the GitHub release for the tag already exists (made by hand in the browser), the job attaches the files and the notes to it instead of failing.
- Names removed from the plan; the maintainer in the Companion manifest is the GitHub user `reckja`.
- README: screenshots of the web UI (`docs/screenshots/`, demo data). The own page of a stream player shows only Play, Stop and the level (no URL, output or buffer fields); the Stop button of a stream player is red, not blue with red text.

## [0.1.0] - 2026-12-12

First release for the platform: multi-track cue-list and cartwall players on MXL audio flows with NMOS IS-04/IS-05, edit and show mode, web UI (English and German), own web page per player, stream player, open API. Reviewed against the specification and run in the platform lab; the findings of that review are fixed below. Not yet tried on real audio hardware.

### Fixed
- Security: the page password hash is never output (not in `GET /api/v1/show`, the configuration export or the package); loading a show keeps the hash of the player with the same id. The login cookie is now an HMAC with a secret of the running process (before: a hash of the stored hash, which anyone who could read the show could forge). A restart logs everyone out.
- An output key that was removed can no longer come back with another channel count or LTC flag (the flow and sender ids hang on the key): every used key is kept in `output-keys.json` in the state directory, also across restarts.
- A cue is checked against the file it plays now (range and channels), and the audio thread refuses a cue that does not fit (before: a replaced file could make the audio thread panic). A library file that cues use cannot be replaced by an upload (`409`).
- `/livez` answers 503 when the audio thread has produced no block for 3 s.
- Clock jumped back: the audio thread no longer sleeps until the old time (silence as long as the jump), it re-synchronises (`audio_clock_jumps_total`). After a stall it writes silence for the missed blocks (at most the last second), so that readers do not hear old audio from the ring.
- ZIP import: limits for one unpacked file (4 GiB) and all together (32 GiB), counted while unpacking; `config.json` limited while reading.
- Release workflow: attaches `deploy/k8s/audio-player.yaml`, `deploy/compose/audio-player.yaml` and the new `deploy/monitoring/servicemonitor.yaml` (and fails when one is missing); the k8s example has a `Service`.
- Repository: `docs/anfragen-an-mxl-stack.md` removed (names, requests to a person), names removed from the plan, `tests/data/README.md` says where the test files come from. The stream player and the API documentation say that the player opens any URL from the server's network position.

### Changed
- Each player card shows how many own web pages of that player are open (`⌂ 2`, next to the Monitor listeners; tick field `viewers`; the pages name their player in the WebSocket URL `?page=<id>`). Live mute is bright red when on, and the card gets a red outline.
- Web UI on a desktop screen (at least 1101 x 820 px): players and cartwalls sit in fixed fields that fill the work area, so nothing scrolls on Full HD (cue lists scroll inside their field; with more fields than fit the player area scrolls, not the page). Cue-list players share the upper rows, cartwalls get the row below. Smaller screens keep the flowing layout. The header is one row and `+ Player` moved into it.
- Cartwall: header, bank tabs and bank settings (Rename, Rows, Columns, Delete bank) share one line in the fixed layout, so the pads get more height.
- Show mode: the header buttons Library, Downmix, Controls and Export show are greyed out like Learn and Load show, because they are edit-only.
- Clicking the position bar of a paused player jumps there and stays paused (Play continues). The Controls dialog has a switch (stored in the browser) to start playing at once instead.
- The library is an overlay on the left that closes when you press outside; `Pin` docks it next to the players (stored in the browser).
- Meters are grouped in one frame per player, tinted with the player's colour; an output goes into the frame of its first player (dots mark the other players that use it), unused outputs into a plain frame.

### Added
- Stream player (`kind: stream`): plays an internet stream (web radio, Icecast, Shoutcast, HTTP) from one URL to one output. MP3, AAC, Ogg Vorbis, FLAC and PCM (WAV with known or open length, raw `audio/L16`, `audio/L24`, `audio/L8`), any rate converted to 48 kHz, buffer before the start (default 2 s), 50 ms fade when the buffer runs dry, «stream missing» with the reason and a quick fade-out when the connection drops, automatic reconnect (1, 2, 4, 5 s), level (also in show mode and on the own page), Live mute and Monitor, up to 16 streams. API `PUT /players/{id}/stream` and `/stream/level`, state and tick field `stream`; wizard entry, English and German UI, tests with a local radio server, SPECIFICATION.md «Stream-Player».
- Own web page per player (`GET /player/<id>`): the web UI in a single-field mode that only operates that player (GO, Play, Pause, Stop, cue selection, click in the position bar, Monitor, live mute; cartwall pads and banks; keyboard shortcuts). Per player in edit mode («Web» button, `PUT /api/v1/players/{id}/web`): switch it off (404), set a password (one per page, PBKDF2-HMAC-SHA256 hash in `show.json`, login cookie), give it an own port from 1024. An own port serves only that page and the calls it needs (the state and the WebSocket reduced to the player, its transport, library list, monitor); with a password the login replaces `API_TOKEN` there. English and German, tests, SPECIFICATION.md «Eigene Webseite pro Player».
- Routing display (V9): under each output meter the web UI shows the receivers that are connected to its sender ("→ Mixer In 1"), read from the registry's Query API every 3 s (`GET /api/v1/routing`, WebSocket message `routing`, `docs/api.md`). Without a registry nothing is shown; when the registry cannot be reached the UI says "Routing unknown". Tested against an nmos-cpp registry built from source.
- Web UI banner when the kernel TAI offset is not 37 s (the UI reads `timing_trusted` from `/readyz` at every connect), English and German.
- README: all settings in one table with the real defaults (V1). Acceptance table V1 to V14 in `IMPLEMENTATION_PLAN.md`.
- Real time and resources (V12): the audio thread is pinned to a CPU from the process's own affinity mask (a whole core with its SMT siblings when possible, otherwise the highest CPU; no pinning with one CPU), all other threads stay off that core; `CAP_SYS_NICE` is raised from permitted to effective (`capget`/`capset`) before the audio thread is set to SCHED_FIFO, with a warning and `realtime` 0 as fallback. Metrics `audio_cpu` and `cpu_pinned`. Compose example with `read_only` and `tmpfs`, Kubernetes example `deploy/k8s/audio-player.yaml` (Guaranteed QoS, non-root, read-only root, `SYS_NICE`), README section «Real time and resources».
- Preload check for the Show mode against the container memory limit (cgroup v2, v1, else `MemTotal`) minus the new setting `PRELOAD_RESERVE_MB` (default 512; name and default proposed). `PUT /api/v1/mode` to `show` reports missing and unsupported files and too little memory with `409` and the details, and decodes all files before the mode is released; `GET /api/v1/preload` gives the estimate (edit and show mode). The web UI shows a dialog with MB numbers and the files (English and German).
- Metrics: `preload_bytes`, `memory_limit_bytes`, `show_mode`, `player_state{player,state}`, `sender_enabled{output}` (IS-05 `master_enable`), `errors_total{cause="preload_refused"}`; label values are escaped. `buffer_fill` is not exported (no queue to measure; see `audio_late_blocks_total`).
- Clean shutdown: a long blocking job (analysis, decoding) or a stalled upload no longer delays the exit beyond `SHUTDOWN_TIMEOUT_S`; tests with a stalled upload and a fake MediaMTX child.
- IS-05: `master_enable: false` on a sender is reported (IS-04 `subscription.active`, IS-05 `/active`, metric `sender_enabled`) and logged; the audio engine and the flow keep running.
- Configuration export and import (V10): `GET /api/v1/config/export` returns one JSON document (format `mxl-audio-player-config`, version 1) with outputs, players, cues, banks and the files in use with name, size and SHA-256; `POST /api/v1/config/import` restores it like an Apply and reports missing or changed files with 409 (`missing`, `mismatch`) without changing anything (`?ignore_checksum=1` accepts changed files; the old bare show is accepted too). ZIP package: `GET /api/v1/config/package` (the JSON and all audio files unchanged, streamed) and `POST /api/v1/config/package` (files already present with the same checksum are skipped, a same-name file with other content is a 409 `conflicts` or, with `?on_conflict=rename`, stored under a free name; zip-slip and more than 10000 entries are refused). Edit mode only. Web UI: export dialog (JSON or ZIP) and «Load show» for both.
- Uploads (V11): files go to a hidden `.uploads` directory in the library and move into place only after the analysis; a broken or aborted upload leaves nothing. Chunked uploads with `Content-Range` on `PUT /api/v1/library/{name}` (202 per chunk, 409 with the received size for resuming, `GET /api/v1/uploads/{name}`); the web UI sends 8 MiB chunks with three retries and resumes. Stale uploads are removed at start. `docs/state.md` lists the files to back up.
- Web UI theme: light, dark and automatic (follows the system setting live), switch in the header next to the language switch, stored in the browser (`mxl-theme`), set before the first paint. The UI is now responsive from phones (360 px) to 2560 px monitors: header menu and library drawer on narrow screens, one-column players, bottom-sheet dialogs, scrolling cartwall grid, 44 px touch targets on touch devices, safe-area insets, touch reordering of cues by the grip. Widgets: `theme=auto` (default, follows `prefers-color-scheme`) besides `dark`, `light` and `transparent`.
- RF64 and BW64 WAV files (data over 4 GB or a 64-bit header) are read like normal WAV files: the size comes from the `ds64` chunk, a file cut off by a dead recorder plays up to where it ends, 16/24/32 bit integer and 32/64 bit float, also in the iXML track names. Broadcast WAV `bext` chunk (description, originator, date, time, time reference, version) in the library listing as `bext` (`null` when absent). Note: files are decoded into RAM as before, so a 4 GB file needs about twice that as 32-bit float.
- The web UI is English by default and can be switched to German with the `EN | DE` control in the header (stored in the browser, default from the browser language, switches live without reload). Widgets take an optional `lang=en|de` parameter.
- `docs/api.md` (English): documentation of the open REST and WebSocket API (access and token, modes, state, WebSocket messages, transport, configuration, library, preview and monitor, widgets, example for a bridge, stability promise).
- Bitfocus Companion module in `companion-module-mxl-audio-player/` (MIT): actions for transport, cue selection, cartwall pads (press, release, trigger), live mute, mode and Panic; feedbacks for player state, standby and playing cue, playing pad, live mute and show mode; variables per player (state, cue, position, remaining, timecode); presets for transport and every pad with its label and colour. It follows the server over WebSocket with reconnect and sends the API token when configured.
- Widgets for operator screens: `GET /widgets` lists them (id, title, JSON-Schema of the parameters, minimum size, version), `GET /widget/{id}?…&theme=dark|light|transparent` serves one without the app frame: `transport` (`player`), `cartwall` (`bank` from 1, optional `player`), `meters` (`player` or `outputs`), `playlist` (`player`), `timecode` (`player`). Wrong or missing parameters give 400, an unknown id 404. `Content-Security-Policy: frame-ancestors` comes from `WIDGET_FRAME_ANCESTORS` (no `X-Frame-Options`); CORS on `/widgets` only for the origins named there (`Vary: Origin`), other methods give 405 with `Allow: GET`. The page follows the server state over WebSocket with reconnect and an offline overlay, has touch targets of at least 44 px, no Panic and no login dialog (a token in the browser session is used), and tells the embedding page with `postMessage` (`widget-ready`, `widget-size`).
- Library button «Spuren» for files with more than two channels: a dialog distributes the channels over layers and outputs of one new cue (for example 1-6 to the 5.1 output, 7-8 to the stereo backing, 9 to the click), with a suggestion by output size, the iXML track names shown and a note about channels left over.
- Surround panning per player (off, static, over time) with the values of the mixer's surround panner: azimuth, elevation (5.1.4 and 7.1.4), spread, divergence, LFE and LFE only. A mono or stereo layer is placed on the speaker ring of a 3, 6, 8, 10 or 12 channel output with constant power and moves linearly between key points over the clip, in the same block as the layer. `PUT /api/v1/players/{id}/panning`, `pan` key points on a layer. Web UI: question in the new-player wizard, «Pan» button on the player, a dialog like the mixer's (ring, puck, height, spread, divergence, LFE, time axis with key points).
- Monitor (listening to the live playback): button «Monitor» per player or cartwall and one for the whole browser window. Normal Play sounds on the outputs and in the browser. The audio thread writes a stereo downmix of each monitored player (after layer level and mute, before the output routing) into a ring; a hub thread mixes, for each listening browser, the players it asked for; the stream goes out as Opus through MediaMTX and WHEP like the preview. Several browsers can listen at once; the header shows how many listen now and every player how many listen to it. `PUT`/`DELETE /api/v1/monitor/{session}`, `GET /api/v1/monitor`. For listening only: tens of milliseconds behind the outputs.
- «Live stumm» per player: the player's voices stay off the outputs and are still monitored (rehearsal, check before the cue goes out). `PUT /api/v1/players/{id}/live-mute`; works in show mode, shown in red on the card, always off after a restart and not part of the show.
- Downmix for the monitor in the format of the platform's audio mixer: a preset (`id`, `name`, `normalise`, `rules`, `matrices` with `from`, `to` and `gains_db[output][input]`, muted as `"-inf"`), so a preset exported from the mixer loads as it is; the whole mixer settings (`presets`, `settings.downmix_set`) are read, too. The monitor uses the matrices into stereo; formats without a matrix use the ITU-R BS.775 reference (centre and surrounds at -3 dB, LFE left out). `GET`/`PUT`/`DELETE /api/v1/downmix`, kept in `STATE_DIR/downmix.json`, button «Downmix» (import, export, back to the reference). Channel orders: mono M; stereo L R; 3.0 L R C; 5.1 L R C LFE Ls Rs; 7.1 L R C LFE Lss Rss Lrs Rrs; 5.1.4 L R C LFE Ls Rs Ltf Rtf Ltr Rtr; 7.1.4 L R C LFE Lss Rss Lrs Rrs Ltf Rtf Ltr Rtr (confirmed with the mixer's table).
- Broadcast WAV and polyphonic files: a layer can play chosen file channels in a chosen order (`channels` in the layer, 0-based in the API, «Kanäle» field in the web UI, e.g. `1-6` or `7,8`; a mono channel twice, `[0,0]`, feeds a stereo output). One 5.1 + stereo + click file becomes three layers on three outputs. The library lists iXML track names (`tracks`) of files with more than two channels and the UI shows them next to the field.
- Player colours: each player has a colour (cards, output labels and meters in the meter bridge show it; an output shared by several players shows one dot per player).
- Media library reads FLAC, MP3, AAC (also .m4a) and Ogg Vorbis besides WAV (symphonia). Files that are not 48 kHz are converted when loaded, with an own windowed-sinc polyphase resampler (error below -80 dB in the tests, aliasing removed when downsampling), so the show never resamples live; such files are no longer refused. The library lists the length of the 48 kHz clip (what cues and ranges count in) and marks converted files («44.1 → 48 kHz»); upload accepts all of these formats.
- MIDI and keyboard control in the browser with learn mode (Web MIDI, Chrome and Edge): button «Learn» (edit mode), click a control (Go, Play, Pause, Stop, next or previous cue, play or select a cue, cartwall tile, Panic, mode, level and mute of a layer), then press the key or move the controller. Mappings are listed, deletable, exported and imported as JSON (`mxl-audio-player-controls`, same control shape as the mixer's file, other targets), kept per browser profile and not in the show. Double assignments are reported before they are replaced. Mappings work in show mode, learning and changing is locked there. Pads and toggles light up on devices with a note or CC output on the same port. Gate tiles follow press and release.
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
