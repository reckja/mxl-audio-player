# MXL Audioplayer – Spezifikation

Stand: 9. Dezember 2026. Diese Datei führt das Manifest („Architektur und Anforderungen“, Stand 4. und 9. Dezember) und das Bedienkonzept aus den Planungsgesprächen zusammen. Sie ist die Spezifikation für die Umsetzung des Audioplayers auf der MXL-Plattform und der Startpunkt für den Coding-Agenten.

Kennzeichnung: **(Vorschlag)** heisst, dass der Punkt noch nicht mit dem Owner abgestimmt ist. `TODO_…` heisst, dass ein Name oder Wert offen ist und nachgefragt werden muss.

Aufbau: Die Abschnitte bis „Vorbilder, Lizenz und nicht in der ersten Version“ beschreiben die Funktion. Danach folgen die Regeln, die für jede Medienfunktion der Plattform gelten: MXL-Fakten für Audio, der Plattform-Vertrag V1–V14 mit Widgets, die Einstellungen, wie die Plattform den Player einsetzt, Repository-Regeln, Release-Workflow und Hinweise für den Coding-Agenten. Am Schluss stehen die offenen Fragen und die Reihenfolge der Umsetzung.

## Ziel und Überblick

Der Audioplayer ist eine Open-Source-Komponente für die MXL-Plattform. Er spielt Mono bis Immersive (7.1.4+) plus mehrere Stereo-Backing-Tracks synchron ab, ist vollständig über eine offene API steuerbar und bringt ein eigenes Web UI mit.

Kernfunktionen:

- Mehrere unabhängige Player in einem Web UI, als Cue-List-Player oder Cartwall-Player, frei anordenbar
- Pro Player eine eigene Ausgangsbelegung (zum Beispiel 5.1, Stereo und zwei Mono-Ausgänge gleichzeitig)
- Cues mit mehreren Layern (Playback, Click, In-Ear, Hidden Tracks), sample-genau synchron
- Timecode-Generator und LTC-Ausgabe pro Player
- Cartwall mit grossen Touch-Kacheln für Instant-Playback
- Einfache Editierfunktionen direkt an der Hüllkurve (In/Out, Fades, Pegel, Normalisieren)
- Meter pro Ausgangskanal mit Anzeige des NMOS-Routings
- Edit-Mode zum Vorbereiten, Show-Mode mit vollständigem Preload in den Arbeitsspeicher
- Panic-Button, der alles Audio stoppt
- Vorhören und PFL direkt im Browser per WebRTC
- Shows speichern, laden, exportieren und importieren, auf Wunsch als Paket mit allen Audiodateien
- MIDI und Tastaturkürzel im Browser mit Learn-Modus
- Ausfallsicherheit: Die Engine läuft unabhängig vom UI und stellt nach einem Neustart den Zustand wieder her
- Steuerung vom Fairlight-Panel und per Fader Start des Audio-Mixers, alles über die API
- Paketierung als DMF-Image, Open Source unter MIT-Lizenz wie die anderen MXL-Projekte

## Audio-Engine

Die Engine ist der zentrale Dienst. Sie hält die Player, spielt Audio mit einer gemeinsamen Zeitbasis aus und stellt API und Meter-Daten bereit.

**Ausgangsbelegung pro Player:** Jeder Player hat eine feste Ausgangsbelegung, zum Beispiel ein 5.1-Block, ein Stereo-Paar und zwei Mono-Ausgänge gleichzeitig, auch mehrere Ausgänge desselben Formats. Jeder Ausgang hat einen stabilen Schlüssel, einen Namen (Playback, Click, In-Ear …) und eine feste Kanalzahl. Die Belegung ist von Player zu Player verschieden (siehe „Bedienkonzept und Layout“).

**Kanalformate:** Mono, Stereo, 5.1, 7.1, 5.1.4, 7.1.4 und grösser (frei konfigurierbare Kanalzahl).

**Cue mit Layern:** Ein Cue besteht aus beliebig vielen Layern, zum Beispiel Playback (Surround oder Stereo), mehrere Stereo-Backing-Tracks, Click, In-Ear-Ansagen und Hidden Tracks. Jeder Layer wird einem Ausgang des Players zugewiesen und hat eigenen Pegel und Mute. Verschiedene Layer können verschiedene Dateien und Formate nutzen. Ein einziger Cue-Start löst alle Layer aus: Play startet sie sample-genau synchron von einer gemeinsamen Position. Pause, Stop und Seek wirken immer auf alle Layer zusammen.

**Mehrere Player:** Beliebig viele unabhängige Player-Instanzen, jede mit eigener Playlist, eigenem Transportzustand und eigenen Ausgängen.

**Timecode:** Pro Player ein Timecode-Generator (Start-Offset, Framerate, Free-Run oder an die Wiedergabe gekoppelt) und optional die Wiedergabe einer Timecode-Spur aus einer Datei. Die Ausgabe erfolgt als LTC-Audiosignal. Der LTC läuft als einzelner Audiokanal im NMOS-Routing der Plattform, als eigener Mono-Sender pro Player (Label z. B. `<Player> LTC`). Ein ST-2110-Timecode-Signal entsteht nicht im Player, sondern über ein Gateway der Plattform, das dafür um LTC erweitert werden muss.

**Timecode-Anzeige im Web UI:** Das Web UI zeigt den Timecode jedes Players als `HH:MM:SS:FF`, live über den WebSocket (Zustand vom Server, nicht im Browser gerechnet). Dazu stehen Framerate, Modus (Free-Run oder gekoppelt) und Zustand (läuft, gestoppt). Die Anzeige ist im Player-Fenster eingebaut und lässt sich als grosse Einzelanzeige öffnen, die aus der Distanz lesbar ist. **(Vorschlag)** Zusätzlich ein Widget `timecode` (`?player=`, siehe V13).

**Metering:** Pro Player und Ausgangskanal Peak, RMS und optional LUFS. Die Engine berechnet die Werte getrennt vom Audiopfad und sendet sie mehrmals pro Sekunde per WebSocket ans Web UI. Der Audiopfad darf davon nie beeinflusst werden.

**Anforderungen an den Audiopfad:** Echtzeitfähig, keine Speicher-Allokation und keine Dateizugriffe im Audio-Thread, feste Puffergrösse, definierte Latenz. Alle Dateien einer Show liegen dekodiert im Arbeitsspeicher.

## Mediathek, Edit-Mode und Show-Mode

Das System kennt zwei Betriebsarten. Im Edit-Mode wird vorbereitet, im Show-Mode wird gespielt.

**Mediathek (Datenbank):**

- Upload von Audiodateien über das Web UI, auch per Drag and Drop, Löschen, Umbenennen, Suchen, Tags
- Beim Upload analysiert die Engine jede Datei: Format, Sample-Rate, Länge, Kanalzahl, Hüllkurve für die Wellenform, Peak und LUFS
- Metadaten und Projektstruktur liegen in einer Datenbank (SQLite genügt), die Audiodateien im Dateisystem
- Eine Datei kann in mehreren Cues und Kacheln verwendet werden; Löschen einer verwendeten Datei braucht eine Warnung
- **Kanalbelegung pro Datei:** Was auf den Kanälen einer Datei mit zwei oder mehr Kanälen liegt, wird einmal an der Datei festgelegt und gilt für alle Player: ein Name pro Kanal und Gruppen (Name, Kanäle, Art des Ausgangs wie Stereo oder 5.1). Der Server macht einen Vorschlag (Kanalmaske, Spurnamen, stille und gleiche Kanäle, Stereopaare), ein Mensch bestätigt oder ändert ihn. Gespeichert im versteckten Seitenfile neben Markern und Beat-Raster; die Audiodatei bleibt unverändert

**Edit-Mode:**

- Dateien suchen und zu Cues, Layern und Cartwall-Kacheln hinzufügen
- Playlisten anlegen und ordnen, je Player
- Layer pro Cue definieren (Playback, Click, In-Ear, Hidden Tracks) und Ausgängen zuweisen
- Editierfunktionen an der Hüllkurve
- Player hinzufügen, anordnen und löschen, Ausgangsbelegung ändern

**Show-Mode:**

- Beim Wechsel in den Show-Mode lädt die Engine alle benötigten Dateien dekodiert in den Arbeitsspeicher
- Ein Preload-Check meldet fehlende Dateien, nicht unterstützte Formate und zu wenig Speicher, bevor der Show-Mode freigegeben wird (Speicherlimit siehe V12)
- Im Show-Mode ist alles gesperrt, was den Ablauf verändern könnte: kein Upload, kein Löschen, keine Änderung an Cues, kein Ändern von Layout oder Ausgangsbelegung, kein Hinzufügen oder Löschen von Playern, kein Speichern, Laden, Export und Import, kein Drag and Drop, kein Ändern von MIDI-Zuordnungen
- Transport, Pegel und Mute bleiben bedienbar, ebenso Panic und PFL
- Ein Zurückwechseln in den Edit-Mode braucht eine bewusste Bestätigung

## Shows speichern, laden, exportieren und importieren

Eine Show umfasst Layout, Player mit Ausgangsbelegung, Cues, Layer, Cartwall-Kacheln, Einstellungen und die zugehörigen Audiodateien.

- **Speichern und Laden:** Eine Show lässt sich benennen, speichern und wieder laden. Das Laden ersetzt das aktuelle Projekt
- **Automatisches Speichern:** Im Edit-Mode wird laufend gesichert, damit nach einem Absturz nichts verloren geht
- **Export der Struktur:** Die JSON-Datei allein, ohne Audio (`GET /api/v1/config/export`, siehe V10), zum Beispiel für Backups oder Versionierung mit Git
- **Export als Paket:** Eine ZIP-Datei mit der JSON-Datei und einem Ordner mit allen Audiodateien, unverändert
- **JSON-Format:** Lesbar, mit Versionsnummer des Formats, damit ältere Shows später importierbar bleiben
- **Import:** Die Engine prüft, ob alle Dateien vorhanden sind, und meldet fehlende. Dateien, die schon in der Mediathek liegen, werden per Prüfsumme erkannt und nicht doppelt gespeichert
- **Nur im Edit-Mode:** Speichern, Laden, Export und Import sind im Show-Mode gesperrt
- **API:** Eine Show lässt sich auch über die API laden und exportieren

## Editierfunktionen

Die Bearbeitung ist nicht destruktiv: Die Originaldatei bleibt unverändert, die Engine speichert nur Parameter pro Clip und wendet sie bei der Wiedergabe an. Audacity dient nur als Vorbild für den Funktionsumfang. Code aus Audacity wird nicht übernommen, weil der Player unter MIT-Lizenz steht. Die Algorithmen (Fades, Normalisieren) sind Standard und werden eigenständig neu geschrieben.

- **Hüllkurve:** Wellenform-Ansicht mit Zoom und Scrollen, berechnet beim Upload
- **In- und Out-Punkt:** Start und Ende des abgespielten Bereichs, per Marker oder numerisch
- **Fade-in und Fade-out:** Länge und Kurvenform (linear, logarithmisch, S-Kurve)
- **Pegel:** Gain in dB pro Clip und pro Layer
- **Normalisieren:** Auf einen Ziel-Peak oder einen Ziel-LUFS-Wert, Vorschau des berechneten Gains vor dem Anwenden
- **Vorhören** direkt im Editor, siehe „Vorhören im Browser“. Mit **Loop** wiederholt das Vorhören den markierten Teil (ohne Markierung In bis Out), auch während Ränder gezogen werden; der markierte Teil lässt sich als In und Out übernehmen. Das Markieren dient nur dem Hören und wird nicht gespeichert

Später denkbar: Marker und Cue-Punkte in der Datei, gespeicherte Loop-Bereiche innerhalb von In und Out (Intro, dann Schleife), Crossfade zwischen Clips.

## Panning (Surround-Pan wie im Audio-Mixer)

