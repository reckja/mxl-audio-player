# API des MXL Audio Players

Alles, was das Web UI kann, läuft über diese offene API. Das Web UI ist ein Client wie jeder andere. Gedacht für den Audio-Mixer, Bridges (zum Beispiel Fairlight-Panel, Stream Deck, Bitfocus Companion) und eigene Skripte.

- Basis: `http://<host>:<WEB_PORT>/api/v1` (Standard-Port 8200)
- Maschinenlesbar: `GET /api/v1/openapi.json`
- Format: JSON. Fehler kommen als `{"error":"…"}`. Erfolg bei Befehlen: `{"ok":true}`
- Statuscodes: `400` ungültige Eingabe, `401` Token fehlt oder falsch, `404` unbekannte ID, `409` falscher Zustand (zum Beispiel Konfiguration im Show-Mode), `503` Audio-Engine nicht erreichbar

## Zugriff und Token

Lesen (GET) ist immer offen. Ist `API_TOKEN` gesetzt, braucht jede Änderung (POST, PUT, DELETE) den Header `Authorization: Bearer <token>`. Der Token wird mit konstanter Zeit verglichen.

```
curl -X POST -H "Authorization: Bearer $TOKEN" http://player:8200/api/v1/players/cl/go
```

## Modi

| Modus | Erlaubt |
|---|---|
| `edit` | alles |
| `show` | Transport, Pads, Panic, Live stumm, Timecode starten und stoppen, Pegel und Mute einer Ebene, Monitor, Downmix, Vorhören, Lesen |

Im Show-Mode geben alle Konfigurationsaufrufe `409` zurück (Ausgänge, Cues, Banks, Panning, Player anlegen oder löschen, Bibliothek ändern, Show laden, Timecode einrichten). Moduswechsel: `PUT /mode` mit `{"mode":"edit"|"show"}`, lesen mit `GET /mode`.

## Zustand lesen

`GET /state` liefert den ganzen Zustand:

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

- `kind`: `cuelist` oder `cartwall`
- `state`: `stopped`, `playing`, `paused`
- `position` und `length` sind Frames bei 48 kHz (durch 48000 = Sekunden)
- `active[].pad` ist `[bank, index]` bei Cartwall-Pads, sonst `null` (beide ab 0)
- Name der Standby-Cue: `players[i].cues[standby].name`

## WebSocket (Rückmeldung für LEDs, Anzeigen, Bridges)

`ws://<host>:<port>/api/v1/ws`. Der Server sendet sofort nach dem Verbinden den vollen Zustand und danach:

| `type` | Wann | Inhalt |
|---|---|---|
| `state` | bei jeder Änderung (Cues, Modus, Ausgänge, Standby …) | ganzer Zustand wie `GET /state`, ersetzt den bisherigen |
| `tick` | 10 mal pro Sekunde | `players: [{id, state, active, timecode:{value,running}, live_mute, monitoring}]`, `meters: {outputKey: [dBFS pro Kanal]}`, `monitor_listeners` |

Empfehlungen für Clients:
- Zustand nur aus diesen Meldungen ableiten, nicht aus dem eigenen Befehl («server-driven»).
- Bei Verbindungsabbruch mit Backoff neu verbinden. Kommt 3 Sekunden nichts, ist die Verbindung tot (der Tick läuft immer).
- Nach jedem Neuverbinden gilt die erste `state`-Meldung als neuer Stand.
- Das Senden vom Client wird ignoriert; Befehle gehen über REST.

## Transport

Alle `POST /players/{id}/…`, ohne Body, sofern nicht anders angegeben. Funktionieren in Edit und Show.

| Pfad | Wirkung |
|---|---|
| `go` | Cue-Liste: Standby-Cue starten und auf die nächste weiterschalten |
| `play` | aktuelle Cue starten |
| `pause`, `resume` | pausieren, fortsetzen |
| `stop` | stoppen (kurzer Fade, kein Klick) |
| `next`, `prev` | Standby-Cue verschieben |
| `select` | `{"cue":n}` Standby-Cue wählen (ab 0) |
| `seek` | `{"position":frames}` |
| `pads/{bank}/{index}/press` | Cartwall-Pad drücken (Bank und Index ab 0, Index = Position im Raster, Zeile für Zeile) |
| `pads/{bank}/{index}/release` | Pad loslassen (wichtig für Gate- und Halte-Pads) |
| `timecode/start`, `timecode/stop` | Timecode des Players starten (optional `{"from":"HH:MM:SS:FF"}`) oder stoppen |

