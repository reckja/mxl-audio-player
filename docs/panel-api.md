# Briefing: control surface (Fairlight console) for aPlay

For whoever implements the console side. aPlay (MXL Audio Player) offers selected players to a control surface. This page is everything you need; the full API is in `api.md`.

## Goal

The console shows a list of aPlay players (buttons). After selecting a player its cues appear on the display, with the state of each one. The console starts, stops and steps through them. aPlay is the source of truth: derive everything from what it reports, never from your own commands.

## Connection

- Base URL: `http://<host>:8200/api/v1` (port as configured, `WEB_PORT`).
- Reading (GET) is open. If the server has `API_TOKEN`, every POST/PUT needs `Authorization: Bearer <token>`.
- Live updates: WebSocket `ws://<host>:8200/api/v1/ws` (see `api.md`, "WebSocket"). First message is the full state, then `state` on every change and a `tick` 10 times per second with `players:[{id,state,active,...}]`. Reconnect with backoff; no message for 3 s means the connection is dead.

## 1. Which players the console shows

`GET /panel/players?surface=<console name>`

Give every console its own name (setting in the console container, for example `Fairlight 1`) and always send it as `surface`, also on `/panel/players/{id}/cues`. The operator chooses per player in aPlay which consoles see it («Control surface» → consoles); a player without console names is seen by all. Names are not case-sensitive. The name only filters the view; it is not a login.

```json
{"players":[{"id":"band","name":"Band Backing","label":"Band","kind":"cuelist","state":"stopped",
             "standby":0,"repeat":false,"cue_count":4,"running":0}]}
```

- Only players the operator switched on for this console («Control surface» in the player menu of the web UI, or `PUT /players/{id}/panel`).
- Already in the order of the console. Show `label` (at most 24 characters) on the button.
- `kind`: `cuelist`, `cartwall` or `stream`. `state`: `stopped`, `playing`, `paused`. `running`: number of cues/pads playing now.
- Refresh when a WebSocket `state` message arrives (players may be added, removed, renamed or reordered).

## 2. What the display shows after selecting a player

`GET /panel/players/{id}/cues` (404 if the player is not offered to this console)

```json
{"id":"band","label":"Band","kind":"cuelist","state":"playing","standby":1,
 "cues":[{"index":0,"name":"Intro","state":"idle","looping":false,"position":0,"length":0},
         {"index":1,"name":"Song 1","state":"standby","looping":false,"position":0,"length":0},
         {"index":2,"name":"Song 2","state":"playing","looping":false,"position":96000,"length":480000}],
 "pads":[]}
```

- Cue-list player: use `cues`; cartwall: use `pads` (`bank`, `index`, `label`, `color` as CSS colour or empty, `state`, `position`, `length`); stream: nothing to list (use only the transport).
- Cue `state`: `idle`; `standby` = the cue the next **Go** will start (highlight it); `playing`; `paused`. A running cue shows `playing` even if it is also the standby cue.
- `position` and `length` are frames at 48 kHz (divide by 48000 for seconds); remaining time = `length - position`; both are 0 while idle.
- For a live display take the cue list once from this endpoint and the running state from the WebSocket (`state` message: `players[].cues`, `standby`, `active`; `tick`: positions), or poll this endpoint about twice a second.

## 3. Operating

All `POST /players/{id}/…`, no body unless noted, they work in every mode:

| Console action | Call |
|---|---|
| Go (start standby cue, move on) | `go` |
| Start a specific cue (display touch/key) | `play` with `{"cue":n}` |
| Choose the standby cue without starting | `select` with `{"cue":n}` |
| Standby up / down | `prev` / `next` |
| Pause / resume | `pause` / `resume` |
| Stop | `stop` |
| Cartwall pad | `pads/{bank}/{index}/press`, and `release` for gate/hold pads |
| Panic (all players) | `POST /panic` |

Errors come as JSON `{"error":"…"}` with 400/404/409; show nothing special, just keep following the state.

## Implementation checklist

1. Read config (host, port, optional token) from the console container's environment.
2. Load `GET /panel/players?surface=<name>`; build the player buttons from `label`, in the given order.
3. On player selection load `GET /panel/players/{id}/cues?surface=<name>` and draw the cue list (name, state colour, remaining time of running cues).
4. Open the WebSocket; update list, states and times from `state` and `tick` messages; reload the panel list on every `state` message whose players changed.
5. Map console keys to the calls in section 3. Do not update the display from your own key press; wait for the server's message.
6. Reconnect with backoff; after every reconnect the first `state` message is the new truth.
7. Test against a running aPlay: offer a player in the web UI, press Go with `curl -X POST …/players/<id>/go`, and watch the states change.