- Panning wird **pro Player** beim Anlegen gewählt (Assistent) und lässt sich in der Player-Kopfzeile ändern: **aus** (Standard), **fest** (eine Position pro Layer) oder **über die Zeit** (Stützpunkte). Ist es aus, liegen Layer wie bisher Kanal für Kanal auf ihrem Ausgang. API: `PUT /api/v1/players/{id}/panning {mode}`.
- Ein Layer mit `pan` (Liste von Stützpunkten) wird im Lautsprecherring seines Ausgangs positioniert. Die Werte sind die des Surround-Panners des Mixers: `azimuth_deg` (-180 bis 180, C = 0, L = -30, Ls = -110, im Uhrzeigersinn positiv Richtung R), `elevation_deg` (0 bis 90, nur bei Ausgängen mit Höhenlautsprechern), `spread_pct` und `divergence_pct` (0 bis 100), `lfe_db` (-100 = aus bis +10) und `lfe_only`. Jeder Stützpunkt trägt `frame` (Frames im gespielten Bereich).
- Ausgänge: 3 Kanäle (L R C), 6 (5.1: L R C LFE Ls Rs), 8 (7.1: L R C LFE Lss Rss Lrs Rrs), 10 (5.1.4: 5.1 plus Ltf Rtf Ltr Rtr), 12 (7.1.4: 7.1 plus Ltf Rtf Ltr Rtr). Winkel: Lss/Rss ±90, Lrs/Rrs ±135, Höhenlautsprecher ±45 vorne und ±135 hinten. Andere Kanalzahlen haben kein Panning. Mitte-LFE: der LFE-Kanal bekommt nur das Signal des `lfe_db`.
- Rechnung (für dieses Projekt geschrieben, bis zur Abstimmung mit dem Mixer eine Annäherung): konstante Leistung zwischen den zwei Lautsprechern neben der Quelle; Spread als Fächer von neun Quellen um den Azimut (bis ±90° bei 100 %); Divergence als Mischung der Leistung Richtung Gleichverteilung auf alle Lautsprecher des Rings; Höhe als Leistungsaufteilung zwischen Ohrhöhen- und Höhenring. Ein Stereo-Layer wird als zwei Quellen bei ±30° um den Azimut gelegt und behält links und rechts, wenn er nach hinten wandert; am Rand (90°) wird das Bild zum Punkt und öffnet sich gespiegelt. Mono-Layer sind eine Quelle.
- Über die Zeit wandern alle Werte linear zwischen den Stützpunkten (Azimut im Wertebereich -180 bis 180, den Weg bestimmen die Zwischenpunkte), davor und danach bleiben sie stehen. Fest: genau ein Stützpunkt. Über die Zeit: 1 bis 64 Stützpunkte mit streng steigender Zeit. Die Prüfung liegt im Server (Fehler 400), Panning wirkt sample-genau im selben Block wie der Layer; innerhalb eines Blocks (5 ms) werden die Gains linear überblendet.
- Nur Mono- und Stereo-Layer (nach der Kanalwahl) lassen sich positionieren. Das Panning sitzt vor dem Monitor-Downmix.
- Bedienung wie im Dialog «Surround Pan» des Mixers: Ring mit den Lautsprechern, ziehbarer Punkt (Grösse = Spread), Höhenregler, Divergence, LFE, «Nur LFE»; über die Zeit eine Zeitachse mit Start links und Ende rechts und beliebig vielen Punkten dazwischen, jeder Punkt mit eigener Position.

## Cartwall (Instant-Buttons)

Eine Cartwall ist ein Raster aus grossen Touch-Kacheln. Ein Tipp startet den Clip sofort, in der Art von Radio-Cartwalls und Live-Soundboards.

- Mehrere Seiten (Bänke) mit frei wählbarem Raster, Kachelfarbe und Beschriftung
- Jede Kachel enthält einen Clip oder einen Cue mit eigenen Layern; die Layer werden den Ausgängen des Cartwall-Players zugewiesen
- **Start-Modi:** One-Shot, Loop, Gate (spielt nur solange gedrückt), Toggle
- Pro Kachel: Pegel, Fade-in und Fade-out, In/Out-Punkt, Ausgang
- **Verhalten bei erneutem Druck:** Neustart, Stopp, ignorieren (einstellbar pro Kachel)
- **Gruppen:** Kacheln einer Gruppe schliessen sich gegenseitig aus (Choke), zum Beispiel für Jingles
- Fortschrittsanzeige und Restzeit direkt auf der Kachel
- **Kacheln verschieben (nur Edit-Mode):** Eine belegte Kachel lässt sich an ihrem Griffbalken per Drag and Drop auf eine andere ziehen, auch in eine andere Bank desselben Players. Ein leeres Ziel übernimmt sie, mit einem belegten tauscht sie den Platz, ohne Rückfrage; alle Einstellungen gehen mit. Gespeichert wird in einem Schritt, und nur bei gestoppter Cartwall
- Alle Dateien einer Cartwall werden im Show-Mode vorab in den Arbeitsspeicher geladen, damit die Latenz beim Antippen minimal bleibt
- Jede Kachel ist über dieselbe API auslösbar wie ein Player, also auch vom Fairlight-Panel oder von Fader Start

**Kachel im UI (Vorschlag):**

- Beschriftung, Farbe und Dauer sichtbar, dazu ein Fortschrittsbalken während der Wiedergabe
- Zustände mit klaren Farben: bereit, läuft, ausklingend, fehlt (Datei nicht geladen)
- Grosse Trefferfläche für Touch, Auslösung beim Antippen, nicht erst beim Loslassen
- PFL-Knopf klein in der Ecke der Kachel, damit er nicht mit dem Start verwechselt wird
- Kachel-Einstellungen (Start-Modus, Pegel, Fades, Gruppe) öffnen sich nur im Edit-Mode, per Doppeltipp oder Einstellungs-Symbol

## Cue-List-Player (Vorschlag)

- Liste der Cues untereinander, je Zeile: Nummer, Name, Dauer, Layer-Symbole, Status
- Ein markierter Cue ist der nächste, der bei Go startet (Standby); der laufende Cue ist farblich hervorgehoben
- **Go-Taste:** Ein grosses Go löst den Cue aus, der als nächster auf Standby steht. Danach rückt die Markierung zum folgenden Cue vor
- Transport: Play, Pause, Stop, Vor, Zurück, dazu eine Positionsleiste mit grosser Restzeit
- **Play bei laufendem Cue:** Standardmässig wird der Befehl ignoriert. Pro Player einstellbar sind ausserdem Neustart und Pause
- **Nachlauf-Verhalten:** Pro Cue wird eingestellt, was danach passiert: Stopp (nichts folgt), Auto-Continue, Auto-Follow oder Loop. Bei Auto-Continue startet der nächste Cue, sobald der aktuelle startet, optional nach einer einstellbaren Wartezeit. Bei Auto-Follow startet der nächste Cue erst, wenn der aktuelle fertig ist, ebenfalls optional nach einer Wartezeit. Mit Auto-Continue und einer passenden Wartezeit lässt sich auch eine Überblendung bauen Ein Cue mit Loop spielt In bis Out sample-genau im Kreis; knackt der Sprung, wird er über 2 ms überblendet. Im Edit-Mode schaltet ein Doppelklick auf den Positionsbalken den Loop um
- **Solo:** Ein Cue kann als Solo markiert werden: Beim Start beendet er die laufenden Cues des Players mit kurzem Fade (50 ms). Im Cue-Zeilen-UI zeigen Symbole Loop, Solo, Auto-Continue und Auto-Follow
- **Anzeige:** Die Cue-Liste scrollt so, dass der laufende Cue oben steht und der nächste darunter sichtbar bleibt (auch im Edit-Mode, aber nicht während ein Cue zum Bearbeiten offen ist). Die Meter-Bridge zeigt für jeden Player einen Rahmen mit den Ausgängen, die er nutzt (also auch für Cartwall und Stream-Player); ein Stream-Player zeigt zusätzlich den Pegel seines eigenen Audios. Positionsbalken, Restzeit und Cartwall-Kachel werden bei 5 s Restzeit orange und bei 2 s rot (nicht bei Pause und bei Loop)
- Pro Cue einstellbar: Name, Pegel, In/Out, Fades, Layer, Nachlauf-Verhalten
- Aufgeklappt zeigt ein Cue seine Layer mit Wellenform, Ausgang, Pegel und Mute
- Sortieren der Cues per Drag and Drop im Edit-Mode
- Im Show-Mode ist die Wellenform ausblendbar, damit das Bild ruhig bleibt; die Restzeit ist gross und aus der Distanz lesbar

## Bedienkonzept und Layout

Das Web UI ist eine freie Arbeitsfläche. Es gibt genau ein Layout pro Projekt, gespeichert mit der Show und nach einem Neustart wieder so vorhanden. Es gibt keine Umschaltung zwischen mehreren Layouts.

**Kopfleiste:** Immer sichtbar, mit dem Mode-Umschalter (Edit und Show) und dem Panic-Button.

**Panic-Button:**

- Fest in der Kopfleiste, rot und für Touch gross genug, direkt neben dem Mode-Umschalter
- Auslösung per Doppeltipp, kein Bestätigungsdialog
- Stoppt alles Audio auf allen Playern und der Cartwall mit einem kurzen Fade-out von etwa 50 bis 100 ms, um Knackser zu vermeiden
- Die Position in den Playlisten bleibt erhalten
- Der Timecode wird pro Player eingestellt: stoppen oder weiterlaufen, Standard ist stoppen
- Panic ist auch über die API auslösbar, zum Beispiel von einer Taste am Fairlight-Panel (Endpunkt: `POST /api/v1/panic`)
- Panic gehört nicht in Widgets, ausser mit Doppeltipp (siehe V13)

**Player hinzufügen (Edit-Mode):**

- Ein Plus öffnet die Auswahl des Player-Typs: Cue-List-Player oder Cartwall-Player
- Danach öffnet sich ein Dialog für die **Ausgangsbelegung**: Ausgänge hinzufügen (zum Beispiel 5.1, Stereo, Mono, beliebige Kanalzahl), auch mehrere desselben Formats, jeweils mit eigenem Namen wie Playback, Click oder In-Ear. Vorlagen (zum Beispiel Stereo, 5.1 plus Stereo, 7.1.4) vereinfachen das Anlegen
- Die Belegung gilt für den ganzen Player. Die Namen erscheinen später bei der Layer-Zuweisung im Cue, bei den Metern und als NMOS-Sender
- **Apply:** Änderungen an Player und Ausgangsbelegung werden erst mit einem Klick auf Apply wirksam. Dann legt die Engine die Flows und NMOS-Sender an oder entfernt sie und meldet sie neu an die Registry an. Ein Neustart ist nicht nötig
- Entfernt oder ändert man später einen Ausgang, auf den Layer zeigen oder der per NMOS verbunden ist, warnt das UI vor dem Apply
- Player lassen sich per Drag and Drop verschieben und in der Grösse ändern, zum Beispiel ein kleiner Cue-List-Player neben einer grossen Cartwall; die Fenster rasten auf einem Raster ein
- Player lassen sich löschen
- Im Show-Mode sind Layout, Hinzufügen, Löschen und Apply gesperrt

**Drag and Drop von Dateien (nur Edit-Mode):**

- Datei aus der Mediathek in eine Cue-Liste ziehen: wird als neuer Cue angehängt, oder dort eingefügt, wo sie zwischen zwei Cues fallen gelassen wird
- Stereo-Datei (2 Kanäle): Ohne gespeicherte Belegung, oder mit «1-2 Stereo», bleibt es ein Stereo-Layer; eine andere gespeicherte Belegung (zum Beispiel zwei Mono-Gruppen, Kommentar links und Atmo rechts) wird wie bei Mehrkanal angewendet. Der Vorschlag bei zwei Kanälen ist «Stereo», ausser ein Kanal ist still, beide sind gleich oder sie sind unabhängig und im Pegel deutlich verschieden.
- Mehrkanal-Datei: Die Kanalbelegung der Datei bestimmt die Layer, ein Layer pro Gruppe auf dem Ausgang der passenden Art, ohne Rückfrage; ein Hinweis sagt es. Fehlt die Belegung, wird sie zuerst im Dialog «Kanäle» festgelegt. Hat der Player keinen passenden Ausgang, kommt eine Warnung und der Layer wird trotzdem angelegt (1:1, so weit es passt). Eine Kachel spielt eine Gruppe
- Datei auf eine Cartwall-Kachel ziehen: belegt die Kachel; bei einer bereits belegten Kachel fragt das UI vor dem Ersetzen nach
- Datei auf einen bestehenden Cue ziehen: Auswahl, ob sie ein neuer Layer wird (zum Beispiel Click oder In-Ear) oder den Cue ersetzt
- Dateien direkt vom Desktop ins Browserfenster ziehen: werden gleichzeitig hochgeladen (in Stücken, siehe V11) und in die Mediathek aufgenommen, auch mehrere auf einmal

