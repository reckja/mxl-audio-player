# Anfragen und Anmerkungen an den MXL-Stack (für Adi)

Stand: 9. Dezember 2026. Von: Jan, aufgesetzt mit Claude für den MXL Audio Player
(`reckja/mxl-audio-player`). Jeder Punkt sagt, was der Player braucht, warum, und was
schon klar ist. Die Punkte sind nach Repository geordnet und nach Dringlichkeit markiert:
**A** = blockiert eine Funktion des Players, **B** = vor v1.0.0, **C** = gut zu haben.

## 1. mxl-audio-mixer

| # | Prio | Anfrage |
| --- | --- | --- |
| M1 | A | **Fader-Start-Ereignisse über die API ausgeben.** Wenn ein Kanalfader über eine einstellbare Schwelle geöffnet oder geschlossen wird, soll der Mixer ein Ereignis senden (WebSocket und, wenn es sich anbietet, ein HTTP-Aufruf an eine konfigurierte URL). Vorschlag für den Inhalt: `{"type":"fader_start","channel":<Nr oder Schlüssel>,"state":"open"\|"closed","level_db":<Zahl>,"time_tai":<ns>}`. Die Zuordnung Kanal → Cue oder Taste legt der Player fest und löst damit Start und Stopp aus. Die Fairlight-Panel-Anbindung bleibt im Mixer. Namen und Form bitte mit dem Player abstimmen, bevor der Mixer sie festschreibt. |
| M2 | B | **Trigger-Protokoll:** Das Fader-Start-Ereignis soll im selben Trigger-Protokoll des Mixers liegen wie die anderen Auslöser (Jan: «kommt auch ins Trigger-Protokoll rein»). Bitte kurz beschreiben, wie dieses Protokoll aussieht (Transport, Format, Wiederholung bei Verbindungsverlust), damit der Player es ohne Raten liest. |
| M3 | B | **Vorhör-Vertrag bestätigen.** Der Player übernimmt das Verfahren des Mixers: Opus (Stereo, 10 ms, 128 kbit/s) per RTSP an den gemeinsamen MediaMTX, Browser per WHEP, Pfad-Präfix `stack/audio-player`, Hörerzahl über `MEDIAMTX_API_URL`. Bitte bestätigen, dass sich daran nichts ändert, und die Ablaufregeln nennen (Wartezeit bis ein Strom ohne Hörer endet). |
| M4 | C | **MIDI-/Tastatur-Zuordnungen:** Falls der Mixer ein JSON-Exportformat für Zuordnungen hat, soll der Player dasselbe Format lesen und schreiben (Austausch zwischen beiden Oberflächen). Bitte ein Beispiel schicken. |
| M5 | C | **Widgets:** Gleiche Regeln wie beim Mixer (`/widgets`, `/widget/<id>`, `frame-ancestors`, `postMessage`). Falls sich die Regeln ändern, bitte vorher sagen. |

## 2. mxl-nmos (Crate)

| # | Prio | Anmerkung |
| --- | --- | --- |
| N1 | – | **Entfernen eines Ausgangs funktioniert wie nötig.** Der Player legt Sender zur Laufzeit an und entfernt sie. `node.erase(Source, key)` nimmt Flow und Sender mit; das ist getestet (Test `apply_adds_removes_and_relabels_without_a_restart`). Bitte nur festschreiben, dass dieses Verhalten gilt. |
| N2 | B | **`master_enable = false` bei einem Sender:** Der Crate liefert es korrekt an den Callback («normale Aktivierung»). Das Verhalten ist Sache des Players und noch nicht umgesetzt. Frage: Soll der Sender dabei nur als «inaktiv» gelten, oder erwartet die Plattform, dass der Flow aus der Domain verschwindet? Der Mixer macht es, soweit bekannt, so: bitte kurz beschreiben. |
| N3 | C | **Kanalnamen in der Source:** Der Player vergibt vorerst `1`, `2`, … als Kanalbezeichnung. Für 5.1, 7.1.4 usw. wären Standardbezeichnungen (L, R, C, LFE, Ls, Rs, …) besser. Gibt es im Crate oder im Mixer eine Liste, die der Player mitbenutzen kann? |
| N4 | C | **Mehr als ein Sender pro Source:** Heute ein Sender je Ausgang. Falls später ein Ausgang auf mehrere Flows aufgeteilt werden soll, bitte sagen, ob das im Crate vorgesehen ist. |

