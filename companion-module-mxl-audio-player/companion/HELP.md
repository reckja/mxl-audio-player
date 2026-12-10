# MXL Audio Player

Controls the player over its REST and WebSocket API (`/api/v1`).

## Configuration
- **Host / Port**: address of the player web server (default port 8200).
- **HTTPS**: use `https` and `wss`.
- **API token**: only if the server runs with `API_TOKEN`. Reading is open; commands need the token.

## Actions
Transport (GO, Play, Pause, Resume, Stop, Next, Previous), select cue, cartwall pad press / release / trigger, live mute (on, off, toggle), mode (edit / show) and Panic.
Pad press and release are separate actions: put *press* on the button's down side and *release* on the up side to get gate and hold pads. Pad and cue numbers count from 1.

## Feedbacks
Player state (playing / paused / stopped), cue is standby / playing, pad is playing, live mute on, show mode.

## Variables
For every player `<id>`: `<id>_state`, `<id>_cue` (standby cue name), `<id>_cue_number`, `<id>_position`, `<id>_remaining`, `<id>_timecode`. Plus `mode` and `connected`.

## Presets
Transport buttons per player and one button per pad of every cartwall bank (with label and colour of the pad). Presets are rebuilt when the layout changes.