## Vorhören im Browser (WebRTC und PFL)

Der Player läuft auf einem Server, nicht am Arbeitsplatz. Damit man trotzdem überall hören kann, kommt das Vorhör-Signal per WebRTC direkt in den Browser. Das Verfahren ist dasselbe wie beim MXL Audio Mixer (Vorschau-Vertrag der Plattform, Anhang B.1 der Mixer-Spezifikation; Details vor der Umsetzung dort nachlesen).

- **Technik wie beim Mixer:** Die Engine kodiert das Vorhör-Signal als Opus (Stereo, 10-ms-Frames, 128 kbit/s) und veröffentlicht es per RTSP an MediaMTX. Der Browser spielt es per WHEP ab. MediaMTX läuft entweder als eingebauter Kindprozess oder als geteilte Instanz der Plattform. Die Einstellungen heissen wie beim Mixer (`PREVIEW_PUBLISH_URL`, `PREVIEW_PATH_PREFIX`, `PREVIEW_WHEP_URL`, `MEDIAMTX_API_URL`, `MEDIAMTX_RTSP_PORT`, `MEDIAMTX_WHEP_PORT`, `MEDIAMTX_ICE_UDP_PORT`, `MEDIAMTX_BIN`); die Default-Ports stehen in der Einstellungstabelle und unterscheiden sich von denen des Mixers (V6)
- **Auf Abruf:** Ein Strom wird nur kodiert, solange jemand zuhört. Das UI meldet das regelmässig, nach einer Pause von einigen Sekunden stoppt die Engine den Strom
- **Editor:** Beim Bearbeiten hört man die Datei mit In- und Out-Punkt, Fades und Pegel so, wie sie später klingt
- **PFL-Knopf:** Pro Kachel, pro Cue und pro Layer. Ein Druck spielt die Datei im eigenen Browser an, ein zweiter stoppt sie
- **Getrennt vom Programmweg:** PFL geht nie auf einen Ausgang oder einen NMOS-Sender und beeinflusst weder Player noch Meter. Deshalb ist es auch im Show-Mode jederzeit nutzbar
- **Downmix:** Das Vorhören ist Stereo. Surround- und Immersive-Dateien werden auf Stereo heruntergemischt, optional lässt sich ein einzelner Kanal zum Abhören wählen
- **Latenz:** Beim Mixer gemessen 79 bis 99 ms, Ziel höchstens 150 ms. Das genügt zum Vorhören, ist aber nicht für exaktes Timing gedacht
- **Sitzung:** Jeder Browser hat seinen eigenen Vorhör-Pfad, mehrere Nutzer hören gleichzeitig unabhängig voneinander. Die Vorhör-Lautstärke wird im Browser eingestellt und wirkt nur dort
- **Netz:** WebRTC-Medien laufen über UDP und nicht durch die HTTPS-Ingress. Der ICE-Port von MediaMTX muss für die Browser erreichbar sein (mit dem Plattformbetrieb zu klären)

## MIDI und Tastaturkürzel im Browser (Learn-Modus)

Bedienelemente lassen sich im Browser an lokale Hardware und die Tastatur binden. Die Hardware hängt dort, wo die Person sitzt, nicht am Server. Das Web UI übersetzt Eingaben in API-Befehle, auf dem Server läuft dafür nichts. Der Mixer macht es genauso; der Player übernimmt dieselbe Mechanik und, soweit möglich, dasselbe JSON-Format für Export und Import der Zuordnungen (Format-Bezeichnung `TODO_` mit dem Mixer abstimmen), damit beide Programme dieselben Controller gleich bedienen.

- **Web MIDI:** USB-MIDI-Geräte am Rechner des Browsers (Controller, Launchpad) lösen Befehle aus. Web MIDI läuft in Chrome und Edge, Firefox nur eingeschränkt, Safari nicht. Es braucht eine sichere Seite (HTTPS oder localhost), und in einem Frame muss dieser `allow="midi"` setzen
- **Tastaturkürzel:** Tasten und Tastenkombinationen lösen dieselben Befehle aus, zum Beispiel Kacheln auf der Cartwall
- **Learn-Modus (Edit-Mode):** Ein Learn-Button schaltet das UI in den Lernmodus. Man klickt ein Bedienelement an (Kachel, Play, Pause, Stop, Panic, Cue-Wahl, Pegel), drückt dann die Taste oder den Regler am Gerät oder auf der Tastatur, und die Zuordnung ist gespeichert
- **Zuordnung ändern und löschen:** Jede Zuordnung ist in einer Liste sichtbar, änderbar und löschbar. Doppelbelegungen werden gemeldet
- **Steuerbare Elemente:** Alle Befehle der API, also Transport, Kacheln, Panic, PFL, Mode-Wechsel sowie Pegel und Mute pro Layer
- **Rückmeldung:** Wenn das Gerät es unterstützt, zeigen LEDs oder Pads den Zustand an, zum Beispiel leuchtet ein Pad, solange die Kachel läuft
- **Speicherung:** Die Zuordnungen gehören zum Browser-Profil des Benutzers und lassen sich exportieren und importieren, nicht zur Show. So behält jeder seinen Controller, auch wenn die Show wechselt
- **Show-Mode:** Zugeordnete Tasten und Controller funktionieren im Show-Mode, nur das Lernen und Ändern der Zuordnungen ist gesperrt

## Ausfallsicherheit im Show-Mode

Ein Ausfall live ist am teuersten. Deshalb muss die Show weiterlaufen, auch wenn Teile des Systems ausfallen.

- **Engine unabhängig vom Web UI:** Die Engine läuft als eigener Dienst. Bricht die Verbindung zu einem Browser ab oder stürzt das UI ab, spielt die Engine unverändert weiter
- **Wiederherstellung nach Neustart:** Nach einem Absturz oder Neustart der Engine lädt sie die zuletzt aktive Show und stellt den Zustand wieder her: Show-Mode, geladene Dateien, aktueller Cue und Position in den Playlisten. Audio startet nicht von selbst wieder, es wird nur gemeldet, was zuletzt lief
- **Fehlerhafte Dateien:** Lässt sich eine Datei nicht laden oder abspielen, bleibt der Rest der Show unberührt. Die betroffene Kachel oder der Cue wird deutlich als fehlerhaft markiert, und die Fehlermeldung geht über den WebSocket an alle Clients
- **Verbindungsstatus:** Das UI zeigt sichtbar an, ob die Verbindung zur Engine besteht. Nach einem Abbruch verbindet es sich selbst neu und holt den aktuellen Zustand
- **Preload-Check:** Vor dem Show-Mode meldet die Engine fehlende oder nicht ladbare Dateien
- **Logbuch:** Fehler und Ereignisse der Engine werden mit Zeitstempel protokolliert, damit sich ein Ausfall nachvollziehen lässt (nie im Audio-Thread)

## Offene API und Konsolen-Steuerung

Alles, was das Web UI kann, läuft über eine offene API. Das Web UI ist ein Client wie jeder andere. So können der Audio-Mixer, das Fairlight-Panel und externe Geräte dieselben Funktionen nutzen.

**Schnittstelle:** REST für Konfiguration und Befehle, WebSocket für Zustand und Meter in Echtzeit. Es gibt kein separates Trigger-Protokoll: Jede Steuerung läuft über diese API. Die API ist versioniert und dokumentiert (OpenAPI).

**Zugriff:** Die API ist offen und hat keine Benutzerverwaltung und kein LDAP (nur die eigene Webseite eines Players kann ein einzelnes Passwort haben, siehe «Eigene Webseite pro Player»), wie die anderen MXL-Anwendungen. Die Systeme laufen in einem geschützten Netzwerk, und die Module sollen ohne Hürden miteinander sprechen können. Optional gibt es ein `API_TOKEN` (env, **Default aus**): Ist es gesetzt, verlangen alle ändernden Aufrufe den Header `Authorization: Bearer <token>`. Ohne Token bleibt alles offen.

**Befehle pro Player:** Play, Pause, Stop, Seek, Cue wählen, Go, nächster und vorheriger Cue, Pegel und Mute pro Layer, Timecode starten und stoppen.

**Befehle pro Kachel:** Trigger, Stop, Fade-out.

**Globale Befehle:** Panic, Show laden und exportieren, Mode-Wechsel (Endpunkte: `POST /api/v1/panic`, `GET`/`PUT /api/v1/mode` mit `{"mode":"edit"|"show"}`; Show laden und exportieren: `GET`/`PUT /api/v1/show`, JSON; ZIP-Paket mit Audio: `TODO_`).

**Zustand per WebSocket:** Transportstatus, Position, aktiver Cue, Restzeit, Timecode (Wert, Framerate, Modus, Zustand), Meter, Show- oder Edit-Mode, Fehlermeldungen.

**Fader Start:** Der Audio-Mixer der MXL-Plattform startet einen Player über die API, wenn der zugehörige Fader geöffnet wird, und stoppt oder pausiert ihn beim Schliessen (einstellbar). Der Mixer muss dafür Ereignisse „Fader geöffnet“ und „Fader geschlossen“ pro Kanal über seine API senden oder abfragbar machen; welcher Kanal welchen Player auslöst, wird zugeordnet. Die Endpunkte und die Rückmeldung werden mit dem Mixer abgestimmt, bevor sie umgesetzt werden.

**Fairlight-Konsole:** Das Fairlight Live Audio Panel steuert Play, Pause, Stopp, Vor und Zurück über die API. Tasten-Beschriftung und LED-Status kommen aus dem WebSocket-Zustand zurück an das Panel. Die Anbindung läuft über die Panel-Integration des Audio-Mixers, nicht direkt aus dem Player.

**GPIO:** Es gibt keine eigene GPIO-Hardware im Player. Alle Eingänge und Ausgänge laufen über die API: Externe Geräte lösen Befehle aus (zum Beispiel ein Taster für eine Cartwall-Kachel) und lesen den Zustand über den WebSocket.

## Web UI

Das Web UI läuft im Browser, auch auf Touch-Geräten, und zeigt mehrere Player gleichzeitig. Es ist eine Seite, beim Build ins Binary eingebettet, ohne CDN.

- **Player-Ansicht:** Mehrere Player nebeneinander, jeder mit Transport, Playlist, aktuellem Cue, Wellenform, Restzeit und Timecode (Timecode-Anzeige `HH:MM:SS:FF`, siehe „Timecode“)
- **Meter:** Pro Ausgangskanal ein Pegelbalken (Peak und RMS, optional LUFS); bei Surround und Immersive entsprechend viele Balken, bei Backing-Tracks pro Stereospur
- **Routing-Anzeige:** Neben jedem Ausgang steht, wohin er geroutet ist, zum Beispiel der Name des verbundenen NMOS-Receivers. Geroutet wird nicht im Player, sondern im NMOS-Controller der Plattform
- **Playlisten:** Pro Player anlegen, ordnen, umbenennen, duplizieren
- **Cartwall-Ansicht:** Vollbild-Raster mit grossen Touch-Kacheln
- **Mediathek-Ansicht:** Upload, Suche, Vorschau, Löschen (nur im Edit-Mode)
- **Editor-Ansicht:** Wellenform mit In/Out, Fades, Pegel, Normalisieren
- **Mode-Umschalter:** Edit und Show deutlich sichtbar, im Show-Mode farblich markiert
- **Zustand live:** Alle Ansichten aktualisieren sich über den WebSocket, mehrere Browser sehen denselben Zustand

## Eigene Webseite pro Player

Jeder Player (Cue-List und Cartwall) hat eine eigene Seite unter `GET /player/<id>`, die nur diesen Player bedient. Sie ist dasselbe Web UI im Einzelfeld-Modus: ohne Kopfzeile, Mediathek und Meter, ohne Bearbeiten (auch im Edit-Mode des Servers). Einzige Ausnahme: der Loop des Standby-Cues per Doppelklick auf die Zeitleiste (siehe unten).