## 3. mxl-st2110-gateway

| # | Prio | Anfrage |
| --- | --- | --- |
| G1 | A (für LTC) | **LTC-Unterstützung.** Der Player gibt LTC als eigenen Ein-Kanal-Audio-Flow (float32, 48 kHz) aus. Er enthält die LTC-Wellenform nach SMPTE 12M. Gewünscht ist, dass das Gateway diesen Flow als ST-2110-Timecode weitergeben kann (Audio nach ST 2110-30 und, wenn möglich, als Timecode nach ST 2110-40 / ST 12-3). Bitte sagen: Welches Format erwartet das Gateway am MXL-Eingang (reiner Audio-Flow oder ein bestimmter Medientyp), und wie wird der Timecode-Flow in der NMOS-Registry gekennzeichnet? |
| G2 | C | **Bildrate des Timecodes:** Der Player kann LTC mit 24, 25, 29,97 (DF/NDF) und 30 fps ausgeben. Bitte sagen, ob das Gateway die Bildrate aus dem Flow-Namen, einem Tag oder einer Einstellung nimmt. |

## 4. mxl-stack (Hauptrepository)

| # | Prio | Anfrage |
| --- | --- | --- |
| S1 | B | **Portplan eintragen:** Player: Web `8200`, NMOS `3352`. Keine TSL-Ports. Eigene MediaMTX-Ports nur im Einzelbetrieb (`8964`, `8609`, `8209`), im Stack nicht belegt. |
| S2 | B | **Compose-Block** `audio-player` in `compose/single-host/compose.yaml`: Entwurf in `deploy/compose/audio-player.yaml` des Player-Repos (nutzt `*nmos`, `*preview`, `*mxl-root`, `cap_add: [SYS_NICE]`, Volumes `player-config` und `player-library`). Bitte prüfen. |
| S3 | B | **README-Zeile** in der Tabelle «Production»: Name, Kurzbeschreibung, «Needs: CPU», Lizenz MIT, Release-Badge. Der Text kommt, wenn v1.0.0 steht. |
| S4 | B | **crosspoint-Einstellungen:** Muss `crosspoint-settings.json` etwas wissen (Gruppen, Sortierung, Namen), damit die Player-Sender gut zu finden sind? Der Player setzt ein Group-Hint-Tag je Ausgang, `<Label>:Audio`. |
| S5 | C | **Image-Besitzer:** Das Image heisst `ghcr.io/reckja/mxl-audio-player`. Wenn es später unter `ghcr.io/leeo86/` oder einem Projekt-Account liegen soll, bitte jetzt sagen. |

## 5. Was der Player vom Host verlangt

- Linux x86-64, Docker Compose, tmpfs `/Volumes/mxl`, `CLOCK_TAI` mit 37 s Offset.
- Windows mit Docker Desktop geht nur zum Ausprobieren des Web-UI. Die TAI-Zeit stimmt dort nicht, und das Timing ist nicht belastbar.
- Echtzeit-Priorität (`PLAYER_RT_PRIORITY`, höchstens 49) braucht `SYS_NICE`; ohne läuft der Player normal weiter.

## 6. Was der Player Adi anbietet

- Der MXL-Teil (`src/mxlio/`, `scripts/build-mxl.sh`) ist aus dem Mixer übernommen und mit Namensnennung (MIT) in `THIRD_PARTY_NOTICES.md` aufgeführt.
- Der Player nutzt `mxl-nmos` v0.1.1 und die MXL-Bindings am Plattform-Commit `218ddaa`.
- Die offene API (REST und WebSocket) des Players ist für die Verbindung zum Mixer gedacht (Fader Start, Fairlight-Panel).
