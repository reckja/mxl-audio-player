# Handbuch

Anleitung zu aPlay (MXL Audio Player). Jedes Symbol hat einen Tooltip. Icons: [Lucide](https://lucide.dev) (ISC, siehe `THIRD_PARTY_NOTICES.md`). Englisch: [manual.md](manual.md).

## Schnellstart

1. **+** (Player) legt einen Cue-List-Player, eine Cartwall oder einen Stream-Player an.
2. **Mediathek** (Bücher): WAV, FLAC, MP3, AAC/M4A oder OGG hochladen und Dateien auf Cues und Pads ziehen.
3. ⋮ → **Ausgänge**: die Ausgänge hinzufügen, auf die der Player spielt (jeder ist ein NMOS-Sender). Gemischt wird im Audio-Mixer.
4. Cues und Pads im **Edit**-Mode aufbauen.
5. Auf **Show** umschalten: Struktur gesperrt, Dateien im RAM. **GO** startet den Standby-Cue. **PANIC**: zweimal tippen.

## Kopfzeile

Ab 901 px Breite ist die Kopfzeile eine Leiste links (der runde Pfeil unter dem Namen zeigt die Knopfnamen); schmale Bildschirme nutzen den Menü-Knopf.

| Symbol | Was es macht |
| --- | --- |
| **Edit / Show** | Edit: einrichten. Show: Struktur gesperrt, Dateien im RAM, sicher für die Aufführung |
| **PANIC** | Zweimal tippen: stoppt alles mit kurzem Fade |
| <img src="icons/monitor.svg" width="22" height="22" alt=""> Kopfhörer | Monitor: im Browser alles mithören, was die Player live spielen; der Regler daneben stellt nur die Lautstärke dieses Browsers ein |
| CPU, RAM, Audio | CPU, Speicher des Containers und Last des Audio-Threads (nur in der Seitenleiste). Gelb ab 70 %, rot ab 90 %; der Tooltip zeigt die Zahlen, verspätete Blöcke und das Audio im RAM für die Cues |
| **LTC stumm** | Macht den Haupt-LTC-Ausgang stumm, der Timecode läuft weiter (nur mit Haupt-LTC). Rot, solange stumm |
| 🟢 Punkt | Mit dem Server verbunden (rot oder grau: nicht verbunden) |
| <img src="icons/library.svg" width="20" height="20" alt=""> Mediathek | Hochladen, suchen, Dateien auf Cues und Pads ziehen |
| <img src="icons/downmix.svg" width="20" height="20" alt=""> Downmix | Stereo-Downmix des Monitors (siehe Ausgänge) |
| <img src="icons/learn.svg" width="20" height="20" alt=""> Learn | MIDI, RTP-MIDI, OSC und Tasten zuweisen (siehe Steuerung) |
| **Protokoll** | Sendeprotokoll (siehe Protokoll und System) |
| <img src="icons/controls.svg" width="20" height="20" alt=""> Steuerung | Sprache (EN/DE), Zuweisungen, Netzwerk-Eingänge, **Editor-Tasten**, Verzögerung der Vorschau, laufende Version (Kopieren-Knopf; auch Tooltip von «aPlay») |
| Handbuch | Dieses Handbuch in einem neuen Tab: Inhaltsverzeichnis, Suche (Taste `/`, Eingabe / Umschalt+Eingabe springen zwischen Treffern), Markdown-Download. PDF: im Browser *Drucken → Als PDF speichern* |
| <img src="icons/export.svg" width="20" height="20" alt=""> / <img src="icons/import.svg" width="20" height="20" alt=""> | Show exportieren (JSON oder ZIP mit Audio) / Show laden (Edit-Mode, nichts darf spielen) |
| <img src="icons/add-player.svg" width="20" height="20" alt=""> | Player hinzufügen |
| <img src="icons/theme-auto.svg" width="16" height="16" alt=""> <img src="icons/theme-light.svg" width="16" height="16" alt=""> <img src="icons/theme-dark.svg" width="16" height="16" alt=""> | Design: automatisch, hell, dunkel |

![Dialog Steuerung](screenshots/controls-dialog.png)

**Der Monitor braucht:** Der Browser verbindet sich über den Web-Port des Players (`POST /api/v1/whep/…`, geht hinter einem Reverse-Proxy). Der Ton läuft über UDP: `MEDIAMTX_ICE_UDP_PORT` (Standard `8209`) muss vom Browser aus erreichbar sein (im Container oder Pod veröffentlichen, z. B. als `hostPort`), und `NMOS_HOST_ADDRESS` muss die Adresse sein, unter der der Browser den Host erreicht. Kommt kein Ton an, nennt die Seite nach etwa 10 s den UDP-Port. Details: README.

## Player und Cues

Das ⋮-Menü einer Player-Karte: **Umbenennen**, **Ausgänge**, **Panning**, **Timecode**, **Durchlaufen** und **Liste wiederholen** (Cue-Listen), **Webseite**, **Player löschen**; Cartwalls und Stream-Player haben eigene Einträge. **Live stumm** und der Kopfhörer bleiben auf der Karte.

| Symbol | Was es macht |
| --- | --- |
| **GO** | Startet den Standby-Cue, der Standby rückt weiter |
| <img src="icons/c-prev.svg" width="16" height="16" alt=""> <img src="icons/c-play.svg" width="16" height="16" alt=""> <img src="icons/c-pause.svg" width="16" height="16" alt=""> <img src="icons/c-stop.svg" width="16" height="16" alt=""> <img src="icons/c-next.svg" width="16" height="16" alt=""> | Vorheriger Cue, Play, Pause, Stopp, nächster Cue (nur Symbole, mindestens 44 px) |
| **Live stumm** | Player nicht auf den Ausgängen, im Monitor weiter hörbar |
| **Gestoppt**, **Läuft**, **Pausiert** | Zustand des Players. **Web · n**: Browser mit offener eigener Seite |

- **Umbenennen:** neue Namen haben bis zu 24 Zeichen. Auf einer Plattform ändern sich die Labels der Ausgänge mit dem Namen, und geplante Verbindungen finden Sender über das Label; der Dialog warnt deshalb, wenn der Player Ausgänge hat.
- **Ausgänge:** Mono, Stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC. Ein Player spielt nur auf seine eigenen Ausgänge.
- **Reihenfolge:** (Edit) Karte an der Kopfzeile ziehen; auf Touch zuerst etwa 0,3 s halten. Wird in der Show gespeichert.
- **Start auf der Plattform:** mit `PLAYERS_JSON` und ohne gespeicherte Show sind die Player und Ausgänge der Liste von Anfang an da und ganz normale.
- **Panning:** aus, feste Position oder über die Zeit.
- **Timecode:** Timecode und LTC des Players, auf einem eigenen LTC-Ausgang oder dem gemeinsamen **Haupt-LTC** (der zuletzt gestartete Player führt ihn; alle brauchen dieselbe Framerate). Jeder Cue und jede Kachel kann einen eigenen **Timecode-Start** haben (leer = Wert des Players; gleiche Werte bekommen ein ⚠). **Verzögerung (s)** (0–600) lässt den LTC im Modus *Folgt der Wiedergabe* hinter dem Cue herlaufen.
- **Webseite:** eigene Seite des Players: ein/aus, Port, Passwort.
- **Bedienoberfläche:** zeigt den Player auf der Fairlight-Konsole: ein/aus, Kurzname (24), Position in der Konsolenliste, Konsolen, die ihn sehen (leer = alle). Siehe `docs/panel-api.md`.

### Cue-Zeilen

| Symbol | Bedeutung |
| --- | --- |
| <img src="icons/c-grip.svg" width="14" height="14" alt=""> | Ziehen zum Umsortieren (Edit) |
| <img src="icons/c-play.svg" width="14" height="14" alt=""> / <img src="icons/c-stop.svg" width="14" height="14" alt=""> | Diesen Cue jetzt abspielen (Standby bleibt); solange er läuft, stoppt es nur diesen Cue |
| <img src="icons/c-edit.svg" width="14" height="14" alt=""> Stift | Nur Edit-Mode: Cue-Popup öffnen |
| **Standby** (blau) / **Läuft** (grün, Füllung = Position) / **Pause** (orange) | Zustand des Cues |

Die graue Zeile zeigt Layer und Ausgänge. Zeitanzeigen werden bei 5 s Rest **orange**, bei 2 s **rot** (nicht bei pausierten Cues und Loop-Pads). Die Liste scrollt so, dass der laufende Cue an zweiter Stelle steht.

![Cue-Popup](screenshots/cue-popup.png)

### Cue-Popup (Edit)

Oben die Cue-Felder, darunter alle Layer. Der Layer in Bearbeitung ist gross und enthält den Wellenform-Editor; die anderen sind schmale Zeilen (Nummer oder Pfeil anklicken). Der Pfeil des grossen Layers klappt ihn zu, dann sind alle Layer schmal und du siehst, wie viele es sind. Ein Cue mit einem Layer öffnet mit diesem Layer gross, ein Cue mit mehreren öffnet mit allen zugeklappt. Layer am Griff ziehen; **+ Layer** fügt einen hinzu. **Löschen** (Layer, Cue) braucht einen zweiten Druck innerhalb von 3 s («Nochmal drücken»). Änderungen gelten sofort, ausser Bereich, Fades und Kurven des Editors: **Speichern** / **Zurücksetzen**; beim Layer-Wechsel oder Schliessen wird nachgefragt. **Fertig**, Esc oder ein Klick neben das Popup schliessen es. Selten gebrauchte Felder liegen unter **Erweitert** (öffnet sich von selbst, wenn ein Feld vom Standard abweicht, sonst wird die Wahl gemerkt).

- **Vor diesem Cue → Start:** *Sofort* (Standard) oder *auf dem nächsten Schlag / Takt / Marker des laufenden Cues* (sample-genau; braucht ein Beat-Raster oder Marker in der ersten Datei des laufenden Cues; fällt auf *Sofort* zurück, wenn kein solcher Cue läuft, er loopt oder pausiert oder die Stelle mehr als 30 s entfernt ist; nicht für Livemusik). Dann erscheinen **Laufender Cue** und **Ausblenden bei der Übergabe**: Standard ist, dass der laufende Cue genau dort endet, wo dieser startet (2 ms Fade gegen Klicks); wählbar sind harter Schnitt (0), 20 ms, sein eigenes Ausblenden oder weiterspielen. Ein per Übergabe beendeter Cue startet seinen eigenen Nachfolger nicht.
- **Nach diesem Cue:** *Wie der Player* (Standard), *Stopp*, *Auto-Continue*, *Auto-Follow*, dazu eine Wartezeit.
- **Solo** und **Loop**, **Timecode-Start**, **Bei Stopp von Hand: weiter mit dem nächsten Cue** (nach Stopp von Hand, Konsole oder schliessendem Fader-Start; nicht Panic).

| Symbol | Einstellung | Wirkung |
| --- | --- | --- |
| (keins) | Wie der Player | Folgt Durchlaufen des Players |
| (keins) | Stopp | Haltepunkt: der nächste Cue wartet auf GO |
| <img src="icons/c-cont.svg" width="14" height="14" alt=""> | Auto-Continue | Der nächste Cue startet zusammen mit diesem, nach der Wartezeit (z. B. `+1.5 s`) |
| <img src="icons/c-follow.svg" width="14" height="14" alt=""> | Auto-Follow | Der nächste Cue startet, wenn dieser zu Ende ist |
| <img src="icons/c-loop.svg" width="14" height="14" alt=""> | Loop | Spielt bis zum Stopp; kein Auto-Follow |
| <img src="icons/c-solo.svg" width="14" height="14" alt=""> | Solo | Laufende Cues stoppen mit 50 ms Fade |

- **Durchlaufen** (Player): auf jeden Cue mit *Wie der Player*, der von selbst endet, folgt der nächste. Aus: jeder Cue wartet auf GO. Symbol neben dem Kopfhörer.
- **Liste wiederholen:** nach dem letzten Cue geht der Standby zurück auf den ersten; nichts startet von selbst (mit Durchlaufen läuft die Liste endlos). Beide Schalter ändert man im Edit-Mode.
- Von einem Cue läuft nur eine Kopie: erneutes Starten blendet die laufende Kopie aus. Automatische Starts sind etwa alle 100 ms getaktet; Stopp, Panic oder Solo brechen wartende Cues ab; ein pausierter Player startet nichts.
- **Cue-Punkt:** ein Klick in die Positionsleiste setzt ihn; Play startet dort, Stopp springt dorthin zurück. **Umschalt+Klick** setzt ihn ohne Sprung; ein Marker-Strich wirkt wie diese Stelle. Wird vergessen, wenn ein anderer Cue gewählt oder gespielt wird; nicht gespeichert.
- **Loop per Doppelklick** (Edit-Mode, Player gestoppt): ein Doppelklick in die Positionsleiste schaltet den Loop des Standby-Cues, ein Doppelklick zwischen In und Out im Wellenform-Editor den des offenen Cues. Die Leiste zeigt das Loop-Symbol. Ein Cue mit Loop spielt In bis Out lückenlos im Kreis; wo der Sprung knacken würde, werden 2 ms überblendet.
- **Mono-Datei auf Stereo-Ausgang:** der Player fragt *Beide Kanäle* (`1,1`) oder *Nur links*.

### Aus ZIP importieren

⋮ → **Aus ZIP importieren …** (Edit-Mode, Player gestoppt). Das Audio kommt in einen Mediathek-Ordner mit dem Namen des ZIP (gleiche Dateien werden wiederverwendet). Die Cues werden angehängt oder ersetzen die Liste; ein Schalter fügt Dateien hinzu, die die Liste nicht nennt. Eine optionale `audio-files.csv` gibt Reihenfolge und Namen vor:

```
Number,Type,Name,File Target
1,audio,Intro,audio/intro.wav
,section,Break,
2,audio,"Song, live",audio/song.wav
```

Zeilen ohne Ziel oder mit einem `Type` ausser `audio` werden übersprungen; Ziele werden über den Pfad gefunden, ohne Gross-/Kleinschreibung, am Pfadende oder per Dateiname; fehlende werden aufgelistet. Ohne CSV wird jede Audiodatei zu einem Cue in natürlicher Reihenfolge (`2 …` vor `10 …`). Jeder Cue spielt auf dem ersten passenden Ausgang. Eine Zusammenfassung zeigt, was hinzukam oder weggelassen wurde. API: `POST /api/v1/players/{id}/import-zip`.

### Speicher sparen

⋮ → **Speicher sparen …** (Edit-Mode, standardmässig aus): im Show-Modus bleibt nur ein Fenster von Cues dekodiert (Standard 3: der Standby-Cue und zwei danach, mit Wiederholen um den Anfang herum, dazu laufende Cues und der Cue nach jedem; 1–64). Die nächsten Cues laden im Hintergrund, die hinteren werden freigegeben, und die Prüfung beim Wechsel auf Show zählt nur das Fenster. Ein Sprung auf einen noch nicht geladenen Cue zeigt **Wird geladen …** und startet, sobald er bereit ist. Ein Chip auf der Karte zeigt die Option.

### Stream-Player

Play / Stopp, Pegel (auch in Show), grüner Balken = Puffer, zwei dünne Balken = Stream-Pegel L/R, Status (Gestoppt, Verbinde …, Puffere …, Läuft, «Stream fehlt» mit Grund). Eine verlorene Verbindung baut sich von selbst wieder auf.

## Layer, Editor und Marker

Ein Cue hat mehrere Layer, die zusammen sample-genau starten. Der **oberste Layer ist der Master**: Beat-Raster und Marker für *Start auf Schlag* kommen aus seiner Datei, und der Cue endet mit seinem längsten Layer. Ein tieferer Layer, der länger als der Master ist, zeigt «Dieser Layer ist länger als der Master (+x s)» mit **Out an Master anpassen** und eine «Master»-Linie in seiner Wellenform; nichts wird abgeschnitten, Speichern ist nie blockiert. Die **Verzögerung (ms)** in der Layer-Zeile (auch im Editor) lässt einen Layer später starten. In und Out kürzen nur die Datei. Der Pegel eines Layers hat einen Regler und ein dB-Feld (Eingabe übernimmt; Doppelklick auf den Regler, Alt + Klick oder Entf: 0 dB, wie bei jedem Regler mit Standardwert).

Der **Wellenform-Editor** sitzt im grossen Layer (nicht im Show-Modus). Er verändert die Datei nie. Das Pegel-Feld zeigt Spitze und integrierte Lautheit (LUFS) der ganzen Datei.

| Element | Was es macht |
| --- | --- |
| Fade-Griffe | Fade-in und Fade-out mit Kurve |
| In, Out | Gespielter Bereich: Zeit anklicken und tippen, Ränder ziehen oder *In hier* / *Out hier* am Cursor. Die Fade-Zeile erscheint, sobald ein Fade gesetzt oder ein Fade-Griff gewählt ist |
| <img src="icons/c-loop.svg" width="14" height="14" alt=""> **Loop** (`L`) | Wiederholt das Vorhören: den markierten Teil, ohne Markierung In bis Out. **Markieren:** auf dem Zeitlineal ziehen oder Umschalt + Ziehen auf der Wellenform (bei eingeschaltetem Loop genügt Ziehen, auch mit einem Finger). Markieren schaltet Loop ein; die Ränder lassen sich ziehen, ein Klick daneben entfernt die Markierung. In, Out und die Ränder sind auch während des Laufs verschiebbar. Ein Teil ausserhalb von In..Out spielt ohne Fades und Level-Kurve. Nur zum Hören: der Cue selbst loopt mit **Loop** im Cue-Popup |
| **Auswahl als In/Out übernehmen** | Der markierte Teil wird zum gespielten Bereich (gespeichert mit *Speichern*) |
| Zahlenfelder | In, Out, Startverzögerung, Pegel, Fade-in, Fade-out, Warten, Verzögerung, Tempo, Schläge pro Takt, der Zielwert von Normalisieren und die Fades in den Kachel-Einstellungen funktionieren gleich: tippen und Enter (Escape verwirft das Getippte), Pfeiltasten verstellen in Schritten (Umschalt: grosser Schritt, Alt: kleiner Schritt, Bild auf/ab: grosser Schritt), das Wort oder die Einheit seitwärts ziehen verstellt den Wert (rechts = mehr; Umschalt grob, Alt fein), Doppelklick auf das Wort: zurück zum Standard (0; Out: das Ende der Datei, Schläge pro Takt: 4, Normalisieren: −1 dBFS oder −23 LUFS, Fade-out einer Kachel: 10 ms). Das Mausrad verändert nie einen Wert. Zeiten werden als `m:ss.mmm` geschrieben (Stunden erst ab einer Stunde) |
| Pegel, **Normalisieren** | Ein Pegel pro Layer in dB (Schritte 0,5 dB, Umschalt 5 dB, Alt 0,1 dB; Doppelklick auf «Pegel»: 0 dB). Er wirkt **live**: ein laufendes Vorhören folgt sofort (geglättet, ohne Knacken); gespeichert wird mit *Speichern*. In der Layer-Zeile folgt ein laufender Cue dem Regler live. Normalisieren (eingeklappter Block) setzt ihn aus gemessener Spitze oder Lautheit. Schnellwahl-Knöpfe folgen dem Ziel: Lautheit «R128 −23» (EBU R128), −16, −14 LUFS; Spitze −1, −6, −9 dBFS (Sample-Spitze, kein True Peak). Ein Klick füllt nur den Wert (der passende Knopf erscheint gedrückt); «Anwenden» setzt den Pegel. Beim Wechsel des Ziels springt der Wert nur auf −1 dBFS bzw. −23 LUFS, wenn er der Standard des anderen Modus war. Die Messung der ganzen Datei läuft nur auf Klick auf «Messen» im Block (nicht beim Öffnen des Editors; eine sehr grosse Datei braucht viel Speicher und Zeit); bis dahin ist «Anwenden» aus. Schlägt sie fehl, erscheinen «Messung fehlgeschlagen» und «Erneut messen» (keine automatische Wiederholung) |
| **Level-Kurve** | Pegel über die Zeit: Klick fügt einen Punkt hinzu, ziehen, Doppelklick löscht (unten = −∞). **Umschalt** beim Ziehen eines Punkts = ein Viertel der Geschwindigkeit, **Strg/Cmd** = Pegel nicht runden. Gerade in dB zwischen den Punkten, über Pegel und Fades; das Vorhören spielt sie |
| **Pan-Kurve** | Stereo-Position über die Zeit, gleiche Bedienung; Mono = konstante Leistung, Stereo = Balance. Das Vorhören spielt sie nicht |
| **Pan-Kurve (Surround)** | Auf Surround-Ausgängen (3, 6, 8, 10, 12 Kanäle, Mono- oder Stereo-Datei, Panning an): Azimut über die Zeit (−180° … +180°). **Punkt anklicken** öffnet den Lautsprecherring: Azimut, Höhe (10/12 Kanäle), Spreizung, Divergenz, LFE. Den Puck um den Ring ziehen (Azimut) oder zur Mitte (Divergenz; Mitte = gleicher Pegel = 100 %). Tasten: Links/Rechts Azimut, Hoch/Runter Divergenz (Umschalt ×10). «Feste Position» = ein Punkt |
| **Kurve löschen** | Entfernt alle Punkte |
| **Am Cursor teilen** | Schneidet den Layer in zwei Cues (Cue-Liste); der zweite heisst «Name 2»; Kurven werden mitgeschnitten |
| **Exportieren …** | Rendert den Bereich, wie er spielt (Fades, Kurven, Pegel, Layer-Kanäle; ohne Routing und Pan), als WAV 24-bit oder 32-bit float, 48 kHz. *Herunterladen* oder *In Bibliothek speichern* (Edit; fragt vor dem Ersetzen, nie eine Datei, die Cues nutzen); *Diese Datei im Layer verwenden* spielt die neue Datei ganz. Über 4 GiB wird abgelehnt |
| **Beat-Raster** | Für gleichmässige Studioaufnahmen: **Tempo** (bpm), **Tap** oder **Erkennen** (Schätzung aus den ersten 150 s; nach Gehör prüfen, halbes/doppeltes Tempo wird angeboten), **Erster Schlag** (*Am Cursor*), **Schläge pro Takt**. **Am Raster einrasten** (Umschalt beim Marker-Ziehen schaltet es aus). Gehört zur **Datei**, wird von selbst gespeichert (Edit) neben den Markern |
| **Marker** (`M`) | Pro **Datei**, bis 64, nur zum Anschauen und Springen. Name und Zeit in der Liste; ⏵ Cursor, ✕ löschen. Klick auf ein Label: Cursor; ziehen: verschieben (Umschalt: feiner); Entf/Rücktaste auf einem Marker löscht ihn. Werden von selbst in `.<name>.markers.json` gespeichert. Striche in der Positionsleiste des Cues: Klick = Sprung (läuft) oder Cue-Punkt (gestoppt) |

![Beat-Raster und Marker](screenshots/editor-markers-grid.png)

**Vorhören und Tasten:** ein roter Abspielkopf läuft durch die Wellenform; das Pegel-Feld zeigt die Spitze des Vorhörens. **Leertaste** startet/pausiert das Vorhören am Cursor, **L** schaltet den Loop, **1** und **2** zoomen heraus und hinein, **M** setzt einen Marker (Tippen in einem Feld wird nie als Taste genommen). Die Tasten stehen unter **Editor-Tasten** in der Steuerung und sind änderbar (für alle Player gleich). Der Abspielkopf folgt der gemessenen Audio-Verzögerung; **Verzögerung ausgleichen** schaltet das ab (zeigt z. B. «≈ 180 ms»); die Steuerung hat eine optionale *Verzögerung der Vorschau (ms)*.

## Cartwall und Pads

Eine Datei aus der Mediathek auf eine Kachel ziehen (Edit). Eine Kachel im Edit-Mode antippen öffnet ihre Einstellungen; das Dreieck spielt zur Probe.

**Kachel verschieben** (Edit): den Balken mit den Punkten oben in der Kachel auf eine andere Kachel ziehen (Maus, Finger oder Stift); der Rest der Kachel öffnet weiterhin die Einstellungen. Eine leere Kachel übernimmt sie, mit einer belegten tauscht sie den Platz; alle Einstellungen gehen mit. Für eine andere Bank die Kachel über deren Reiter halten, bis die Bank aufgeht, dann auf einer Kachel ablegen; Ablegen an einem anderen Ort oder Escape lässt alles, wie es war. Spielt die Cartwall, kommt zuerst die Frage *Stoppen und ändern*. Verschieben geht nur innerhalb desselben Players. Tasten, MIDI, OSC und andere Steuerungen gehören zum Platz im Raster, nicht zur Kachel.

| Symbol oder Farbe | Bedeutung |
| --- | --- |
| Kachelfarbe | In den Kachel-Einstellungen gesetzt |
| **Bereit** / **Läuft** (grün, Balken unten; am Ende orange und rot) / **Blendet aus** (orange) / **Fehlt** (Datei nicht in der Mediathek) | Zustand |
| <img src="icons/c-gear.svg" width="14" height="14" alt=""> | Kachel-Einstellungen: Datei, Ausgang, Pegel, Modus, Fades, Gruppe |
| <img src="icons/c-more.svg" width="14" height="14" alt=""> | Cartwall-Menü: **+ Bank**, **Bank umbenennen**, **Rastergrösse …**, **Bank löschen**, **Vollbild**, danach die Player-Einträge |
| <img src="icons/pad-gate.svg" width="14" height="14" alt=""> **Gate** | Spielt nur, solange gehalten |
| <img src="icons/pad-toggle.svg" width="14" height="14" alt=""> **Toggle** | Druck startet, nochmal Druck stoppt |
| <img src="icons/pad-loop.svg" width="14" height="14" alt=""> **Loop** | Spielt bis zum Stopp |
| **One-Shot** | Spielt einmal |

**Bei erneutem Druck:** *Neustart* (Standard), *Ignorieren* oder **Überlagern**: jeder Druck startet eine neue Instanz obendrauf (ein Applaus wird voller; bis zu 16, dann blendet die älteste aus). Es gibt keinen Limiter, lass Reserve.

**Fader-Start eines Pads** (Kachel-Einstellungen → *Erweitert* → **Fader-Start …**): dieselben Quellen wie beim Player. Fader öffnet: Pad starten oder nichts (mit Überlagern fügt jedes Öffnen eine Instanz hinzu). Fader schliesst: die vom Fader gestarteten Instanzen blenden aus (mit dem Fade-out des Pads), stoppen sofort oder spielen weiter; ein von Hand gestartetes Pad spielt weiter. Pads und Player mit derselben Quelle teilen sich eine Verbindung.

![Kachel-Einstellungen](screenshots/pad-dialog.png)

![Cartwall-Menü](screenshots/cartwall-menu.png)

## Show-Modus und Nur lesen

Der Show-Modus sperrt die Struktur (keine Stifte, kein Editor, kein Import, Upload oder Export); Spielen, Pegel, Monitor und Zuweisungen funktionieren. Ein beim Umschalten offenes Cue-Popup schliesst sich.

**Positionsleiste der eigenen Seite** (`/player/<id>`, Cue-Liste): sie zeigt die Wellenform des obersten Layers mit dem Bereich In bis Out und den Fades; Klick und Umschalt+Klick wirken wie in der Hauptansicht. Ein Doppelklick schaltet den Loop des Standby-Cues: Edit-Mode, Player gestoppt, «Nur lesen» aus. Im Show-Mode ist nur das Loop-Symbol zu sehen. Auf dem eigenen Port des Players gibt es weder Wellenform noch Doppelklick.

**Nur-Lesen-Ansicht** (eigene Seite eines Players, `/player/<id>`, nie in der Haupt-App): der kleine Knopf «Nur lesen» (Auge) in der Ecke lässt diesen Browser im Show-Modus nur zuschauen. GO, Transport, Cue- und Pad-Tasten, Pegel, Monitor und Tasten sind gedimmt und tun nichts; Positionen, Pegelanzeigen und Zeiten bleiben live; der Knopf wird zum Schild «NUR LESEN» (antippen schaltet aus). Im Edit-Mode ohne Wirkung. Pro Browser, standardmässig aus. Es ist ein Komfort, keine Sperre: die Server-API bleibt offen.

## Ausgänge, Monitor, Routing und Downmix

**Meter-Bridge** (rechts, auf schmalen Bildschirmen unten; der runde Griff schaltet *normal*, *schmal*, *ausgeblendet*, wird gemerkt): ein Rahmen pro Player in seiner Farbe (die Kopfzeile der Karte hat dieselbe), ein grauer Rahmen für **Haupt-LTC**, eine Gruppe pro Ausgang, kein Meter für einen unbenutzten Ausgang.

| Element | Bedeutung |
| --- | --- |
| Balken | Einer pro Kanal, −60 … 0 dBFS, weisse Linie = Peak-Hold; grün, gelb, rot = normal, hoch, nahe Vollaussteuerung |
| Roter Ring um einen Balken | Dieser Kanal hat 0 dBFS oder mehr erreicht (Übersteuerung), während die Seite offen war. Der Ring bleibt, bis du das Meter des Ausgangs anklickst (pro Browser; beim Zeigen darauf siehst du die Kanäle) |
| Kanalnamen | M, L R, L R C, 5.1 = L R C LFE Ls Rs, 7.1 = … Lss Rss Lrs Rrs, +Ltf Rtf Ltr Rtr bei .4; andere nummeriert |
| Kopfhörer an einem Ausgang | Diesen Ausgang im Browser mithören: sein Stereo-Downmix, wie gesendet (Mono auf beiden Seiten). Mehrere können an sein, summiert über einen weichen Limiter. Ein Player auf *Live stumm* ist dort nicht zu hören |
| **Stream** | Eigener Audiopegel eines Stream-Players, vor dem Ausgang |
| «→ Name» | Empfänger, die mit dem Sender des Ausgangs verbunden sind (NMOS-Registry), oder «nicht verbunden» |

**Routing-Matrix.** Im Cue-Popup hat der grosse Layer **Routing …**: eine Kanalliste mit einer Zeile pro Dateikanal, seinen Zielen (Ausgang · Kanal, Pegel in dB, entfernen mit ×) und **+ Ziel**; das Dreieck vor «Kanal-Routing» klappt die Liste zu. Ein Kanal kann mehrere Ziele speisen, auch auf mehreren Ausgängen, sample-genau. **Matrix …** ist die Expertenansicht: Dateikanäle als Zeilen, alle Ausgänge des Players als Spalten. Ein Klick auf eine Zelle schaltet an (0 dB) / aus; Doppelklick oder Tippen, oder das Mausrad (Umschalt: grober), setzt den Pegel. Presets (1:1, ITU 5.1, Film 5.1 für L C R Ls Rs LFE, Mono → Stereo, Stereo → Mono) füllen den daneben gewählten Ausgang; **Fertig** speichert. **Routing löschen** geht zurück auf einen Ausgang mit dem Kanalfeld. Es ersetzt die einfache Kanalwahl und das Pan dieses Layers; mindestens eine Zelle ist nötig. API: `routing` eines Layers, `POST /api/v1/routing/preset`.

![Routing-Matrix](screenshots/routing-matrix.png)

**Downmix** (Kopfzeile): das Preset, das der Monitor benutzt, wie im Audio-Mixer: Name, *Matrix von [Format] auf [Stereo]* und eine Tabelle (Zeilen = Ausgangskanäle, Spalten = Eingangskanäle). Zellen sind dB: −120 … +24, `off` oder `-inf` tippen; Pfeiltasten wechseln die Zeile. Umrahmte Zellen weichen von der Referenz ITU-R BS.775 ab; «Geänderte Paare» listet sie auf. **Anwenden** (sofort live), **Rückgängig**, **Paar auf Referenz**, **Exportieren** (Mixer-Format), **Importieren …** (Preset oder ganze Mixer-Einstellungen), **Zurück auf Referenz**. Es ist ein Preset aktiv; nach einer Änderung heisst es «Custom».

## Steuerung

- **Learn:** ein Bedienelement anklicken, dann eine Taste, eine MIDI-Note oder einen Fader, eine RTP-MIDI- oder OSC-Nachricht betätigen (Edit-Mode). Die Zuweisungen gehören zu diesem Browser, nicht zur Show; im Show-Modus funktionieren sie, nur Lernen und Ändern sind gesperrt. **Taste ändern** bearbeitet eine gelernte Taste. Die Steuerung listet sie auf, dazu die Netzwerk-Eingänge (RTP-MIDI, OSC).
- **Fader-Start** (Cue-List-Player, ⋮-Menü): der Player folgt einem Mixer-Fader. Quelle: NMOS-IS-07-Event-Source (`ws://…`, Source-ID) oder TSL-UMD-Tally 3.1/5.0 (Port, Screen, Display-Index, Lampe, Farbe; das Mischpult sendet an den Player). Öffnet: Standby-Cue abspielen, Go oder nichts. Schliesst: Stopp, Pause oder nichts. Der Dialog zeigt die Verbindung und den Faderzustand; beim Verbinden startet nichts. Schwelle, TSL-Screen usw. stehen unter *Erweitert*.
- **Bedienoberfläche** und **API:** `docs/api.md` (REST und WebSocket, auch `GET /fader-start`), `docs/panel-api.md` (Konsole).

![Dialog Fader-Start](screenshots/fader-start.png)

## Mediathek, Import und Export

- **Mediathek:** per Knopf oder Ziehen hochladen; Dateien bleiben, wie sie sind (keine Umwandlung). Im Show-Modus werden alle Cue-Dateien in den RAM dekodiert (bei Bedarf auf 48 kHz umgerechnet); die Prüfung nutzt `PRELOAD_RESERVE_MB`.
- **Kanäle** (Dateien mit zwei oder mehr Kanälen, Edit-Mode): was auf welchem Kanal liegt, einmal an der Datei festgelegt und für jeden Player gültig. Eine Stereo-Datei ohne Belegung ist ein Stereopaar und spielt wie bisher als ein Stereo-Layer. Sind die zwei Kanäle zwei verschiedene Signale (zum Beispiel Kommentar links, Atmo rechts), legst du jeden in eine eigene Mono-Gruppe: Die Datei wird dann zu zwei Layern, je auf einem Mono-Ausgang.
  - **Hören** bei einem Kanal spielt nur diesen im Browser, mono auf beiden Ohren (kein Ausgang). *Mehrere* oder Umschalt + Klick nimmt Kanäle dazu: Du hörst deren Summe. Nichts gewählt: alle Kanäle zusammen. **Abspielen / Pause** (Leertaste); zum Springen auf die Zeitleiste oder eine Wellenform klicken oder ziehen. Zum Hören wird die ganze Datei in den RAM geladen, wie im Editor.
  - Die Matrix: Zeilen sind die Kanäle, Spalten die Plätze der Gruppen. Ein Klick in eine Zelle legt den Kanal dorthin. Jeder Kanal bekommt einen **Namen** (frei oder aus der Liste L R C LFE …).
  - **Gruppen** (unten, **+ Gruppe**): Name und Art des Ausgangs (Mono, Stereo, 5.1 …). Eine Gruppe ist für einen Ausgang gedacht, zum Beispiel «Stereo-Mix» = 1-2, «Kommentar» = 3. Jeder Platz braucht einen Kanal; Kanäle ohne Gruppe werden aufgelistet und nicht gespielt.
  - Der Dialog öffnet mit einem Vorschlag; **Erkennen** macht ihn neu. Er kommt aus der Kanalmaske der WAV-Datei, den Spurnamen und dem Ton: Stille Kanäle und Kopien (`= 3`: gleich wie Kanal 3) bleiben draussen, ähnliche Nachbarn werden ein Stereopaar. Bei zwei Kanälen steht «Stereo», ausser ein Kanal ist still oder beide sind gleich (dann eine Mono-Gruppe) oder sie sind unabhängig und im Pegel deutlich verschieden (dann zwei Mono-Gruppen). Er kann falsch sein: bitte durch Anhören prüfen. Bei einer langen Datei dauert es eine Weile (die ganze Datei wird einmal gelesen).
  - **Wirkung:** Eine Datei, die in eine Cue-Liste gezogen wird (oder mit **+ Cue** / **+ Layer** dazukommt), bekommt einen Layer pro Gruppe, jeden auf dem Ausgang seiner Art (mehrere Gruppen gleicher Art: auf mehrere solche Ausgänge, solange es welche gibt). Der Layer zeigt den Namen seiner Gruppe. Ohne Belegung öffnet sich zuerst der Dialog (**Speichern und weiter**); eine Stereo-Datei ohne Belegung wird nicht gefragt und bleibt ein Stereo-Layer.
  - **Warnung «Kein …-Ausgang in diesem Player»:** Der Player hat keinen Ausgang dieser Art. Der Layer wird trotzdem angelegt und spielt auf einem anderen: der Reihe nach, so viele Kanäle wie passen (Mono auf beiden Seiten eines Stereo-Ausgangs). Ausgang und Kanäle im Layer setzen (*Kanäle* oder *Routing …*), oder den Ausgang anlegen und die Datei nochmals ziehen.
  - **Cartwall:** Eine Kachel hat einen Layer und spielt die grösste Gruppe, die auf einen Ausgang der Cartwall passt; ein Hinweis nennt die Gruppen, die wegfallen.
  - **Speichern** legt die Belegung neben die Datei (`.<name>.markers.json`, zusammen mit Markern und Beat-Raster). Die Audiodatei wird nicht verändert. Bestehende Cues bleiben, wie sie sind.

![Dialog Kanäle: Kanäle anhören und in Gruppen legen](screenshots/channels-dialog.png)

![In einen Player ohne Mono-Ausgang gezogen: Hinweis und Warnung](screenshots/channels-drop.png)

- **Show exportieren / Show laden:** JSON oder ZIP mit Audio (Edit-Mode, nichts darf spielen).
- **Aus ZIP importieren:** siehe Player und Cues.

## Protokoll und System

**Protokoll** (Kopfzeile, standardmässig aus): mit **Protokoll aufzeichnen** wird jeder Start, Stopp von Hand, jedes natürliche Ende und jedes Panic eines Cues oder Pads geschrieben, mit Datum und Zeit, Timecode, Player, Cue, Dateien und Auslöser (Bildschirm, API, Fader, automatisch, MIDI, Taste oder der Header `X-Source`). **Nur im Show-Modus protokollieren** (standardmässig an): im Edit-Mode wird nichts geschrieben; der Dialog sagt «Wartet auf den Show-Modus.». Grenzen: aufbewahrte Tage (30), Grösse (50 MB, die ältesten Tage gehen zuerst), Stopp unter freiem Platz (100 MB); an einer Grenze pausiert das Protokoll und sagt es. Herunterladen: heute, 7 Tage oder alles (CSV), oder alles (JSON); filtern nach Player und Datum; löschen (Edit-Mode, fragt vorher); «Warnungen und Fehler» listet die letzten Meldungen des Programms. Es liegt im State-Ordner und gehört nicht zur Show.

![Protokoll-Dialog](screenshots/log-dialog.png)

## Fehlersuche

| Problem | Prüfen |
| --- | --- |
| Kein Ton im Monitor | UDP-Port `MEDIAMTX_ICE_UDP_PORT` erreichbar, `NMOS_HOST_ADDRESS` richtig; etwa 10 s auf die Meldung warten |
| Show-Modus startet nicht | Der Dialog nennt den Grund (fehlende Dateien, zu wenig Speicher); **Speicher sparen** versuchen |
| «Zu wenig Speicher für …» beim Hinzufügen einer Datei | Dateien in Cues und Pads liegen dekodiert im RAM: rund 23 MB pro Minute in Stereo, 92 MB mit 8 Kanälen. Cues entfernen, die Datei kürzen oder das Speicherlimit des Players erhöhen lassen |
| Ein Cue startet nicht | Player pausiert oder *Live stumm*; Datei fehlt (**Fehlt**); *Nur-Lesen-Ansicht* auf der eigenen Seite |
| Fader-Start tut nichts | Verbindungszustand im Fader-Start-Dialog; beim Verbinden startet nichts von selbst |
| «Server nicht erreichbar (503)» | Der Server oder der Proxy davor startet neu oder ist aus (502, 503, 504); einen Moment warten. Der Wellenform-Editor hat **Erneut versuchen**; nichts wird automatisch wiederholt |
| Verspätete Blöcke | Audio-Balken über 70 %; CPU, RAM und die Zahl der verspäteten Blöcke im Tooltip prüfen |