- **Cue-List:** GO, Play, Pause, Stop, Vor und Zurück, Cue-Liste (Cue antippen = Standby, Play-Symbol = sofort abspielen), Zeitleiste zum Hineinklicken, Live-Stumm und **Monitor** (Mithören im Browser).
- **Zeitleiste mit Wellenform:** Die Zeitleiste zeigt die Wellenform des obersten Layers (Master) mit seinem Bereich In bis Out und den Fades. Ein Doppelklick schaltet den Loop des Standby-Cues ein oder aus, wie in der Hauptansicht: nur im Edit-Mode des Servers und bei gestopptem Player. Im Show-Mode ist nur das Loop-Symbol zu sehen. Ist im Browser «Nur lesen» eingeschaltet, schaltet der Doppelklick nie. Auf dem eigenen Port gibt es beides nicht: er lässt weder Cue-Änderungen noch die Wellenform durch.
- **Cartwall:** Pads mit Bank-Tabs, Live-Stumm und Monitor.
- **Tasten:** Cue-List: Leertaste oder Enter = GO, `P` = Pause/Weiter, `S` = Stop, Pfeiltasten = Standby-Cue wechseln. Cartwall: `1`–`0`, dann `q`–`p`, `a`–`l`, `z`–`m` drücken die Pads der offenen Bank, Reihe für Reihe (Halten und Loslassen wie mit der Maus).
- **Ein/Aus:** Pro Player gibt es das Häkchen «Eigene Webseite» (Default an). Ist es aus, antworten Seite und Port mit 404, und der Player lässt sich nur im normalen UI und über die API bedienen.
- **Passwort:** Pro Seite optional ein Passwort, keine Benutzer. Es wird nur als Hash (PBKDF2-HMAC-SHA256 mit zufälligem Salt) in `show.json` gespeichert, nie ausgegeben. Die Seite fragt einmal danach, die Anmeldung steckt in einem `HttpOnly`-Cookie, ein neues Passwort meldet alle ab. Falsche Eingaben werden gebremst.
- **Eigener Port:** Pro Player optional ein Port ab 1024 (frei zu wählen, je Port ein Player). Auf diesem Port liegt die Seite unter `/`, und er lässt nur durch: Seite, Anmeldung, den Zustand und den WebSocket (beide auf diesen Player reduziert), die Transportaufrufe dieses Players, die Mediathek-Liste (Längen), Live-Stumm und Monitor. Alles andere antwortet mit 404. Mit Passwort ist der ganze Port geschützt und die Anmeldung ersetzt dort den `API_TOKEN` für diese Aufrufe. Ohne Passwort gilt der `API_TOKEN` wie sonst. Kann ein Port nicht gebunden werden, steht der Grund beim Player (`web.port_error`), der Rest läuft weiter. Ports unter 1024 werden nicht angenommen; Port 80 gehört vor einen Proxy.
- **Cookie und Hash:** Der Hash verlässt den Server nie (nicht in `GET /api/v1/show`, nicht im Export oder Paket); ein geladenes Show behält den Hash des Players mit gleicher ID. Das Login-Cookie ist ein HMAC mit einem Geheimnis, das nur im laufenden Prozess liegt; ein Neustart meldet alle ab.
- **Grenze:** Das Passwort schützt die Seite und den eigenen Port, nicht die offene API am Hauptport (`/api/v1`). Wer die Seite am Hauptport nutzt, schützt die API mit `API_TOKEN` oder gibt den Hauptport nicht frei. Für echten Schutz die eigenen Ports in der Firewall freigeben und den Hauptport nicht.
- **Einstellen:** Im Edit-Mode beim Player über «Web» (Ein/Aus, Port, Passwort) oder `PUT /api/v1/players/{id}/web`.

## Stream-Player (Internet-Stream als Quelle)

Ein Player vom Typ `stream` spielt statt Dateien einen Internet-Stream (Webradio, Icecast, Shoutcast, HTTP) auf **einen** Ausgang. Er hat Start, Stop, Pegel, Live-Stumm und Monitor wie die anderen Player, aber keine Zeitleiste, keine Wellenform und kein Springen.

- **Quelle:** Eine URL (`http://` oder `https://`) pro Player. Mehr braucht es nicht; wer mehrere Sender will, legt mehrere Stream-Player an.
- **Formate:** MP3, AAC (ADTS), Ogg Vorbis, FLAC und PCM (WAV, auch mit offener Länge, sowie rohes `audio/L16`, `audio/L24`, `audio/L8` mit `rate=` und `channels=` im Content-Type, Default 48 kHz stereo). Das Format erkennt der Player am Inhalt; Shoutcast-Metadaten im Stream (`icy-metaint`) werden entfernt und nicht ausgewertet. Spotify und andere Dienste mit eigenem Zugang sind nicht möglich.
- **48 kHz:** Jede Abtastrate wird fortlaufend auf 48 kHz gewandelt (dasselbe Filter wie bei Dateien). Mono geht auf beide Kanäle eines Stereo-Ausgangs, Stereo auf einem Mono-Ausgang wird gemittelt, bei mehr als zwei Kanälen zählen die ersten zwei.
- **Puffer:** Der Player puffert vor dem Start (Default 2 s, einstellbar 0.5 bis 10 s) und spielt erst, wenn der Puffer gefüllt ist. Läuft der Puffer leer, blendet er in 50 ms aus (kein Knacken), füllt neu und blendet wieder ein; die Aussetzer werden gezählt.
- **Verbindungsabbruch:** Der Player zeigt «stream missing» mit dem Grund, sobald er den Abbruch bemerkt (spätestens, wenn der Puffer leer gelesen ist). Was noch im Puffer liegt, spielt aus, dann blendet das Audio in 50 ms aus. Der Player verbindet sich selbst neu (nach 1, 2, 4, dann alle 5 s) und blendet beim Zurückkommen ein. Ein falsches Format oder ein Serverfehler (zum Beispiel 404) wird genauso gemeldet.
- **Bedienung:** Play (GO) startet, Stop blendet in 10 ms aus und trennt. Pause gibt es nicht (ein Live-Stream läuft weiter). Der Pegel lässt sich auch im Show-Mode und auf der eigenen Seite ändern; URL, Ausgang und Puffer nur im Edit-Mode und nicht während der Wiedergabe. Panic stoppt auch Streams. Bis zu 16 Streams gleichzeitig.
- **API:** `POST /players` mit `kind: "stream"`, `PUT /players/{id}/stream` (`url`, `output`, `gain`, `buffer_ms`), `PUT /players/{id}/stream/level`, Start und Stop wie sonst mit `go` und `stop`. Der Zustand enthält `stream: {url, output, gain, buffer_ms, phase (idle, connecting, buffering, playing, missing), error, format, fill_ms, underruns}`.
- **Netzwerk:** Der Player öffnet die URL aus der Netzwerkposition des Servers, auch Adressen im internen Netz. Nur wer die Show bearbeiten darf, kann eine URL setzen (Edit-Mode, mit `API_TOKEN` nur mit Token); wer der API nicht traut, hält sie geschlossen und lässt den Container nur ins nötige Netz.
- **Echtzeit:** Das Lesen und Dekodieren läuft in einem eigenen Thread, der Audio-Thread liest nur aus einem Ringpuffer (ohne Allokation und Sperren).

## Integration in MXL und NMOS

Der Player ist ein Sender im Sinne der MXL-Plattform. Er erzeugt Audio und stellt es als Streams bereit, er routet nicht selbst.

- **Audio-Ausgabe:** Jeder Ausgang des Players (siehe Ausgangsbelegung) wird als eigener Audio-Flow in der MXL-Plattform veröffentlicht und als NMOS-Sender registriert. Die Kanalzahl ist die des Ausgangs und ändert sich nie zur Laufzeit. Der Mixer oder ein anderer Receiver kann nur einen Stream verbinden, der zu seinem Kanalzug passt; das prüft der NMOS-Controller beim Verbinden, nicht der Player
- **Apply:** Beim Apply im Edit-Mode legt die Engine Flows und Sender neu an oder entfernt sie und meldet sie mit neuer Version an die Registry an. Die IDs hängen am stabilen Schlüssel des Ausgangs (V3). Ändert sich die Kanalzahl eines Ausgangs, ist es ein neuer Flow mit neuer ID; ob die Sender-ID dabei bleibt, ist `TODO_` (V3)
- **NMOS:** Der Player registriert seine Sender per NMOS IS-04 an der Registry und lässt sich per IS-05 mit Receivern verbinden. Das Routing erfolgt im NMOS-Controller der Plattform, nicht im Player
- **Routing-Anzeige:** Die Engine liest über die Query API der Registry, welche Receiver mit den eigenen Sendern verbunden sind, und liefert den Namen ans Web UI (V9)
- **Zeitbasis:** Alle Layer und Player laufen auf der Plattform-Uhr, damit Timecode und Audio zu den anderen Quellen synchron bleiben
- **Steuerung:** Fader Start und Fairlight-Panel kommen aus dem Audio-Mixer über die offene API (siehe oben)
- **DMF-Paketierung:** Der Player muss sich als DMF-Media-Function-Image paketieren lassen, wie der Fork des MXL Audio Mixers von Qvest Digital. Konfiguration über Umgebungsvariablen und optional eine JSON-Konfigurationsdatei, wie beim Mixer

Die genauen MXL-Schnittstellen (Flow-Format, Uhr, Registrierung) stehen im Abschnitt „MXL-Fakten für Audio“ und im Plattform-Vertrag (V2, V3, V9).

## Vorbilder, Lizenz und nicht in der ersten Version

**Vorbilder:** Für die Bedienung dienen etablierte Show-Control-Programme wie QLab und Ovation als Orientierung, etwa bei Standby-Logik, Auto-Continue und Auto-Follow sowie der grossen Restzeit-Anzeige. Übernommen werden nur Konzepte und Abläufe, keine Optik, keine Bezeichnungen und kein Code.

**Lizenz:** Das Framework wird als Open Source veröffentlicht, mit derselben Lizenz wie die anderen MXL-Projekte. Der MXL Audio Mixer steht unter der MIT-Lizenz, die Lizenz des Players ist damit MIT, sofern das MXL-Team nichts anderes bestimmt. Code aus GPL-Projekten wie Audacity darf nicht übernommen werden.

**Nicht in der ersten Version:** Benutzerverwaltung und LDAP, Ducking zwischen Playern, Zeitplan-Funktion (Cues zu fester Uhrzeit oder per Timecode), Wiedergabe-Protokoll für Musikmeldungen, Gruppen und Szenen (mehrere Player mit einem Befehl), mehrere Layouts pro Projekt. Sie lassen sich später ergänzen.

## MXL-Fakten für Audio

### Flow-Format

- Jeder Sender schreibt einen MXL-Audio-Flow: `format` = `urn:x-nmos:format:audio`, `media_type` = `audio/float32`, `sample_rate` = `48000/1`, `channel_count` = Kanalzahl des Ausgangs. Andere Raten sind auf der Plattform nicht vorgesehen; Dateien mit 44.1 oder 96 kHz werden beim Laden (Preload) auf 48 kHz umgerechnet, nie im Audio-Thread.
- Ein Audio-Flow ist ein Ringpuffer pro Kanal (planar, float32). Es gibt keine Grains wie bei Video: geschrieben und gelesen werden Bereiche von Samples.
- Schreiben: `mxlFlowWriterOpenSamples(writer, index, count, &slices)` gibt pro Kanal einen Bereich, der am Ringende in zwei Stücke geteilt sein kann; danach `mxlFlowWriterCommitSamples(writer)`. Lesen: `mxlFlowReaderGetSamples(…)`.
- Beispiel einer Audio-Flow-Definition: `src/mxl/domain.cpp` in `LeeO86/mxl-talktome-bridge`.

### Takt und Zeit