Weitere Aufrufe, ohne Player:
- `POST /panic`: alles stoppen und Ausgänge leeren (auch im Show-Mode)
- `PUT /players/{id}/live-mute` mit `{"on":true|false}`: Live stumm, der Player bleibt hörbar im Monitor und ist nach einem Neustart wieder aus

## Konfiguration (nur Edit-Mode)

| Aufruf | Zweck |
|---|---|
| `GET`/`PUT /outputs` | Ausgänge `{outputs:[{key,label,channels,ltc?}]}`; PUT ist «Apply», legt NMOS-Sender und Flows an oder entfernt sie |
| `GET /players`, `POST /players` | Player anlegen `{id,name,kind}` |
| `PUT`/`DELETE /players/{id}` | umbenennen, löschen |
| `PUT /players/{id}/cues` | Cue-Liste ersetzen `{cues:[{name,layers:[{file,output,gain,mute,in_frame,out_frame,channels,pan,…}]}]}` |
| `PUT /players/{id}/banks` | Cartwall-Banks ersetzen `{banks:[{name,rows,cols,pads:[{index,label,color,cue,mode,retrigger,group,fade_in_ms,fade_out_ms}]}]}`; `mode`: `oneshot`, `loop`, `gate`, `toggle`; `retrigger`: `restart`, `stop`, `ignore` |
| `PUT /players/{id}/cues/{cue}/layers/{layer}` | Pegel und Mute einer Ebene `{gain,mute}`, auch im Show-Mode |
| `PUT /players/{id}/panning` | `{mode:"off"|"static"|"timed"}`; die Keys stehen in `layer.pan` (`frame, azimuth_deg, elevation_deg, spread_pct, divergence_pct, lfe_db, lfe_only`) |
| `PUT`/`DELETE /players/{id}/timecode` | LTC-Generator `{generator,output,fps,start,mode,on_panic}` |
| `GET`/`PUT /show` | ganze Show (Ausgänge, Player, Cues, Banks) holen oder laden; die Dateien müssen in der Bibliothek liegen |

## Bibliothek

- `GET /library`: `{files:[{name,channels,sample_rate,frames,duration,size,playable,converted,tracks}]}`; `tracks` enthält die iXML-Spurnamen bei Mehrkanal-Dateien
- `PUT /library/{name}`: Upload, Body ist die rohe Datei (WAV), nur im Edit-Mode
- `DELETE /library/{name}`
- `GET /analysis?file=…&from=&to=&buckets=&stats=1`: Wellenform-Hüllkurve (Min und Max pro Bucket, Standard 1000, höchstens 20000) und mit `stats=1` Spitzenpegel und Lautheit (LUFS)

## Vorhören und Monitor (WebRTC)

Vorhören (PFL) und Monitor liefern Audio per WHEP im Browser. Beide brauchen eine eigene Session-ID, die der Client wählt (zufällig, pro Browser; PFL und Monitor müssen verschiedene IDs haben).

- `GET /preview`, `POST /preview` `{session,file,in_frame?,out_frame?,gain?}`, `GET`/`DELETE /preview/{session}`, `POST /preview/{session}/keepalive|pause|resume|seek`
- `GET /monitor`, `PUT /monitor/{session}` `{all?:bool, players?:[id]}`, `DELETE /monitor/{session}`; Keepalive über `/preview/{session}/keepalive`
- Downmix für den Monitor: `GET`/`PUT`/`DELETE /downmix`, Format wie beim Audio-Mixer

## Widgets

`GET /widgets` (Liste, Parameter als JSON-Schema) und `GET /widget/{id}?…` (Seite zum Einbetten in ein `<iframe>`), siehe SPECIFICATION.md, Abschnitt Widgets. Ausserhalb von `/api/v1`.

## Weitere Endpunkte (ausserhalb von `/api/v1`)

- `GET /livez`, `GET /readyz`: Health
- `GET /metrics`: Prometheus
- NMOS: IS-04/IS-05 auf `NMOS_PORT`

## Beispiel für eine Bridge

```js
// Zustand halten
const ws = new WebSocket('ws://player:8200/api/v1/ws')
let state
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data)
  if (m.type === 'state') state = m.state
  else if (m.type === 'tick' && state) for (const t of m.players) Object.assign(state.players.find(p => p.id === t.id), t)
  // LED Play = state.players[i].state === 'playing'
}
// Taste Play -> Befehl
fetch('http://player:8200/api/v1/players/cl/play', { method: 'POST', headers: { Authorization: 'Bearer ' + token } })
```

## Stabilität

Pfade, Feldnamen und Zustandswerte dieser Seite gelten ab v1.0.0 als stabil. Neue Felder können dazukommen; Clients sollen unbekannte Felder ignorieren.
