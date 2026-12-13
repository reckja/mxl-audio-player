# Manual: symbols and colours

This page explains the symbols and colours of the web UI. Every symbol also has a tooltip: hold the pointer over it. On small screens the header buttons sit behind the menu button and show their names there. The icons of the header are from [Lucide](https://lucide.dev) (ISC licence, see `THIRD_PARTY_NOTICES.md`).

## Header (left bar on wide screens)

On screens 901 px wide or more the header is a slim bar on the left: the name aPlay (the full name MXL Audio Player is its tooltip), Edit/Show, Panic, then the icon buttons one below the other. Narrow screens use the menu button.

| Symbol | Name | What it does |
| --- | --- | --- |
| Edit / Show | Mode | Edit: set up players, cues, outputs. Show: structure locked, files in RAM, safe for the performance |
| PANIC | Panic | Tap twice: stops everything with a short fade |
| Green dot | Connection | The browser is connected to the server (red or grey: not connected) |
| Books | Library | The media library: upload, search, drag files onto cues and pads |
| Headphones | Monitor | Listen in this browser to everything the players play live. While you listen, a slider next to it sets the volume of this browser (not of the outputs) |
| Merge arrows | Downmix | Stereo downmix for the monitor, import or export a preset from the mixer |
| Piano keyboard | Learn | Assign MIDI notes, faders and computer keys: click a control in the UI, then press a key or move a fader (Edit mode) |
| Gear | Controls | Language (EN or DE), the list of MIDI and keyboard assignments, import, export |
| Waveform | Waveform | Show or hide the waveforms in the open cues (Show mode) |
| Document with down arrow | Export show | Save the show as a JSON file or as a ZIP package with the audio |
| Document with up arrow | Load show | Load a show from a JSON file or a ZIP package (Edit mode, nothing may play) |
| Plus in a circle | Player | Create a cue-list player, a cartwall or a stream player |
| Half circle, sun, moon | Theme | Automatic (system), light or dark |

## Player card

The three dots on the card open the player menu: Rename, Outputs, Panning, Timecode, Web page and Delete player. Monitor (headphones) and Live mute stay on the card.

The **Outputs** entry of a player adds or removes its outputs (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4). Each output is an NMOS sender named after the player («Band Backing 5.1», «Band Backing Stereo 2»). A player only plays to its own outputs; the audio mixer mixes.

| Symbol | Name | What it does |
| --- | --- | --- |
| Headphones (with a number) | Monitor | Listen to this player in the browser. The number is how many browsers listen to it |
| Live mute | Live mute | The player is taken off the outputs but stays audible in the monitor |
| Pan | Pan | Panning of the player: off, fixed position or over time |
| LTC / mute (under Panic) | LTC mute | Silences the Main LTC output; the timecode keeps running (only there when a Main LTC exists) |
| Level curve (waveform editor) | Level over time | Switch it on, click in the played range to add a point, drag a point (height = level, down to −∞), double-click to delete. Between points the level moves in a straight line in dB; outside the first and last point it keeps their value. The curve acts on top of the level and the fades; the editor's preview does not play it yet |
| TC | Timecode | Timecode and LTC output of this player |

The Timecode dialog (and the wizard) lets a player send its LTC on **its own output** or on the **Main LTC**, an output shared by all players (own frame in the meter bridge). Players on the Main LTC share one generator: the one that started last drives it, and all need the same frame rate. Mixing several LTC signals does not work, so there is always exactly one timecode value on the Main LTC.

In the Timecode dialog, mode *Follows playback* has a field **Delay (s)** (0–600): the LTC then runs that many seconds behind the cue. It starts at the start value minus the delay and reaches the start value after the delay, so the cue and the timecode can be shifted without moving the audio.
| Web | Web | Own web page of the player: on or off, port, password |
| Pencil | Rename | Rename the player |
| Cross | Delete | Delete the player (asks first) |
| GO | Go | Starts the standby cue and moves the standby to the next one |
| Skip back, Play, Pause, Stop, Skip forward | Transport | Previous cue, play, pause, stop, next cue |

Badges: **Stopped**, **Running**, **Paused** show the state of the player. **Web · n** shows how many browsers have the own page open.

## Cue row (cue-list player)

| Symbol | Meaning |
| --- | --- |
| Six dots | Drag to change the order (Edit mode) |
| Number | Position of the cue in the list |
| Second grey line | Number of layers and the outputs they play to |
| Play triangle | Play this cue now (without moving the standby) |
| Triangles up and down | Move the cue up or down (Edit mode) |
| Chevron | Open or close the layers of the cue |
| **Standby** (blue) | The cue that starts with the next Go |
| **Running** (green) | The cue plays now. The fill shows the position |
| **Pause** (orange) | The cue is paused |

### What happens at the end of a cue

The symbols stand at the end of the grey line of the cue. They are set in the open cue under **After this cue**, **Loop** and **Solo**.

| Symbol | Setting | What it does |
| --- | --- | --- |
| (no symbol) | Stop | Nothing follows, the next cue waits for Go |
| Two arrows down, one lower than the other | Auto-Continue | The next cue starts together with this one, after the wait if one is set (for example `+1.5 s`) |
| Arrow that turns to the right | Auto-Follow | The next cue starts when this one has ended, after the wait if one is set |
| Two arrows in a loop | Loop | The cue plays again and again until it is stopped. A looping cue cannot have Auto-Follow |
| Circle with a dot | Solo | When this cue starts, the cues that run stop with a 50 ms fade |

Automatic starts are timed about every 100 ms, not on the sample. A stop, a panic or a solo cancels cues that are waiting to start. A paused player starts nothing by itself.

### Colours of the time display

While a track runs, the position bar, the big clock and the cartwall tile are green. With **5 s or less** left they turn **orange**, with **2 s or less red**. Paused cues and looping pads keep their colour.

### Scrolling

The list scrolls so that the running cue is in the second place and the next cue stays in view. With little room the running cue is on top. It does not scroll while a cue is open for editing.

## Cartwall

| Symbol or colour | Meaning |
| --- | --- |
| Tile colour | The colour of the pad (set in the pad settings) |
| **Ready** | The pad is ready to play |
| **Running** (green tile, bar at the bottom) | The pad plays. Orange and red in the last seconds, as above |
| **Fading out** (orange) | The pad stops with its fade-out |
| **Missing** | The file of the pad is not in the library |
| Play triangle on the tile | Test play in the pad settings |
| Gear | Pad settings: file, output, level, mode, fades, group |
| Arrow into a line | Mode **Gate**: plays only while the tile is held |
| Switch | Mode **Toggle**: press to start, press again to stop |
| Two arrows in a loop | Mode **Loop**: plays until stopped |
| (no symbol) | Mode **One-Shot**: plays once |

## Stream player

| Element | Meaning |
| --- | --- |
| Play / Stop | Start or stop the stream. Stop is red while the stream runs |
| Level | Level of the stream, changeable in Show mode |
| Green bar under the status | How full the buffer is |
| Two thin bars | Level of the stream audio, left and right: proof that audio arrives |
| Status | Stopped, Connecting, Buffering, Playing, or «stream missing» with the reason. A lost connection reconnects by itself |

## Meter bridge (right side, at the bottom on narrow screens)

One frame per player, in the colour of the player. The top bar of the player card has the same colour, so you see which meters belong to which player.

| Element | Meaning |
| --- | --- |
| Channel names | Under the bars: M, L R, L R C, 5.1 = L R C LFE Ls Rs, 7.1 = L R C LFE Lss Rss Lrs Rrs, plus Ltf Rtf Ltr Rtr for 5.1.4 and 7.1.4; other channel counts are numbered |
| Bars | One bar per channel, scale −60 to 0 dBFS, white line = peak hold |
| Green, yellow, red | Normal level, high level, close to full scale |
| Output name above the bars | One group per output; an output that several players use appears in each of their frames |
| Coloured dots | The players that use this output |
| **Stream** | The level of a stream player's own audio, before the output |
| (no frame) | An output that no player uses has no meter |
| «→ name» below an output | Receivers that are connected to the sender of the output (from the NMOS registry), or «not connected» |
