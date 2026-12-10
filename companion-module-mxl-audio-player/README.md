# companion-module-mxl-audio-player

Bitfocus Companion module (API 1.x, Node 22, Companion 3.x and later) for the MXL Audio Player. MIT licensed, part of the same repository.

Features: transport, cue selection, cartwall pads (press / release / trigger), live mute, mode, Panic; feedbacks for player state, standby and playing cue, playing pad, live mute and show mode; variables per player; presets for transport and every pad of every bank (with the pad's label and colour). See `companion/HELP.md`.

## Use
```
npm install
npm test
```
Load the folder as a developer module in Companion (module dev folder), or package it with `@companion-module/tools` (`companion-module-build`). Configure host, port (default 8200) and, if the player runs with `API_TOKEN`, the token.

## Notes
- The module only displays what the server reports; a button changes colour when the player confirms the new state.
- Pad and cue numbers count from 1; the pad number is the position in the bank grid, row by row.
- Presets are rebuilt when players, banks or pads change.
- Not yet tested inside a running Companion instance; the client and the actions are tested against a real player server.
