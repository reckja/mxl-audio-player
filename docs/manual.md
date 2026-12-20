# Manual: symbols and colours

This page explains the symbols and colours of the web UI. Every symbol also has a tooltip: hold the pointer over it. On small screens the header buttons sit behind the menu button and show their names there. The icons of the header are from [Lucide](https://lucide.dev) (ISC licence, see `THIRD_PARTY_NOTICES.md`). A German version is in [manual.de.md](manual.de.md).

## Header (left bar on wide screens)

On screens 901 px wide or more the header is a slim bar on the left: the name aPlay (the full name MXL Audio Player is its tooltip), Edit/Show, Panic, the Monitor and LTC mute buttons, then the icon buttons one below the other. Narrow screens use the menu button. The round arrow button below the name widens the bar so that every button shows its label (and narrows it again); the browser remembers the choice. On phones and small tablets the bar stays as it is.

| Symbol | Name | What it does |
| --- | --- | --- |
| **Edit / Show** | Mode | Edit: set up players, cues, outputs. Show: structure locked, files in RAM, safe for the performance |
| **PANIC** | Panic | Tap twice: stops everything with a short fade |
| <img src="icons/monitor.svg" width="26" height="26" alt=""> Headphones | Monitor | Listen in this browser to everything the players play live. While you listen, a slider next to it sets the volume of this browser (not of the outputs) |
| **System load** | CPU, RAM, Audio | Three small bars under the headphones (side bar only): CPU and memory of the container and the load of the audio thread (the longest block of the last second). Amber from 70 %, red from 90 %; the tooltip has the numbers, the late blocks since the start and the audio held in RAM for the cues |
| **LTC mute** | LTC mute | Silences the Main LTC output; the timecode keeps running (only there when a Main LTC exists). Red while muted |
| 🟢 Green dot | Connection | The browser is connected to the server (red or grey: not connected) |
| <img src="icons/library.svg" width="20" height="20" alt=""> Books | Library | The media library: upload, search, drag files onto cues and pads |
| <img src="icons/downmix.svg" width="20" height="20" alt=""> Merge arrows | Downmix | Stereo downmix for the monitor: view and edit the matrices, import or export a preset from the mixer |
| <img src="icons/learn.svg" width="20" height="20" alt=""> Piano keyboard | Learn | Assign MIDI notes, faders, RTP-MIDI, OSC messages and computer keys: click a control in the UI, then press a key or move a fader (Edit mode) |
| <img src="icons/controls.svg" width="20" height="20" alt=""> Gear | Controls | Language (EN or DE), the list of MIDI, OSC and keyboard assignments, which network inputs (RTP-MIDI, OSC) the server listens on, the running version (with a Copy button; also shown when you hover «aPlay»), import, export |
| Book | Manual | Opens this manual in a new browser tab, in the language of the interface. The page is built into the server, also works in Show mode, has a contents sidebar and a full-text search (key `/`; Enter and Shift+Enter step through the hits, Esc clears), and has a link to download it as Markdown. To get a PDF, use *Print* in the browser and choose *Save as PDF* (the page has a print layout; a PDF file is not produced by the build) |
| <img src="icons/export.svg" width="20" height="20" alt=""> Document with down arrow | Export show | Save the show as a JSON file or as a ZIP package with the audio |
| <img src="icons/import.svg" width="20" height="20" alt=""> Document with up arrow | Load show | Load a show from a JSON file or a ZIP package (Edit mode, nothing may play) |
| <img src="icons/add-player.svg" width="20" height="20" alt=""> Plus in a circle | Player | Create a cue-list player, a cartwall or a stream player |
| <img src="icons/theme-auto.svg" width="20" height="20" alt=""> <img src="icons/theme-light.svg" width="20" height="20" alt=""> <img src="icons/theme-dark.svg" width="20" height="20" alt=""> Half circle, sun, moon | Theme | Automatic (system), light or dark |

![Controls dialog with the RTP-MIDI and OSC ports](screenshots/controls-dialog.png)

## Player card

The three dots <img src="icons/c-more.svg" width="16" height="16" alt=""> on the card open the player menu: Rename, Outputs, Panning, Timecode, Auto Continue and Repeat list (cue lists), Web page and Delete player. Monitor (headphones) and Live mute stay on the card. The menu opens downwards when there is room and upwards otherwise, it stays inside the window and scrolls when the window is very low; any menu closes with Esc or a click outside.

The **Outputs** entry of a player adds or removes its outputs (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC). Each output is an NMOS sender named after the player («Band Backing 5.1», «Band Backing Stereo 2»). A player only plays to its own outputs; the audio mixer mixes.

| Symbol | Name | What it does |
| --- | --- | --- |
| **Live mute** | Live mute | The player is taken off the outputs but stays audible in the monitor |
| <img src="icons/c-more.svg" width="16" height="16" alt=""> Three dots | Player menu | Rename, Outputs, Panning, Timecode, Web page, Delete player |
| <img src="icons/c-edit.svg" width="16" height="16" alt=""> Pencil | Rename | Rename the player (new names have at most 24 characters; longer names that already exist stay as they are). On a platform the labels of its outputs change with the name, and planned connections find their senders by label: the dialog warns when the player has outputs |
| <img src="icons/c-x.svg" width="16" height="16" alt=""> Cross | Delete | Delete the player or a cue (asks first) |
| **GO** | Go | Starts the standby cue and moves the standby to the next one |
| <img src="icons/c-prev.svg" width="16" height="16" alt=""> <img src="icons/c-play.svg" width="16" height="16" alt=""> <img src="icons/c-pause.svg" width="16" height="16" alt=""> <img src="icons/c-stop.svg" width="16" height="16" alt=""> <img src="icons/c-next.svg" width="16" height="16" alt=""> | Transport | Previous cue, play, pause, stop, next cue. Icons only at every width; the name is the tooltip. The five buttons share the width of the card evenly and are at least 44 px wide and high |

Badges: **Stopped**, **Running**, **Paused** show the state of the player. **Web · n** shows how many browsers have the own page open.

**Read-only view** (own page of one player, `/player/<id>`). A small «Read-only» button (eye) in the corner of the page makes this browser only watch while the app is in Show mode: GO, transport, cue and pad buttons, levels, the monitor and the keys do nothing here, the controls are dimmed and the button turns into a «READ-ONLY» badge (tap it to turn the option off). Positions, meters and times stay live. In Edit mode the option has no effect. The setting lives in the browser (default off) and exists only on the own pages, never in the main app. It is a convenience of the web page, not a lock: the server API stays open, and other browsers or controllers can still operate the player.

### Monitor (headphones): what it needs

The browser sets up the listening connection through the player's web port (`POST /api/v1/whep/…`), so a page behind a reverse proxy or an HTTPS front works. The audio itself travels over UDP (WebRTC): the UDP port `MEDIAMTX_ICE_UDP_PORT` (default `8209`) of the player must be reachable from the browser (in a container or pod: publish it, for example as `hostPort`), and `NMOS_HOST_ADDRESS` must be the address under which the browser reaches the host, because it is offered as the ICE candidate. If no sound arrives, the page shows after about 10 seconds a message that names the UDP port. The settings are in the README.

### Players from the platform configuration

When the platform starts the player with `PLAYERS_JSON` and no show is stored, the players and outputs of the list are there from the start. They are normal players and outputs: rename, change, add and remove as you like. Once a show is stored, the list is ignored.

### Pan, timecode, web page

- **Cue point (Play starts there, Stop returns there):** every click in the position bar sets the cue point at that place, whether the cue is stopped (standby cue, for example 2/3 or 20 s), running or paused (it also jumps there). The bar shows it, Play starts there and Stop always jumps back to the place clicked last instead of the start. While a cue plays, **Shift + click** sets the cue point without jumping. A click on a marker tick works like a click at that place. The cue point is forgotten when you select or play another cue (the first one then starts from the top again), change the cues, or when GO uses it; it is not stored in the show.
- **Mono file on a stereo output:** when you drop a mono file on a stereo output, the player asks: «Both channels» plays it on left and right (the layer gets the channels `1,1`), «Left only» plays it on the left only. 5.1 and other outputs are not asked.
- **Order of the players:** (edit mode) hold a player card at its top bar and drag it to the new place. On a touch screen press and hold the top bar for about a third of a second until the card turns pale, then move your finger (moving earlier scrolls the page). Only the order changes: it is stored in the show and is the same for everybody, in the state and on the control surface list. Nothing is processed differently.
- **Auto Continue:** (cue-list player) the cues follow each other by themselves: every cue set to «Like the player» that ends on its own is followed by the next one (after its wait). A cue set to «Stop» is a hold point and waits for Go. Off: every cue waits for Go. The icon next to the headphones lights up when it is on.
- **Repeat list:** (cue-list player) like the repeat of a CD player: when the last cue is over (it ends on its own, or Go was pressed on it) the standby goes back to the first cue. It does not start anything by itself; with Auto Continue on the first cue follows the last one and the list runs endlessly. The icon next to the headphones lights up when it is on. Both switches are changed in edit mode.
- **Control surface:** shows the player on the Fairlight console (or another control surface): on or off, a short display name (up to 24 characters), the position in the console's list and the consoles that see and operate the player (names; empty = all). The console reads the list and the cues of these players through the API (`docs/panel-api.md`).
- **Fader Start of a pad:** in the pad settings under *Advanced*, button **Fader Start …**. The same sources as for a player (NMOS IS-07 or TSL tally); when the fader opens the pad starts (or nothing), when it closes the instances the fader started fade out (with the pad's fade-out time), stop at once or keep playing. Set **On repeated press** to **Overlay** and every opening of the fader (and every press) adds a new instance on top of the running ones, like applause that gets fuller; up to 16 instances, then the oldest fades out. A pad you started by hand plays on when the fader closes. Pads and players that use the same source share one connection. There is no limiter: many overlays are louder, leave headroom in the mixer.
- **Fader Start:** (cue-list player) the player follows a mixer fader. Source: an NMOS IS-07 event source (address `ws://…`, source id) or TSL UMD tally 3.1/5.0 (port, screen, display index, lamp, colour; the mixer sends to the player). Then: what happens when the fader opens (play the standby cue, Go, nothing) and closes (stop, pause, nothing). The dialog shows whether the connection stands and whether the fader is open. At connect nothing starts by itself.

![Fader Start dialog](screenshots/fader-start.png)


![Control surface dialog](screenshots/control-surface.png)

- **Pan:** panning of the player: off, fixed position or over time.
- **Timecode start per cue and tile:** with a timecode that follows playback, every cue (cue settings, field «Timecode start») and every tile (tile settings) can start the timecode at its own value, for example `10:00:00:00` for cue 1 and `11:00:00:00` for cue 2. Empty: the start value of the player. If two cues have the same start value, they get a ⚠ and a note. Nothing is blocked.
- **Timecode (TC):** the timecode and LTC of this player. It is sent on an **own LTC output** or on the **Main LTC**, an output shared by all players (own frame in the meter bridge). Players on the Main LTC share one generator: the one that started last drives it, and all need the same frame rate. Mixing several LTC signals does not work, so there is always exactly one timecode value on the Main LTC.
- **Delay (s):** in mode *Follows playback* the LTC runs that many seconds behind the cue (0 to 600). It starts at the start value minus the delay and reaches the start value after the delay.
- **Web:** own web page of the player: on or off, port, password.

## Cue row (cue-list player)

| Symbol | Meaning |
| --- | --- |
| <img src="icons/c-grip.svg" width="16" height="16" alt=""> Six dots | Drag to change the order (Edit mode) |
| Number | Position of the cue in the list |
| Second grey line | Number of layers and the outputs they play to |
| <img src="icons/c-play.svg" width="16" height="16" alt=""> Play triangle | Play this cue now (without moving the standby). While the cue runs or is paused it is a <img src="icons/c-stop.svg" width="16" height="16" alt=""> stop square: a click stops only this cue, the others play on |
| <img src="icons/c-edit.svg" width="16" height="16" alt=""> Pencil | (Edit mode only; hidden in Show mode.) Open the cue popup: the cue fields at the top, below them all layers. The layer you edit is big (the waveform editor sits right in it, no second window; unsaved changes are kept until «Save» or «Revert», and switching layer or closing asks before they are thrown away), the others are slim rows (click the number or the strip to edit one). Drag a layer by its six dots to reorder; «+ Layer» adds one. Changes are saved at once, «Done» or Esc closes. The popup fills the browser window and scrolls inside |
| <img src="icons/c-wave.svg" width="16" height="16" alt=""> Waveform / Edit | Open the waveform editor of the layer: range, fades, level, level curve, normalize |
| **Standby** (blue) | The cue that starts with the next Go |
| **Running** (green) | The cue plays now. The fill shows the position |
| **Pause** (orange) | The cue is paused |

![Cue popup with the Advanced section open](screenshots/cue-popup.png)

### Import from ZIP

The ⋮ menu of a cue-list player has **Import from ZIP …** (Edit mode, player stopped). Choose a ZIP: the audio files are stored in a library folder named like the ZIP (a single outer folder in the ZIP is left out; files with the same name and content are reused, other content gets a free name). The cues are appended to the list or replace it; a switch adds audio files that the list does not name.

An optional `audio-files.csv` in the ZIP gives the order and the names:

```
Number,Type,Name,File Target
1,audio,Intro,audio/intro.wav
,section,Break,
2,audio,"Song, live",audio/song.wav
```

One cue per row with a file, named by `Name` (empty: the file name). Rows without a file target and rows whose `Type` is not `audio` are skipped; the same file in several rows is stored once and used by every cue. The target is found by path, without regard to case, by the end of the path or by file name; names the ZIP does not hold are listed in the result. Without the CSV every audio file becomes a cue, in natural order (`2 …` before `10 …`). Each cue plays on the first output of the player that fits; a mono file on a stereo output plays on both sides. Afterwards a summary shows what was added and what was left out. The same is available as `POST /api/v1/players/{id}/import-zip` (see the API document).

### Save memory

In Show mode all cues of a player are decoded in memory. For long shows the player menu (⋮) has **Save memory …** (Edit mode; off by default): with it only a window of cues stays in memory, by default three (the standby cue and the two after it; with Repeat the window wraps round to the start), plus the running cues and the cue after each. While you play, the next cues are decoded in the background and the ones behind the window are let go. The check when you switch to Show mode counts only the window, so a show that is larger than the memory still passes (the other files must exist). A small chip on the player card shows that the option is on.

If you jump to a cue that is not in memory yet, its row shows **Loading …** and it starts as soon as it is ready; with Go on a cue inside the window nothing changes. If a file cannot be decoded the wait ends and the state carries the error. Players without the option are not touched.

### Log

The **Log** button in the left bar opens the as-run log (off by default). With «Record the log» on, every start, stop by hand, natural end and panic of a cue or pad is written with date and time, timecode, player, cue, file names and what triggered it (screen, API, fader, automatic, MIDI, key, or a name sent by a control surface in the `X-Source` header). «Only log in Show mode» (on by default) writes only while the program is in Show mode, so rehearsing and testing in Edit mode leaves no entries; the dialog then says «Waiting for Show mode» until you switch. The dialog sets how many days are kept (30), the size limit (50 MB, the oldest days go first) and the free space below which writing stops (100 MB), so the log can never fill the disk; if a limit is reached the log pauses and says so. You can download today, the last 7 days or everything as CSV, or everything as JSON, show a list filtered by player and date, and delete the log (Edit mode, asks first). «Warnings and errors» shows the last messages of the program. The log is kept in the state folder and is not part of the saved show.

### What happens at the end of a cue

The symbols stand at the end of the grey line of the cue. They are set in the open cue: **Before this cue** (start at once, or on the next beat, bar or marker of the running cue), **After this cue**, «When stopped by hand: continue with the next cue», **Solo** and **Loop**. Beside the existing symbols a down arrow means «continue with the next cue when stopped by hand», a stop sign means «Stop: the next cue waits for GO», and a grid means start on beat, bar or marker. A cue with all default values shows no symbol. **Timecode start** sits at the top, next to «Delete cue».

| Symbol | Setting | What it does |
| --- | --- | --- |
| (no symbol) | Like the player | Follows the Auto Continue switch of the player: off, the next cue waits for Go; on, it starts when this one has ended |
| (no symbol) | Stop | A hold point: the next cue waits for Go, also with Auto Continue |
| <img src="icons/c-cont.svg" width="16" height="16" alt=""> Two arrows down | Auto-Continue | The next cue starts together with this one, after the wait if one is set (for example `+1.5 s`) |
| <img src="icons/c-follow.svg" width="16" height="16" alt=""> Arrow that turns to the right | Auto-Follow | The next cue starts when this one has ended, after the wait if one is set |
| <img src="icons/c-loop.svg" width="16" height="16" alt=""> Two arrows in a loop | Loop | The cue plays again and again until it is stopped. A looping cue cannot have Auto-Follow |
| <img src="icons/c-solo.svg" width="16" height="16" alt=""> Circle with a dot | Solo | When this cue starts, the cues that run stop with a 50 ms fade |

The open cue also has **Start**: «At once» (default), or «On the next beat / bar / marker of the running cue». If another cue of the player plays and the first file of that cue has a beat grid (or markers), this cue starts exactly on its next beat, bar or marker, sample-accurate. With no running cue, no grid or markers, a looping or paused running cue, or a place more than 30 s away it starts at once. Not for live music.

With a Start on a beat, bar or marker the open cue also shows **Running cue** and **Hand-over fade**. By default the running cue ends exactly on the frame where this cue starts (a hand-over: the outro of the same song takes over), with a 2 ms fade against a click; a hard cut (0 ms), a short 20 ms fade or the fade-out of the running cue can be chosen, or the running cue can play on. A cue that was ended by a hand-over does not start its own follower.

**Master layer.** The top layer of a cue is its master (marked «Master» when the cue has several layers; drag the layers to change which one is on top). The beat grid and the markers that «Start on the next beat / bar / marker» uses come from the master's file. The cue ends with its longest layer. A lower layer that runs longer than the master shows a hint «This layer is longer than the master (+x s)» with the button «Set Out to master end» (Out is set so that the layer ends together with the master), and the waveform editor marks where the master ends with a «Master» line; nothing is cut and saving is never blocked. All layers start together with the cue; a layer's start delay (default 0) lets it begin later. In and Out only trim the audio file of that layer (silence at the start or end) and never follow another layer.

**Advanced** sections: rarely used fields are folded away so that the dialogs stay short. They are in the pad settings (Group, fades, Timecode start) and in Fader Start (the IS-07 number threshold, the TSL screen, display index, lamp and colour). A section opens by itself when one of its fields has a value other than the default; otherwise the browser remembers whether you left it open.

The open cue also has **When stopped by hand: continue with the next cue**: after a Stop by hand (button, console, Fader Start closing; not Panic) the standby moves to the next cue, which does not start by itself.

Automatic starts are timed about every 100 ms, not on the sample. A stop, a panic or a solo cancels cues that are waiting to start. A paused player starts nothing by itself.

### Colours of the time display

While a track runs, the position bar, the big clock and the cartwall tile are green. With **5 s or less** left they turn **orange**, with **2 s or less red**. Paused cues and looping pads keep their colour. The big clock is never wider than its card, so it does not run into the timecode box.

### Scrolling

The list scrolls so that the running cue is in the second place and the next cue stays in view. With little room the running cue is on top. It does not scroll while a cue is open for editing.

## Routing matrix (server)

A layer can send every channel of its file to any channel of any output of the player, each with its own level in dB. One layer can feed several outputs at once and stays sample-aligned. This replaces the simple channel choice, the surround pan and the stereo pan curve of that layer. In the cue popup, the big layer has a button «Routing …». It turns the current output and channels into equivalent cells and shows the **channel list**: one row per file channel with its waveform, its targets (output · channel and a level in dB, remove with the cross) and the menu «+ Target», which lists all outputs of the player with their channels. A channel can have several targets (a mono file to L and R, or to two outputs). **Matrix …** opens the expert view: the file channels are the rows, all outputs of the player the columns, grouped by output (a click on the group name collapses it). A click on a cell switches it on (0 dB) or off; double-click, or typing a number, and the mouse wheel (Shift: coarser) set the level. The preset menu (1:1, ITU 5.1, Film 5.1 for files in the order L C R Ls Rs LFE, Mono → Stereo, Stereo → Mono) and «1:1» fill the cells of the output chosen next to it; «Done» saves. **Clear routing** returns to one output with the channel field. A layer needs at least one cell. The API is described in `docs/api.md` (`routing` of a layer, `POST /api/v1/routing/preset`).

![Channel list of a layer with routing](screenshots/routing-channels.png)

![Routing matrix: file channels as rows, all outputs of the player as columns](screenshots/routing-matrix.png)

## Waveform editor

It sits in the cue popup, inside the big layer (in show mode it is not shown). The level box shows the peak and the integrated loudness (LUFS) of the whole file, both after the layer's level. The file itself is never changed.

![Level curve](screenshots/editor-level-curve.png)

![Pan curve](screenshots/editor-pan-curve.png)

![Surround pan of one point](screenshots/editor-surround-pan.png)

![Beat grid and markers in the waveform editor](screenshots/editor-markers-grid.png)

![Export dialog](screenshots/export-dialog.png)

| Element | What it does |
| --- | --- |
| In, Out | The played range. Drag the borders or set the cursor and use *Set In* / *Set Out* |
| Fade handles (top) | Fade-in and fade-out, with a curve |
| Level, Normalize | One level for the whole layer; Normalize sets it from the measured peak or loudness |
| **Export …** | Renders the played range as it plays (fades with their curve, level curve, level; the channels of the layer) to a WAV file, 24-bit or 32-bit float, 48 kHz, without routing or pan. *Download* hands the file to the browser; *Save to library* stores it next to the other files (Edit mode; an existing name is only replaced after a question, and never a file that cues use). *Use this file in the layer* then plays the new file whole instead (the cut is baked in; pan, delay and mute stay). The original is never changed. A result larger than 4 GiB is refused (cut the range shorter) |
| **Level curve** | Level over time. Switch it on, click in the played range to add a point, drag a point (height = level, the bottom edge is −∞), double-click to delete it. Between two points the level moves in a straight line in dB; before the first and after the last point it keeps their value. The curve acts on top of the level and the fades. The preview of the editor plays it (and the fades) |
| **Pan curve** | Position over time on a stereo output (left ↔ right). Works like the level curve: click to add a point (height = position, the middle is centre), drag, double-click to delete. A mono layer is panned with constant power, a stereo layer gets a balance. Not for surround outputs (use the panning dialog there). Split at cursor cuts the curve as well. The preview does not play it yet |
| **Pan curve (surround)** | On a surround output (3, 6, 8, 10 or 12 channels, mono or stereo file, panning switched on for the player) the pan curve shows the azimuth over time (top −180°, middle 0° front, bottom +180°). Click to add a point, drag it in time and azimuth, **click a point** to open the speaker ring with the whole position at this point: azimuth, height (10 and 12 channels), spread, divergence, LFE. Drag the puck around the ring for the azimuth and **towards the centre for divergence** (ring = 0 %, centre = equal level on all speakers = 100 %); the Divergence slider moves the puck along. The ring can be operated with the keyboard too: click it or tab to it, then Left/Right change the azimuth and Up/Down the divergence (Shift: steps of 10). «Delete point» is in that popup. With «Fixed position» panning there is exactly one point. Split at cursor cuts the curve |
| **Clear curve** | Removes all points of the curve |
| **Delay** (top row of every layer, between file and channels) | The same start delay, right in the layer row of the cue popup (milliseconds); stays in step with the field in the editor. The level of a layer row has a slider and a number field in dB (type a value, Enter applies; double-click on the slider: 0 dB) |
| **Start delay (ms)** | The layer starts this long after the start of the cue: silence in front of it. Together with *Split at cursor* this inserts silence between two parts |
| **Beat grid** | For steady recorded music (a produced song, a click track), not for live music. Enter the **tempo** (bpm), tap it (**Tap**) or let **Detect** estimate it from the first 150 s of the file (an estimate: check it by ear and correct it; other candidates such as half or double tempo are offered as buttons). Put the **first beat** with «At cursor» or type its time; **beats per bar** sets the bars. The grid shows as thin lines in the waveform (bars stronger). **Snap to grid** makes the cursor, In, Out and moved markers snap to the nearest beat (Shift while moving a marker switches it off for that move). The grid belongs to the **file**, is saved by itself (Edit mode) in the same hidden file as the markers and is used by the cue option «Start» (see Cues) |
| **Marker** (key `M`) | Marks the cursor position. Markers belong to the **file**, not to the layer: they are the same in every show and every cue that uses the file. They only mark places to look at and jump to; they do not change how anything plays. Name them (optional) and change their time in the list under the waveform; ⏵ puts the cursor there, ✕ deletes. At most 64 per file. Click on a marker label in the waveform to put the cursor on it; drag the label sideways to move the marker (Shift: ten times finer; it stays inside the file), and press Delete or Backspace with the cursor on a marker to delete it. They are saved by themselves (Edit mode), in a hidden file `.<name>.markers.json` next to the audio file. They also show as thin lines in the thumbnail and as ticks in the position bar of the cue: a click on a tick jumps there while the cue runs, and sets the cue point when it is stopped |
| **Split at cursor** | Cuts the layer at the cursor into two cues (cue-list player). Set the cursor by clicking on the waveform (with the level curve off). The second cue is named «name 2». A level curve is cut with it |


**Preview and keys of the editor.** While the preview plays, a red playhead runs through the waveform (it follows the view) and the Level box shows the peak of the preview. Space starts or pauses the preview at the cursor (on stop the cursor moves to where it stopped), **1** and **2** zoom out and in, **M** sets a marker at the cursor (also in the editor inside the cue popup; typing into a field is never taken as an editor key). Markers have a handle on the ruler; hover shows the name, drag moves them. The playhead and the level are drawn behind the server position by the measured delay of the audio (WebRTC statistics), so they match what you hear; the switch «Compensate delay» next to Preview turns it off to hear the difference (it shows the estimate, for example «≈ 180 ms»); Controls has an optional «Preview latency (ms)» to set it by hand. The keys are in Controls under «Editor keys» and can be changed there (the same keys for all players); learned MIDI, OSC and key assignments have a «Change key» button in Edit mode.

## Cartwall

Drag a file from the library onto a tile to fill it (edit mode). Tap a tile in edit mode for its settings; the triangle on the tile plays it as a test. A short hint under the grid shows these steps only while the cartwall has no file at all. A cue list has no such hint under its list; an empty list shows «No cues. Drag a file from the library here or press + Cue».

| Symbol or colour | Meaning |
| --- | --- |
| Tile colour | The colour of the pad (set in the pad settings) |
| **Ready** | The pad is ready to play |
| **Running** (green tile, bar at the bottom) | The pad plays. Orange and red in the last seconds, as above |
| **Fading out** (orange) | The pad stops with its fade-out |
| **Missing** | The file of the pad is not in the library |
| <img src="icons/c-play.svg" width="16" height="16" alt=""> Play triangle on the tile | Test play in the pad settings |
| <img src="icons/c-gear.svg" width="16" height="16" alt=""> Gear | Pad settings: file, output, level, mode, fades, group |
| <img src="icons/c-more.svg" width="16" height="16" alt=""> Three dots | Cartwall menu: **+ Bank**, **Rename bank**, **Grid size…** (rows and columns), **Delete bank** (edit mode), **Fullscreen** (view of the cartwall), then Rename, Outputs, Timecode, Web page, Control surface, Delete player |
| <img src="icons/pad-gate.svg" width="16" height="16" alt=""> Arrow into a line | Mode **Gate**: plays only while the tile is held |
| <img src="icons/pad-toggle.svg" width="16" height="16" alt=""> Switch | Mode **Toggle**: press to start, press again to stop |
| <img src="icons/pad-loop.svg" width="16" height="16" alt=""> Two arrows in a loop | Mode **Loop**: plays until stopped |
| (no symbol) | Mode **One-Shot**: plays once |

![Cartwall menu](screenshots/cartwall-menu.png)

## Stream player

| Element | Meaning |
| --- | --- |
| Play / Stop | Start or stop the stream. Stop is red while the stream runs |
| Level | Level of the stream, changeable in Show mode |
| Green bar under the status | How full the buffer is |
| Two thin bars | Level of the stream audio, left and right: proof that audio arrives |
| Status | Stopped, Connecting, Buffering, Playing, or «stream missing» with the reason. A lost connection reconnects by itself |

## Meter bridge (right side, at the bottom on narrow screens)

The round handle at the left edge of the bridge (desktop) steps through **normal**, **narrow** (bars only, without names) and **hidden** (a slim strip). The players get the freed space; the choice is remembered in this browser.

One frame per player, in the colour of the player. The top bar of the player card has the same colour, so you see which meters belong to which player. The **Main LTC** has a grey frame of its own.

| Element | Meaning |
| --- | --- |
| Channel names | Under the bars: M, L R, L R C, 5.1 = L R C LFE Ls Rs, 7.1 = L R C LFE Lss Rss Lrs Rrs, plus Ltf Rtf Ltr Rtr for 5.1.4 and 7.1.4; other channel counts are numbered |
| Bars | One bar per channel, scale −60 to 0 dBFS, white line = peak hold |
| Green, yellow, red | Normal level, high level, close to full scale |
| Headphones next to the output name | Listen to this output in the browser: its stereo downmix as it goes out (the downmix of the Downmix dialog; 7.1.4 and other multichannel outputs are folded to stereo, a mono output such as LTC comes on both sides). Several outputs can be on at once; they are added, and a soft limiter keeps the sum below full scale. It is the signal of the output: a player on «Live mute» is not heard there. The general headphones on the left still listen to everything the players play |
| Output name above the bars | One group per output of the player |
| **Stream** | The level of a stream player's own audio, before the output |
| (no frame) | An output that no player uses has no meter |
| «→ name» below an output | Receivers that are connected to the sender of the output (from the NMOS registry), or «not connected» |

### Downmix matrix

The Downmix dialog shows the preset the monitor uses, as in the audio mixer: the name, the choice «Matrix from [format] into [stereo]» (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4) and a table with one row per output channel and one column per input channel (L R C LFE Ls Rs …). The cells are gains in dB; **off** is muted. Click a cell and type a number from −120 to +24, or `off` or `-inf` (anything at −120 or below becomes off); Arrow up and down move between the rows. Cells that differ from the reference (ITU-R BS.775) have a frame, and the line «Edited pairs» lists the pairs that differ. **Apply** saves and the monitor uses it at once, **Undo** takes back the changes that are not applied, **Pair to reference** puts the shown pair back to the reference. **Export** writes the preset in the format of the audio mixer, **Import …** reads one (a preset or the whole mixer settings), **Back to reference** deletes the stored preset. Pairs that the preset does not contain use the reference. Only one preset is active; the reference becomes «Custom» when you apply a change. The monitor uses the matrices into stereo.