- Der Sample-Index ist die Zeit: Index = TAI-Zeit × 48000 (`mxlTimestampToIndex` mit Rate 48000/1). Die Uhr ist `mxlGetTime()`, die TAI-Zeit des Hosts (auf der Plattform PTP-geführt).
- Der Player hat **keine eigene Uhr**: er schreibt Sample `i` spätestens zur Zeit von `i` (plus eine Commit-Länge), nie mehr als die Flow-Historie im Voraus. Die Plattform betreibt Flows mit 200 ms Historie.
- Commit-Grösse: fest, z. B. 48–240 Samples (1–5 ms). Kleiner = weniger Latenz, mehr Aufwand. Beim Erzeugen des Writers die Option `maxCommitBatchSizeHint` auf die echte Commit-Grösse setzen. Sonst wachen Leser, die auf ein bestimmtes Sample warten, bis zu einen Commit zu spät auf (gemessen: 5 ms bei 240-Sample-Commits ohne Hinweis, 17 µs mit).
- Bekannter Stolperstein: Ist auf dem Host der TAI-Offset des Kernels nicht gesetzt, liefert `mxlGetTime()` UTC statt TAI (dmf-mxl/mxl#609). Der Player sollte das beim Start prüfen und melden.

### „Sample-genau über alle Layer auf der Plattform-Uhr“

In MXL-Begriffen heisst das:

- Play legt einen Start-Index `S` fest (eine TAI-Zeit, z. B. jetzt + ein Commit). Alle Layer des Cues schreiben ihr erstes Sample an genau diesen Index, in alle ihre Sender.
- Jeder Commit schreibt in allen Sendern eines Players denselben Index-Bereich. Gleicher Index = gleicher Zeitpunkt, in jedem Flow und auf jedem Host der Plattform.
- Pause und Seek wirken ab einem gemeinsamen Index für alle Layer.
- Kein Resampling und keine Drift-Korrektur zur Laufzeit: Takt ist allein der Sample-Index.
- Prüfbar im Test: zwei Layer mit demselben Klick → in beiden Flows am selben Index.

### Gegen welches MXL bauen

- MXL per Commit pinnen, nicht per Branch oder Tag. Die anderen Funktionen bauen derzeit gegen `dmf-mxl/mxl` Commit `218ddaa0a08c12ffe75fc475ae65aa3d9eef16d7` (MXL-1.1-Linie). Diesen Commit als `io.dmf.mxl.revision`-Label ins Image schreiben.
- Ein Wechsel des MXL-Commits ist eine eigene Änderung mit eigenem PR und Test auf der Plattform.
- Lesen vor der Umsetzung: `README.md` im mxl-stack (Funktionsübersicht, Compose-Beispiele, Host-Anforderungen), die MXL-Dokumentation zu Flows und Zeit (`docs/Architecture.md` in dmf-mxl/mxl), und eine bestehende Funktion mit Audio-Ausgang als Vorlage für Domain, Flow-Definition und NMOS (z. B. `mxl-talktome-bridge` oder `mxl-test-player`). Für Vorschau, MIDI, Widgets und Ausgänge, die sich zur Laufzeit ändern, ist der `LeeO86/mxl-audio-mixer` die nächste Vorlage (Rust, MIT).

## Plattform-Vertrag für MXL-Medienfunktionen

Die Plattform betreibt Medienfunktionen als Container auf Kubernetes (Helm, Image per Digest gepinnt). Damit der Audioplayer dort wie jede andere Funktion läuft, gelten die folgenden Regeln. Jede Regel ist **Pflicht**, ausser sie ist als *Sollte* markiert. Was nicht zutrifft, wird mit Begründung als N/A geführt.

### V1 Konfiguration

- Jede Einstellung kommt aus Umgebungsvariablen, optional zusätzlich aus einer JSON-Konfigurationsdatei. Vorrang: env, dann Datei, dann Defaults.
- Unbekannte Variablen werden ignoriert; ungültige Werte beenden den Prozess mit Exit-Code **78** und einer klaren Meldung.
- Alle Einstellungen stehen in **einer** Tabelle (README oder SPECIFICATION.md) mit Default und dem Hinweis, ob sie sofort oder erst nach einem Neustart wirken (Vorschlag der Tabelle: Abschnitt „Einstellungen“ unten).
- Was die Anwendung selbst schreibt, liegt unter **einem** Zustandsverzeichnis (`STATE_DIR`, Default `/config`), die Mediathek unter einem eigenen Verzeichnis (`LIBRARY_DIR`, Default `/data/library`), siehe V11.
- Geheimnisse (z. B. ein API-Token) erscheinen nie im Log und nie im Export.
- Player, Ausgangsbelegung, Layout und Cues sind keine Umgebungsvariablen, sondern Teil der Show im Zustandsverzeichnis. Sie werden im UI geändert und mit Apply wirksam (siehe „Bedienkonzept und Layout“, V3).

### V2 MXL-Domains und Flows

- `MXL_DOMAIN_SCAN_PATH` (Default `/Volumes/mxl`) ist das Elternverzeichnis der Domains.
- `MXL_OUTPUT_DOMAIN_DIR` und `MXL_OUTPUT_DOMAIN_ID` bestimmen die eigene Ausgangs-Domain. Fehlt sie, wird sie angelegt. Existiert eine `domain_def.json` mit anderer ID: Fehler loggen, nicht überschreiben.
- Nie in eine fremde Domain schreiben; die eigenen Domain-Dateien nicht bei jedem Start neu schreiben.
- Die History-Dauer der Flows ist einstellbar: `MXL_HISTORY_DURATION_NS` (in Nanosekunden, Default 200 ms) wie beim Audio-Mixer der Plattform. Ältere Funktionen schreiben den Namen anders (`…_MS`, oder mit Einheit); diese Schreibweisen nicht übernehmen.
- Audio-Flows: float32, 48 kHz, eine feste Kanalzahl pro Flow. Ein Flow ändert seine Kanalzahl nie zur Laufzeit; eine andere Kanalzahl ist ein anderer Flow (neue ID). Details im Abschnitt „MXL-Fakten für Audio“.
- Flows entstehen und verschwinden beim **Apply** im Edit-Mode (Hinzufügen, Entfernen oder Ändern eines Ausgangs), nicht erst beim Neustart. Beim Entfernen eines Ausgangs wird sein Flow sauber beendet, bevor der Sender abgemeldet wird.
- Beim Writer die Option `maxCommitBatchSizeHint` auf die echte Commit-Grösse setzen.
- Zeit prüfen beim Start: `CLOCK_TAI − CLOCK_REALTIME` muss 37 s sein. Sonst: Fehler im Log, Hinweis im UI, trotzdem starten, das Timing in den Details von `/readyz` und in einer Metrik als nicht vertrauenswürdig markieren (dmf-mxl/mxl#609).

### V3 NMOS-Identität (stabile IDs)

- `NMOS_SEED` leitet **jede** ID deterministisch ab (UUIDv5): Node, Device, Sources, Flows, Senders, Receivers und die Default-ID der Ausgangs-Domain.
- Die IDs eines Senders hängen am **stabilen Schlüssel** des Ausgangs (z. B. `player-1/out-a`), nie an der Position in einer Liste. Umsortieren, Umbenennen oder Hinzufügen eines Ausgangs darf die IDs der anderen nicht ändern. Gleicher Seed und gleiche Konfiguration ergeben nach einem Neustart dieselben IDs.
- Den Schlüssel erzeugt das UI beim Anlegen eines Players oder Ausgangs einmal (Kurzname, `a-z`, `0-9`, `-`) und ändert ihn nie. Ein gelöschter Schlüssel wird nicht für etwas anderes wiederverwendet. Der Anzeigename ist davon getrennt.
- Ändert sich die Kanalzahl eines Ausgangs, ist das ein Entfernen und Neuanlegen: neuer Schlüssel, neuer Flow, neuer Sender. Der Player merkt sich dafür jeden je verwendeten Schlüssel mit Kanalzahl und LTC-Flag (`output-keys.json` im Zustandsverzeichnis) und lehnt einen gelöschten Schlüssel mit anderer Kanalzahl ab, auch nach einem Neustart. Bestehende IS-05-Verbindungen dieses Ausgangs fallen weg; das UI zeigt das vor dem Apply an. Der Receiver, der nur einen passenden Stream annimmt (Kanalzahl des Kanalzugs), wird damit nie mit einem falschen Format verbunden.
- `NMOS_LABEL` setzt das Node-Label. `NMOS_TAGS` (JSON-Objekt Tag-Name → Liste von Strings) kommt auf Node und Device; die Plattform ordnet damit Funktionen einer Produktion zu.
- Sender-Labels sind stabil und dokumentiert, z. B. `<Player> <Ausgang>`. Die Plattform verbindet Sender und Receiver über diese Labels; eine Änderung des Label-Schemas ist ein Breaking Change.
- Wird ein Label im UI geändert, meldet die Funktion es sofort mit neuer Version an die Registry (nicht erst nach einem Neustart).

### V4 Registry ohne DNS-SD

- `NMOS_REGISTRY_ADDRESS`, `NMOS_REGISTRY_PORT`; `NMOS_QUERY_ADDRESS` (Default: Registry-Adresse) und `NMOS_QUERY_PORT` (Default: Registrierungs-Port + 1).
- `NMOS_DNS_SD` ist per Default `false` und schaltet dann **sowohl** das Suchen als auch die eigene mDNS-Ankündigung ab. Bei nmos-cpp heisst das `pri` und `highest_pri` = `INT_MAX`, weil `registry_address` allein nur ein Fallback nach einer Suche ist. Kein Avahi oder D-Bus nötig.

### V5 Nur IP-Adressen ankündigen

- Alles, was die Funktion anderen mitteilt (IS-04-`href`, `api.endpoints[].host`, IS-05-Control-hrefs, Transport-Parameter), ist ein **IP-Literal** aus `NMOS_HOST_ADDRESS` (Default: erste IPv4-Adresse ausser Loopback). Nie ein Hostname, Pod-Name, Service-Name, `0.0.0.0` oder `127.0.0.1`.

### V6 Ports

- Jeder Port ist per env einstellbar: `WEB_PORT` (UI, REST, WebSocket, `/metrics`), `NMOS_PORT` (der NMOS-WebSocket auf `NMOS_PORT`+1, dokumentiert), die Ports von MediaMTX für das Vorhören (siehe „Einstellungen“) und jeder weitere Port. Keine fest kodierten Ports; zwei Instanzen auf einem Host müssen mit verschiedenen Ports laufen (auch neben dem Audio-Mixer; im mxl-stack teilen sich alle Funktionen einen MediaMTX).
- Lässt sich ein Port nicht binden: Exit-Code **75**. Die optionalen Ports der Player-Seiten (siehe «Eigene Webseite pro Player») sind davon ausgenommen: Sie stehen im Show und werden im Betrieb geöffnet, ein belegter Port wird beim Player gemeldet.

### V7 Health und Metriken

- `/livez`: der Prozess lebt **und der Audio-Thread liefert Blöcke**: Steht der Block-Zähler länger als 3 s still (Panic im Audio-Thread, hängende Uhr), antwortet `/livez` mit 503, damit der Orchestrator neu startet. Metrik `audio_clock_jumps_total` zählt Sprünge der Uhr rückwärts; nach einem Stall schreibt der Thread Stille für die verpassten Blöcke (höchstens die letzte Sekunde), damit Reader kein altes Audio aus dem Ring hören.
- `/readyz`: 200 erst, wenn die Funktion bedient (Ausgangs-Flows angelegt) und, mit konfigurierter Registry, ihr Node registriert ist.
- `/metrics`: Prometheus-Text auf dem Web-Port, Präfix `mxl_audio_player_`. Mindestens: Zustand pro Player, Unterläufe des Audio-Threads (late/xrun), Puffer-Füllstand, Show-/Edit-Mode, belegter Arbeitsspeicher der Preload-Daten, Fehler pro Ursache.

### V8 Sauberes Beenden

- Bei SIGTERM innerhalb von `SHUTDOWN_TIMEOUT_S` (Default 10): Wiedergabe stoppen, MXL-Writer freigeben, den Node bei der Registry abmelden (DELETE), mit `MXL_CLEANUP_ON_EXIT=true` die eigene Ausgangs-Domain entfernen, mit Code **143** beenden. Laufende Hintergrundjobs (z. B. Analyse eines Uploads) werden abgebrochen, nicht abgewartet.
- Das gilt auch für den eingebauten MediaMTX-Kindprozess des Vorhörens: er wird beendet, nicht zurückgelassen.

### V9 IS-05 (BCP-007-03)

- Jeder Sender meldet seine aktiven `mxl_domain_id` und `mxl_flow_id`; `master_enable` wird respektiert.
- Hat der Player Receiver (heute nicht vorgesehen), nehmen sie einen gestageten PATCH mit `sender_id`, `master_enable`, `transport_params` und `activate_immediate` an.
- Die Routing-Anzeige im UI liest die Query API der Registry (Receiver, deren `subscription.sender_id` einer der eigenen Sender ist), nicht die Connection API fremder Geräte.

### V10 Konfiguration exportieren und importieren

- `GET /api/v1/config/export` liefert **ein** JSON-Dokument mit Einstellungen, Playern mit Ausgangsbelegung, Layout, Playlisten, Cues mit Layern und Zuweisungen, Cartwall-Bänken und Clip-Parametern (In/Out, Fades, Gain) und einer Versionsnummer des Formats. Die Audiodateien selbst sind nicht drin, nur ihre Referenzen (ID, Name, Prüfsumme).
- `POST /api/v1/config/import` nimmt dieses Dokument und stellt den Zustand wieder her; fehlende Dateien werden gemeldet, nicht stillschweigend übergangen. Geheimnisse sind nie im Export. Ein Import ist nur im Edit-Mode möglich und läuft wie ein Apply (V2, V3).
- **Paket mit Audiodateien (Erweiterung des Owners):** Zusätzlich lässt sich eine Show als ZIP exportieren und importieren, mit der JSON-Datei und allen Audiodateien unverändert; beim Import werden vorhandene Dateien per Prüfsumme erkannt. Endpunkte: `TODO_`.
- MIDI-Zuordnungen gehören nicht zur Show und nicht in diesen Export (sie liegen im Browser, siehe „MIDI und Tastaturkürzel“).

### V11 Zustand und Mediathek getrennt

- Zustandsverzeichnis (`STATE_DIR`): Datenbank (SQLite) und Einstellungen. Die Plattform sichert es beim Herunterfahren einer Produktion und stellt es beim Start wieder her, auch auf einem anderen Knoten. Die Plattform kopiert die SQLite-Datenbank mit der Online-Backup-API von SQLite, während die Funktion läuft (WAL-Modus ist in Ordnung; nie eine einfache Dateikopie der laufenden `.db`); neben der Datenbank gibt es keine Dateien, die nur zusammen mit ihr stimmen. Die zu sichernden Dateien sind dokumentiert.
- Die automatische Sicherung des Edit-Modes und der Zustand für die Wiederherstellung nach einem Neustart (siehe „Ausfallsicherheit im Show-Mode“) liegen ebenfalls im Zustandsverzeichnis und folgen derselben Regel.
- Mediathek (`LIBRARY_DIR`): Originaldateien und abgeleitete Daten (Wellenform). Sie liegt auf einem eigenen Volume, das die Plattform getrennt sichert und wiederherstellt. Die Datenbank referenziert Dateien über stabile IDs und relative Pfade, nie über absolute Pfade.
- Ein Upload landet zuerst in einem temporären Unterverzeichnis und wird erst nach vollständiger Analyse übernommen; abgebrochene Uploads werden beim Start aufgeräumt.
- Uploads in Stücken (z. B. 8 MiB), damit sie durch die HTTPS-Ingress der Plattform gehen. Das gilt auch für Dateien, die per Drag and Drop vom Desktop ins Fenster gezogen werden.

### V12 Echtzeit und Ressourcen

- Kein Root. Der Container läuft als uid/gid 1000 mit nur lesbarem Root-Dateisystem; schreibbar sind nur `STATE_DIR`, `LIBRARY_DIR`, das MXL-Root und ein `tmp`.
- Echtzeit ist **opt-in** über eine Einstellung (z. B. `PLAYER_RT_PRIORITY`, Default aus), wie beim Audio-Mixer der Plattform. Ist sie gesetzt, läuft der Audio-Thread mit SCHED_FIFO und einer Priorität von **höchstens 49** (die IRQ-Threads des Kernels laufen mit 50).
- Das Recht dazu: Kubernetes legt `SYS_NICE` bei einem Prozess ohne Root nur in die Bounding-Menge. Darum trägt das Image die Datei-Capability (`setcap cap_sys_nice+p`), und der Prozess hebt sie vor dem Start seiner Threads auf „effective“. Fehlt sie: SCHED_OTHER, eine Warnung im Log und eine Metrik (z. B. `mxl_audio_player_realtime` = 0). Keine weiteren Capabilities.
- CPU-Kerne: Der Audio-Thread wird auf eine CPU aus der eigenen Affinitätsmaske gepinnt, nie auf eine feste CPU-Nummer, am besten auf einen ganzen Kern (alle SMT-Geschwister im Pod). Unterstützt wird Kubernetes Guaranteed QoS mit ganzen CPUs (gerade Anzahl, 4 bevorzugt, mindestens 2); ein Pod mit CPU-Limit ohne Guaranteed QoS wird gedrosselt (CFS-Throttling). Analyse, Meter und die Opus-Kodierung für das Vorhören laufen auf den anderen Kernen, nie im Audio-Thread.
- Der Preload-Check im Show-Mode rechnet gegen das **Speicherlimit des Containers** (cgroup `memory.max`), nicht gegen den Speicher des Hosts, und lässt eine einstellbare Reserve frei. Richtwert: 1 Stunde Stereo in float32 48 kHz sind rund 1,4 GB.

### V13 Widgets für Operator-Bildschirme

Die Plattform setzt Bildschirme aus Kacheln zusammen; eine Kachel ist das UI einer Funktion oder eines ihrer Widgets.

- `GET /widgets` liefert eine Liste `{id, title, params (JSON-Schema), min_size {w, h}, version}`.
- `GET /widget/<id>?<params>&theme=auto|dark|light|transparent` rendert genau eine Komponente im selben Origin und mit derselben Anmeldung wie die App (`transparent` = kein eigener Hintergrund).
- Einbetten erlaubt die Funktion nur den Origins aus `WIDGET_FRAME_ANCESTORS` (Header `Content-Security-Policy: frame-ancestors …`, **kein** `X-Frame-Options`); die Plattform setzt die Variable. Ohne sie: nur `'self'`. Ein ungültiger Wert beendet mit Exit-Code 78.
- CORS auf `/widgets` nur für diese Origins, mit `Vary: Origin`, und nie zusätzlich die CORS-Header der API (zwei `Access-Control-Allow-Origin` lässt der Browser scheitern).
- Falscher Parameter → 400, unbekannte ID → 404, alles ausser GET auf `/widgets` → 405 mit `Allow: GET`.
- Die Seite meldet sich beim Parent mit `postMessage({type: "widget-ready"})` nach dem ersten Zustand und `postMessage({type: "widget-size", w, h})`, wenn sich die gewünschte Grösse ändert.
- Widgets sind live (WebSocket), touch-tauglich, ohne eigenen Scrollbalken bei `min_size` und brauchen keine eigene Navigation.
- Vorgeschlagen: `transport` (`?player=`), `cartwall` (`?bank=`), `meters` (`?player=` oder `?outputs=`), `playlist` (`?player=`), `timecode` (`?player=`).
- Umsetzung und Beispiele: unten.

#### Umsetzung der Widgets

Die Details aus den bestehenden Funktionen.

`GET /widgets`, Beispiel:

```json
[
  {
    "id": "cartwall",
    "title": "Cartwall",
    "params": {
      "type": "object",
      "properties": {
        "bank": {"type": "integer", "minimum": 1},
        "player": {"type": "string"}
      },
      "required": ["bank"]
    },
    "min_size": {"w": 480, "h": 320},
    "version": "1.0.0"
  }
]
```

- `params` ist ein JSON-Schema der Query-Parameter. Der Designer der Plattform baut daraus sein Formular.
- `id` ist ab 1.0.0 Teil des Vertrags. Neue Parameter nur optional mit Default.

**`GET /widget/<id>`** ist eine Seite ohne App-Rahmen (keine Navigation, kein Kopf). API und WebSocket auf demselben Origin. `dark` ist der Normalfall im Regieraum.

**Was ein Widget auf einem Operator-Bildschirm gut macht:**

- Funktioniert ab `min_size` ohne Scrollbalken und skaliert nach oben.
- Grosse Touch-Ziele (mindestens 44 px), keine Funktion nur per Hover oder Rechtsklick.
- Zustand kommt immer vom Server (WebSocket), nicht „optimistisch“ aus dem Klick. Eine gedrückte Kachel leuchtet erst, wenn die Engine sie wirklich spielt.
- Verbindung weg → deutlich sichtbar (grau, „offline“) und selbständig neu verbinden. Nie einen alten Zustand als aktuell zeigen.
- Meter mit 10–25 Hz über `requestAnimationFrame`, Peak-Hold, Skala in dBFS. Wenig CPU: auf einem Bildschirm laufen viele Widgets gleichzeitig.
- Gefährliche Aktionen (Panic, Stop all, Show-Mode verlassen) nicht im Widget oder nur mit Bestätigung; Panic im Widget nur mit Doppeltipp wie in der App.
- Kein Login-Dialog im iframe.
- Web MIDI im Frame braucht `allow="midi"` auf dem einbettenden Frame (sonst gehen MIDI-Zuordnungen im Widget nicht).

### V14 Abnahme und v1.0.0

- Eine Tabelle „Plattform-Vertrag V1–V14“ in `IMPLEMENTATION_PLAN.md`: Regel, Status (erfüllt / Lücke / N/A), Beleg (`datei:zeile`).
- v1.0.0 erst, wenn jede Regel erfüllt oder begründet N/A ist. Ab v1.0.0 sind Einstellungen, API, Labels und Verhalten ein stabiler Vertrag; ein Breaking Change braucht v2.

## Einstellungen

Alle Einstellungen in einer Tabelle (V1). Reihenfolge der Quellen: Umgebung, dann Datei (`PLAYER_CONFIG_FILE`), dann Default. Ein Default, der hier `TODO_` heisst, ist noch nicht festgelegt und wird vor der Umsetzung mit dem Owner geklärt. Player, Ausgänge, Layout und Cues sind **keine** Einstellungen, sondern Teil der Show (V1).

| Einstellung | Default | Bedeutung | Wirkung |
| --- | --- | --- | --- |
| `HOST_ID` | Rechnername | Instanzname; Vorgabe für `NMOS_LABEL` und den Anfang von `NMOS_SEED` | Neustart |
| `STATE_DIR` | `/config` | Zustandsverzeichnis: SQLite-Datenbank, Show, Wiederherstellungszustand (V11) | Neustart |
| `LIBRARY_DIR` | `/data/library` | Mediathek: Originaldateien und Wellenform (V11) | Neustart |
| `WEB_PORT` | `8200` | Web UI, REST, WebSocket, `/livez`, `/readyz`, `/metrics`, Widgets | Neustart |
| `NMOS_PORT` | `3352` | NMOS-Knoten (IS-04, IS-05); der NMOS-WebSocket liegt auf `NMOS_PORT`+1 | Neustart |
| `NMOS_SEED` | `<HOST_ID>-player` | Ausgangswert aller NMOS-IDs und der Flow-IDs (UUIDv5) | Neustart |
| `NMOS_LABEL` | `<HOST_ID>` | Label des NMOS-Knotens | Neustart |
| `NMOS_TAGS` | `{}` | JSON-Objekt Tag-Name → Liste von Strings, auf Node und Device | Neustart |
| `NMOS_HOST_ADDRESS` | erste IPv4 ausser Loopback | IP-Literal, das angekündigt wird (V5) | Neustart |
| `NMOS_REGISTRY_ADDRESS` | nicht gesetzt | Adresse der Registrierungs-API; nicht gesetzt: keine Registrierung | Neustart |
| `NMOS_REGISTRY_PORT` | nicht gesetzt | Port der Registrierungs-API | Neustart |
| `NMOS_QUERY_ADDRESS` | Registry-Adresse | Adresse der Query-API (Routing-Anzeige, Bereitschaft) | Neustart |
| `NMOS_QUERY_PORT` | Registrierungs-Port + 1 | Port der Query-API | Neustart |
| `NMOS_DNS_SD` | `false` | `false` schaltet Suche und mDNS-Ankündigung ab (V4) | Neustart |
| `MXL_DOMAIN_SCAN_PATH` | `/Volumes/mxl` | Elternverzeichnis der MXL-Domains | Neustart |
| `MXL_OUTPUT_DOMAIN_DIR` | `<Scan-Pfad>/player-<erste 8 Hex der Domain-ID>` | Eigene Ausgangs-Domain, direkt unter dem Scan-Pfad | Neustart |
| `MXL_OUTPUT_DOMAIN_ID` | UUIDv5 aus `NMOS_SEED` | ID der eigenen Ausgangs-Domain | Neustart |
| `MXL_HISTORY_DURATION_NS` | `200000000` (200 ms) | History-Dauer der Flows in Nanosekunden | Neustart |
| `MXL_CLEANUP_ON_EXIT` | `false` | Eigene Ausgangs-Domain bei SIGTERM entfernen (wie beim Mixer) | Neustart |
| `SHUTDOWN_TIMEOUT_S` | `10` | Zeit für das saubere Beenden (V8) | Neustart |
| `PLAYER_RT_PRIORITY` | aus | SCHED_FIFO-Priorität des Audio-Threads, höchstens 49 (V12) | Neustart |
| `PRELOAD_RESERVE` | `TODO_` | Speicher, den der Preload-Check frei lässt (V12); Name offen | `TODO_` |
| `API_TOKEN` | nicht gesetzt (aus) | Ist es gesetzt, verlangen ändernde Aufrufe `Authorization: Bearer <token>`; ein Geheimnis, nie im Log oder Export | Neustart |
| `WIDGET_FRAME_ANCESTORS` | `'self'` | Origins, die Widgets einbetten dürfen (V13) | Neustart |
| `PREVIEW_PUBLISH_URL` | nicht gesetzt | RTSP-Basis des gemeinsamen MediaMTX. Nicht gesetzt: eingebauter MediaMTX | Neustart |
| `PREVIEW_PATH_PREFIX` | `mxl-audio-player` | Pfad-Präfix aller Vorhör-Ströme | Neustart |
| `PREVIEW_WHEP_URL` | nicht gesetzt | Öffentliche WHEP-Basis für den Browser; nicht gesetzt mit eingebautem MediaMTX: Host der Seite und `MEDIAMTX_WHEP_PORT` | Neustart |
| `MEDIAMTX_API_URL` | nicht gesetzt | API des gemeinsamen MediaMTX, um Hörer zu zählen | Neustart |
| `MEDIAMTX_RTSP_PORT` | `8964` | RTSP-Port des eingebauten MediaMTX (nur 127.0.0.1) | Neustart |
| `MEDIAMTX_WHEP_PORT` | `8609` | WHEP-Port des eingebauten MediaMTX | Neustart |
| `MEDIAMTX_ICE_UDP_PORT` | `8209` | WebRTC-ICE-UDP-Port des eingebauten MediaMTX | Neustart |
| `MEDIAMTX_BIN` | `mediamtx` | Programm des eingebauten MediaMTX | Neustart |
| `MAX_PREVIEW_STREAMS` | `TODO_` | Höchstzahl gleichzeitiger Vorhör-Pfade (Name offen) | `TODO_` |

Die Namen und die Bedeutung der Vorhör-Einstellungen folgen dem MXL Audio Mixer, damit eine Plattform beide gleich konfiguriert; die Default-Ports müssen sich von denen des Mixers unterscheiden (V6).

## Wie die Plattform den Audioplayer einsetzt

- **Katalog:** Die Plattform führt den Player als Funktionstyp mit Ports, Ressourcen, Werten und den NMOS-Sendern, die daraus folgen. Damit kann der Produktions-Designer Verbindungen planen, bevor die Funktion läuft. Weil Player und Ausgänge im UI angelegt und mit Apply wirksam werden, gilt: Die Quelle der Wahrheit ist die gespeicherte Show. Die Plattform muss die Sender daraus ableiten können, z. B. über eine Liste der Player mit ihren Ausgängen (Schlüssel, Name, Kanalzahl) im Export oder über den Endpunkt `GET /api/v1/outputs` (Antwort `{"outputs":[{key,label,channels}]}`; mit `PUT` gleicher Form ist es das Apply), und nicht erst aus Cues. Eine Anfangsbelegung für den Katalog (z. B. als JSON in der Konfiguration, wie `MIXER_OUTPUTS` beim Mixer) ist ein Vorschlag, Name `TODO_`. Ein Apply ist sofort in NMOS sichtbar.
- **Netz:** Pod-Netz (kein Host-Netz), Web-UI über eine HTTPS-Ingress unter eigenem Hostnamen, Metriken über einen PodMonitor. Das Vorhören per WebRTC läuft nicht durch die Ingress: Opus-Medien gehen über UDP, der ICE-Port von MediaMTX muss für die Browser erreichbar sein, oder die Plattform stellt einen gemeinsamen MediaMTX mit passender Freigabe bereit (`PREVIEW_PUBLISH_URL`, `PREVIEW_WHEP_URL`). Das ist mit dem Plattformbetrieb zu klären.
- **Lebenszyklus:** Beim Start wartet die Plattform auf `/readyz` und macht dann die IS-05-Verbindungen aus der Produktionsdatei; beim Herunterfahren schaltet sie Receiver ab, sendet SIGTERM und prüft, dass Node und Domain weg sind; `production-export` holt den Export in die Versionsverwaltung.
- **Fader Start und Panel:** Der Audio-Mixer der Plattform ruft die Transport-API des Players auf. Die Endpunkte dafür (Play, Pause, Stop pro Player, Trigger pro Kachel) und die Zustandsrückmeldung werden mit dem Mixer abgestimmt, bevor sie umgesetzt werden (offene Frage unten). Das Fairlight-Panel wird im Mixer angebunden, nicht im Player.
- **API-Zugriff:** Die API ist offen, wie bei den anderen MXL-Anwendungen: Die Ports bleiben im Pod-Netz, davor steht die Ingress für das UI. Die Plattform kann ein `API_TOKEN` (env) setzen; ist es gesetzt, verlangen alle ändernden Aufrufe den Header `Authorization: Bearer <token>`. UI und Widgets laufen im selben Origin und bekommen den Zugriff über die Sitzung der App. Ohne Token bleibt die API offen; das ist der Default.
- **Hinweis zur Offenheit:** Ohne Token kann jeder, der den Web-Port erreicht, alles auslösen, auch Panic und einen Mode-Wechsel. Ein Aussensystem, das etwas auslösen soll, bekommt einen Weg über die Ingress mit eigener Authentifizierung, nicht den Web-Port selbst (wie beim Mixer).

## Repository-Regeln

### Aufbau

| Pfad | Inhalt |
| --- | --- |
| `README.md` | Was die Funktion macht, Schnellstart (`docker run`), alle Einstellungen als Tabelle, Ports, API-Übersicht, Metriken, Grenzen, Lizenz |
| `SPECIFICATION.md` | Verhalten, normativ (MUST/SHOULD wie RFC 2119). Dieses Dokument ist der Startpunkt |
| `IMPLEMENTATION_PLAN.md` | Meilensteine mit Abnahmekriterien, was gemessen wurde, nummerierte Abweichungen von der Spezifikation, die Tabelle V1–V14 |
| `AGENTS.md` | Kurze Regeln für den Coding-Agenten (Build, Tests, was nie ins Repo darf) |
| `CHANGELOG.md` | Pro Version ein Abschnitt `## [X.Y.Z] - JJJJ-MM-TT`; daraus entsteht der Release-Text |
| `LICENSE`, `THIRD_PARTY_NOTICES.md` | Eigene Lizenz; jede Fremdbibliothek im Image mit Lizenz und Version |
| `deploy/k8s/audio-player.yaml`, `deploy/compose/audio-player.yaml`, `deploy/monitoring/servicemonitor.yaml` | Beispiel-Manifeste, werden mit jedem Release angehängt |
| `docker/Dockerfile` | Mehrstufiger Build; Laufzeit-Image als Benutzer 1000, nicht root |
| `tests/` | Unit-Tests, Integrationstests (Skripte gegen das laufende Image), NMOS-Tests |
| `web/` | Web UI, beim Build ins Binary eingebettet |
| `.github/workflows/` | `ci.yaml` (Build und Tests) und `container.yaml` (Image und Release) |

### Sprache

- Code, Kommentare, Commit-Nachrichten, README und Spezifikation im Repo: Englisch. Die MXL-Community ist international, und alle anderen Funktionen sind englisch dokumentiert. Diese Spezifikation darf deutsch bleiben, bis der Owner sie übersetzen lässt.
- Einfache, kurze Sätze. Dokumentation ändert sich im selben PR wie der Code.

### Arbeitsweise

- `main` ist immer releasefähig. Jede Änderung über einen Branch und einen Pull Request, auch wenn nur eine Person am Repo arbeitet.
- Merge erst, wenn CI grün ist. Merge-Commits oder Squash, nie Force-Push auf `main`.
- Empfohlen: Branch-Schutz für `main` (PR nötig, CI muss grün sein, kein Force-Push) und Dependabot für GitHub Actions, npm und Docker-Basis-Images. Dependabot-PRs nur mit grüner CI mergen.
- Eine Änderung an Verhalten, Einstellungen, Ports, Metriken oder API braucht im selben PR: Test, README, `CHANGELOG.md` (Abschnitt `Unreleased`), bei Abweichung einen Eintrag im Plan.

### Lizenz

- Der Player steht unter derselben Lizenz wie die anderen MXL-Projekte, also **MIT** (der MXL Audio Mixer ist MIT), sofern das MXL-Team nichts anderes bestimmt. Apache-2.0 (die Lizenz von MXL selbst) wäre die Alternative. Die Lizenz ist Open Source und bleibt es.
- **Audacity ist GPL.** Wer Audacity-Code übernimmt, macht den ganzen Player GPL. Fades (linear, logarithmisch, S-Kurve), Gain und Normalisieren auf Peak oder LUFS sind Standardverfahren: neu schreiben, ohne Audacity-Code zu lesen oder zu kopieren. LUFS nach ITU-R BS.1770 / EBU R 128 ebenfalls selbst umsetzen oder eine MIT/BSD-Bibliothek nehmen (z. B. libebur128, MIT).
- Gleiches gilt für Show-Control-Programme als Vorbild (QLab, Ovation): nur Konzepte, kein Code, keine Optik, keine Bezeichnungen.
- Decoder sorgfältig wählen: libsndfile (LGPL, dynamisch gelinkt), FLAC (BSD), minimp3 (CC0). FFmpeg nur als LGPL-Build. Opus-Kodierung für das Vorhören und MediaMTX (MIT) wie beim Mixer. Jede Bibliothek in `THIRD_PARTY_NOTICES.md`.

### Was nie ins Repository darf

- Passwörter, Tokens, API-Schlüssel, private Zertifikate, auch nicht in Tests oder Beispielen.
- Hostnamen, IP-Adressen, Knotennamen, Ticketnummern oder Personennamen einer echten Installation. Beispiele nur mit `example.com` und Adressen aus `192.0.2.0/24`.
- Audiodateien ohne klare freie Lizenz (Musik, Jingles, Sendungsmaterial). Testdateien erzeugt der Test selbst (Sinus, Rauschen, Klicks), oder sie sind ausdrücklich frei (CC0) und im Repo vermerkt.
- Interna eines Betreibers: Netzpläne, Kundennamen, Abläufe einer bestimmten Sendung.

## Release-Workflow

Gleich wie bei den anderen Funktionen (Vorlage: `.github/workflows/container.yaml` in `LeeO86/mxl-talktome-bridge` oder `LeeO86/mxl-frame-rate-converter`).

### CI

- `ci.yaml` läuft bei jedem Push auf `main` und bei jedem PR: Build, Unit-Tests, Integrationstests gegen das gebaute Image, NMOS-Tests (AMWA nmos-testing, jede Abweichung von „Pass“ mit Grund in einer Datei im Repo).
- Kein Release ohne grüne CI auf dem Commit, der getaggt wird.

### Images (GHCR)

Image: `ghcr.io/<github-benutzer>/mxl-audio-player`.

| Auslöser | Tags |
| --- | --- |
| Push auf `main` | `git-<sha7>`, `nightly-dev` |
| Tag `vX.Y.Z` | `X.Y.Z`, `X.Y`, `X` (kein `latest`) |

- Ein neues GHCR-Paket ist zuerst **privat**. Nach dem ersten Push in den Paket-Einstellungen auf „Public“ stellen, sonst kann niemand das Image ohne Zugangsdaten ziehen.
- Der Workflow prüft beim Tag: Tag = Version im Build (z. B. `CMakeLists.txt` oder `Cargo.toml`), `CHANGELOG.md` hat den Abschnitt `## [X.Y.Z]`, und das Image `X.Y.Z` existiert noch nicht.
- OCI-Labels: `org.opencontainers.image.title`, `.description`, `.source`, `.revision` (Git-Commit), `.licenses`, `.version`, dazu `io.dmf.mxl.revision` = der MXL-Commit, gegen den gebaut wurde.
- Die Plattform zieht Images nur über den Digest (`image@sha256:…`), nie über einen Tag allein.
- Das Image muss sich als DMF-Media-Function paketieren lassen (siehe „Integration in MXL und NMOS“); die Einzelheiten richten sich nach den DMF-Vorgaben (`TODO_`).

### GitHub-Release

Der Tag-Workflow erstellt das Release selbst:

- Text = der Abschnitt aus `CHANGELOG.md`, dazu Image-Tag und Digest;
- Anhänge: `deployment.yaml`, `servicemonitor.yaml`, `image-digest.txt`;
- Versionen mit Bindestrich (`1.0.0-rc.1`) als Pre-Release.

### Versionen

- Semver. `0.x` für Tests. **`1.0.0` ist der Vertrag:** ab dann sind Einstellungen, Ports, Sender-Labels, Metrik-Namen, API-Routen und Widget-IDs stabil. Eine inkompatible Änderung braucht eine neue Hauptversion.
- Ein veröffentlichter Tag wird nie verschoben oder gelöscht. Ein Fehler im Release → neue Patch-Version.

### Meldung an den Plattformbetrieb

Jeder Release-Text (oder eine Meldung an den Plattformbetrieb) nennt:

- Tag, Commit, `image@digest`;
- jede neue oder geänderte Einstellung mit Default, jeden Port, jedes Volume;
- neue oder geänderte Metriken, Widget-IDs und Parameter, Exit-Codes;
- was die Plattform setzen oder ändern muss (z. B. Freigabe des ICE-Ports für das Vorhören);
- den Stand des Plattform-Vertrags (Tabelle V1–V14: erfüllt, geändert, offen);
- was auf echter Hardware getestet wurde und was nicht.

Änderungen an Namen, Labels, Ports oder Volumes werden **vor** dem Release angekündigt, nicht danach.

## Hinweise für den Coding-Agenten

### Rahmen

- Das Repository ist **öffentlich** und gehört dem Owner, unter seinem **persönlichen GitHub-Benutzer** (z. B. `github.com/<benutzer>/mxl-audio-player`), ebenso das Image auf GHCR. Alles, was hineinkommt, ist sofort weltweit lesbar und bleibt in der Git-Historie, auch wenn es später gelöscht wird.
- Der Owner entscheidet. Der Agent schlägt vor, setzt um und berichtet.
- Der erste Schritt ist das Gerüst: Repo öffentlich anlegen, Lizenz, README, `SPECIFICATION.md` (dieses Dokument), `AGENTS.md`, CI und Release-Workflow, ein leeres Image auf GHCR (öffentlich gestellt).
- Punkte, die in dieser Spezifikation mit **(Vorschlag)** oder `TODO_` markiert sind, sind nicht entschieden. Der Agent fragt nach, bevor er sie umsetzt.

### Do's

- Zuerst `SPECIFICATION.md` lesen. Bei Unklarheit oder Widerspruch fragen, bevor Code entsteht.
- Werte nie erfinden: Ports, Labels, Metrik-Namen, Flow-Formate, Default-Werte stammen aus der Spezifikation oder vom Owner. Unsichere Namen als `TODO_` markieren und nachfragen.
- Tests zuerst: für einen Fehler zuerst einen Test, der ihn zeigt, dann die Korrektur. Audio-Prüfungen messen Werte (Sample-Index, Pegel, Zeit), nicht nur „läuft“.
- Kleine PRs mit einem Thema. Beschreibung: was, warum, wie getestet, was nicht getestet.
- Doku im selben PR nachführen (README, CHANGELOG, Plan). Abweichungen von der Spezifikation nummeriert im Plan festhalten.
- Den Plattform-Vertrag V1–V14 von Anfang an einhalten, nicht erst vor v1.0.0; die Tabelle im Plan laufend nachführen.
- Die Engine von Anfang an als eigenen Dienst bauen, der ohne Web UI weiterläuft (Ausfallsicherheit).
- Nach der Umsetzung den eigenen Code auf Vereinfachungen prüfen und sie vorschlagen.
- Fremdcode nur mit passender Lizenz und mit Eintrag in `THIRD_PARTY_NOTICES.md`.

### Don'ts

- Kein Push direkt auf `main`, kein Force-Push, kein Löschen oder Verschieben von Tags.
- Kein Merge ohne grüne CI. Kein Release und kein Tag ohne ausdrückliches OK des Owners.
- Keine Geheimnisse ins Repo, in Logs oder in Fehlermeldungen (Tokens, Passwörter, vollständige URLs mit Zugangsdaten).
- Keine Hostnamen, IP-Adressen oder Namen aus einer echten Installation, auch nicht in Beispielen oder Testdaten.
- Keine Audiodateien mit unklarer Lizenz ins Repo.
- Kein Audacity-Code und kein anderer GPL-Code, solange die Lizenz MIT ist.
- Keine Speicher-Allokation, keine Locks, keine Datei- oder Netzwerkzugriffe und kein Logging im Audio-Thread.
- Keine neuen Einstellungen, Endpunkte oder Abhängigkeiten „auf Vorrat“, die nicht verlangt sind.

### Bericht an den Owner

Nach jedem Schritt kurz:

- was geändert wurde (PR-Link);
- welche Tests liefen, mit Ergebnis (bei Fehlschlag die Ausgabe);
- was nicht getestet wurde und warum;
- offene Fragen und Entscheidungen, die der Owner treffen muss.

## Offene Fragen und Umsetzungsschritte

**Entschieden:**

- [x] LTC: ein einzelner Mono-Kanal pro Player im NMOS-Routing (Label z. B. `<Player> LTC`). Ein ST-2110-Timecode entsteht über ein Gateway der Plattform, das dafür um LTC erweitert werden muss (Aufgabe ausserhalb des Players).
- [x] API-Zugriff: offen, keine Benutzerverwaltung, kein LDAP. Optionales `API_TOKEN`, Default aus.
- [x] Audacity: Algorithmen neu schreiben, kein Code übernommen (Lizenz MIT).
- [x] Panel-Integration: im Audio-Mixer; der Player liefert nur API und Zustand.
- [x] Dynamische Player: Anlegen und Ausgangsbelegung im UI, wirksam mit Apply, die NMOS-Sender folgen (siehe „Bedienkonzept und Layout“).
- [x] WebRTC-Vorhören: wie beim Audio-Mixer (Opus, RTSP an MediaMTX, WHEP im Browser).
- [x] Programmiersprache: Rust, wie der MXL Audio Mixer (Entscheidung des Owners, 9. Dezember 2026). Die MXL-C-API wird per FFI angebunden. IS-04 und IS-05 sind in Rust gleichwertig umzusetzen (V3, V4, V9); `nmos-cpp` entfällt. Der Player nutzt wie der Mixer die offiziellen MXL-Rust-Bindings (`mxl`, `mxl-sys`, Commit `218ddaa`) und den Crate `LeeO86/mxl-nmos` (MIT).

**Offen** (mit dem Stand aus Sicht der Plattform):

- [ ] Fader Start: Welche Befehle und Zustände braucht der Audio-Mixer in der API (Start, Stopp, Pause, Rückmeldung)? Der Mixer muss pro Kanal „Fader geöffnet“ und „Fader geschlossen“ als Ereignis senden oder abfragbar machen, bestenfalls mit dem Pegelwert; das steht in den Anforderungen des Mixers. Mit dem Maintainer des Mixers (`LeeO86/mxl-audio-mixer`) abzustimmen, bevor es umgesetzt wird. Vorschlag: Transport-Aufruf pro Player (Play, Pause, Stop) und Trigger pro Kachel, Zustand über den WebSocket.
- [ ] Rust-Bibliotheken (Decoder, NMOS, Opus, Web-Framework): Auswahl im Gerüst und in Schritt 1, jede mit passender Lizenz und Eintrag in `THIRD_PARTY_NOTICES.md`. Der MXL Audio Mixer (Rust, MIT) ist die Vorlage; was davon übernommen werden kann, wird im Mixer-Code geprüft.
- [ ] Arbeitsspeicher im Show-Mode und Maximalzahl an Kanälen und Dateien: Das Limit setzt die Plattform pro Instanz; der Preload-Check rechnet gegen das Speicherlimit des Containers (V12). Richtwert: 1 Stunde Stereo ≈ 1,4 GB. Wird mit einer ersten laufenden Version geklärt.
- [ ] Endpunkte: Show laden und exportieren und Paket-Export mit Audio (`TODO_`, Schritt 5). Panic, Mode und `/api/v1/outputs` sind umgesetzt (Schritt 3, `GET /api/v1/openapi.json`).
- [ ] Sender-ID bei geänderter Kanalzahl eines Ausgangs: der Vorschlag in V3 (Entfernen und Neuanlegen) ist noch nicht bestätigt.
- [x] Vorhören im Betrieb (mxl-stack): Die Funktionen nutzen einen gemeinsamen MediaMTX (RTSP 8554, WHEP 8889, HLS 8888, ICE-UDP 8189, API nur auf 127.0.0.1:9997) und setzen `PREVIEW_PUBLISH_URL`, `PREVIEW_WHEP_URL`, `MEDIAMTX_API_URL` und `PREVIEW_PATH_PREFIX` (beim Mixer `stack/audio-mixer`, hier `stack/audio-player`). Der eingebaute MediaMTX mit eigenen Ports ist nur für den Einzelbetrieb. Offen bleiben nur Kubernetes und TURN (Plattformbetrieb).
- [ ] MIDI: Gleiches JSON-Format für die Zuordnungen wie beim Mixer? Mit dem Maintainer des Mixers abstimmen. Stand: der Player schreibt `{format: "mxl-audio-player-controls", version: 1, mappings: [{device, control: {type: cc|note|pb|key, ...}, target: {kind, ...}}]}`; der Steuerelement-Teil ist der des Mixers (plus `key` für Tasten), die Ziele sind andere.
- [ ] DMF-Paketierung: Welche Vorgaben gelten genau (Image-Aufbau, Konfiguration)? Wie beim Fork des Mixers; Einzelheiten `TODO_`.
- [x] Ports, Seed, Labels und Domain-Verzeichnis: vom Owner am 9. Dezember 2026 freigegeben (Tabelle „Einstellungen“). Gegen die Port-Übersicht des mxl-stack geprüft (9. Dezember 2026): Web- und NMOS-Ports folgen dem Raster 8100 + 10n und 3242 + 10n, der Mixer hat 8190 und 3342, `8200` und `3352` sind das nächste freie Paar. Die TSL-Ports 8910 bis 8917 und die Ports des gemeinsamen MediaMTX bleiben unberührt. Offen bleiben `PRELOAD_RESERVE` und `MAX_PREVIEW_STREAMS`.
- [ ] Die als (Vorschlag) markierten Details zu Cue-List-Player und Cartwall-Kachel: mit dem Owner bestätigen.

**Reihenfolge** (MXL-Ausgang und NMOS früh, weil der Takt aus MXL kommt; Funktionen aus den Planungsgesprächen eingeordnet):

0. Gerüst: öffentliches Repo unter dem eigenen GitHub-Benutzer, Lizenz, README, `SPECIFICATION.md`, `AGENTS.md`, CI, Release-Workflow, Image auf GHCR (öffentlich)
1. Engine-Kern mit MXL-Ausgang: Dateien dekodieren, Ausgangsbelegung, Mehrkanal-Wiedergabe in MXL-Flows, Takt über den Sample-Index, Cues mit Layern sample-genau synchron; die Engine läuft als eigener Dienst, unabhängig vom UI
2. NMOS-Registrierung und IS-05 der Sender, Apply (Flows und Sender zur Laufzeit anlegen und entfernen), `/livez`, `/readyz`, `/metrics`, sauberes Beenden (V3–V9)
3. API und WebSocket mit Transport, Meter und Panic
4. Web UI mit mehreren Playern, Layout (Plus, Verschieben, Grösse), Playlisten, Metern, Routing-Anzeige, Edit-/Show-Mode
5. Mediathek mit Upload und Analyse, Preload-Check, Show speichern, laden, Export und Import, Wiederherstellung nach einem Neustart (V10, V11), Drag and Drop
6. Cartwall
7. Editierfunktionen (In/Out, Fades, Pegel, Normalisieren)
8. Vorhören und PFL per WebRTC (MediaMTX, wie beim Mixer)
9. Timecode-Generator und LTC-Ausgabe
10. MIDI und Tastaturkürzel mit Learn-Modus
11. Widgets (V13)
12. Fader Start und Panel-Steuerung über die API (nach Abstimmung mit dem Audio-Mixer)
13. Abnahme V1–V14, dann v1.0.0

Später, nicht in der ersten Version: Benutzerverwaltung und LDAP, Ducking, Zeitplan-Funktion, Wiedergabe-Protokoll für Musikmeldungen, Gruppen und Szenen, mehrere Layouts.
