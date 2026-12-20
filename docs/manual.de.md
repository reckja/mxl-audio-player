# Handbuch: Symbole und Farben

Diese Seite erklärt die Symbole und Farben der Weboberfläche. Jedes Symbol hat auch einen Tooltip: Maus darüber halten. Auf kleinen Bildschirmen liegen die Kopfzeilen-Knöpfe hinter dem Menü-Knopf und zeigen dort ihre Namen. Die Icons der Kopfzeile stammen von [Lucide](https://lucide.dev) (ISC-Lizenz, siehe `THIRD_PARTY_NOTICES.md`). Die englische Version ist [manual.md](manual.md).

## Kopfzeile (linke Leiste auf breiten Bildschirmen)

Ab 901 px Bildschirmbreite ist die Kopfzeile eine schmale Leiste links: der Name aPlay (der volle Name MXL Audio Player steht im Tooltip), Edit/Show, Panic, die Knöpfe Monitor und LTC mute, danach die Icon-Knöpfe untereinander. Schmale Bildschirme nutzen den Menü-Knopf. Der runde Pfeil-Knopf unter dem Namen macht die Leiste breiter, sodass jeder Knopf seine Beschriftung zeigt (und wieder schmal); der Browser merkt sich die Wahl. Auf Handys und kleinen Tablets bleibt die Leiste, wie sie ist.

| Symbol | Name | Was es macht |
| --- | --- | --- |
| **Edit / Show** | Modus | Edit: Player, Cues und Ausgänge einrichten. Show: Struktur gesperrt, Dateien im RAM, sicher für die Aufführung |
| **PANIC** | Panic | Zweimal tippen: stoppt alles mit kurzem Fade |
| <img src="icons/monitor.svg" width="26" height="26" alt=""> Kopfhörer | Monitor | Im Browser alles mithören, was die Player live spielen. Beim Mithören stellt ein Regler daneben die Lautstärke dieses Browsers ein (nicht die der Ausgänge) |
| **Systemlast** | CPU, RAM, Audio | Drei kleine Balken unter dem Kopfhörer (nur in der Seitenleiste): CPU und Speicher des Containers und die Last des Audio-Threads (der längste Block der letzten Sekunde). Gelb ab 70 %, rot ab 90 %; der Tooltip zeigt die Zahlen, die verspäteten Blöcke seit dem Start und das Audio im RAM für die Cues |
| **LTC mute** | LTC stumm | Macht den Haupt-LTC-Ausgang stumm; der Timecode läuft weiter (nur vorhanden, wenn es einen Haupt-LTC gibt). Rot, solange stumm |
| 🟢 Grüner Punkt | Verbindung | Der Browser ist mit dem Server verbunden (rot oder grau: nicht verbunden) |
| <img src="icons/library.svg" width="20" height="20" alt=""> Bücher | Mediathek | Die Mediathek: hochladen, suchen, Dateien auf Cues und Pads ziehen |
| <img src="icons/downmix.svg" width="20" height="20" alt=""> Zusammenlaufende Pfeile | Downmix | Stereo-Downmix für den Monitor: Matrizen ansehen und ändern, Preset vom Mixer importieren oder exportieren |
| <img src="icons/learn.svg" width="20" height="20" alt=""> Klaviatur | Learn | MIDI-Noten, Fader, RTP-MIDI, OSC-Nachrichten und Computertasten zuweisen: ein Bedienelement in der Oberfläche anklicken, dann eine Taste drücken oder einen Fader bewegen (Edit-Mode) |
| <img src="icons/controls.svg" width="20" height="20" alt=""> Zahnrad | Steuerung | Sprache (EN oder DE), Liste der MIDI-, OSC- und Tastenzuweisungen, Anzeige der Netzwerk-Eingänge (RTP-MIDI, OSC), laufende Version (mit Kopieren-Knopf; auch beim Darüberfahren über «aPlay»), Import, Export |
| Buch | Handbuch | Öffnet dieses Handbuch in einem neuen Browser-Tab, in der Sprache der Oberfläche. Die Seite steckt im Server, geht auch im Show-Modus hat ein Inhaltsverzeichnis in der Seitenleiste und eine Volltextsuche (Taste `/`; Eingabe und Umschalt+Eingabe springen zwischen den Treffern, Esc leert) und hat einen Link zum Download als Markdown. Für ein PDF im Browser *Drucken* und *Als PDF speichern* wählen (die Seite hat ein Drucklayout; eine PDF-Datei erzeugt der Build nicht) |
| <img src="icons/export.svg" width="20" height="20" alt=""> Dokument mit Pfeil nach unten | Show exportieren | Die Show als JSON-Datei oder als ZIP-Paket mit Audio speichern |
| <img src="icons/import.svg" width="20" height="20" alt=""> Dokument mit Pfeil nach oben | Show laden | Eine Show aus einer JSON-Datei oder einem ZIP-Paket laden (Edit-Mode, nichts darf spielen) |
| <img src="icons/add-player.svg" width="20" height="20" alt=""> Plus im Kreis | Player | Einen Cue-List-Player, eine Cartwall oder einen Stream-Player anlegen |
| <img src="icons/theme-auto.svg" width="20" height="20" alt=""> <img src="icons/theme-light.svg" width="20" height="20" alt=""> <img src="icons/theme-dark.svg" width="20" height="20" alt=""> Halbkreis, Sonne, Mond | Design | Automatisch (System), hell oder dunkel |

![Dialog Bedienoberfläche mit den Ports für RTP-MIDI und OSC](screenshots/controls-dialog.png)

## Player-Karte

Die drei Punkte <img src="icons/c-more.svg" width="16" height="16" alt=""> auf der Karte öffnen das Player-Menü: Umbenennen, Ausgänge, Panning, Timecode, Durchlaufen und Liste wiederholen (Cue-Listen), Webseite und Player löschen. Monitor (Kopfhörer) und Live stumm bleiben auf der Karte. Das Menü öffnet nach unten, wenn dort Platz ist, sonst nach oben. Es bleibt im Fenster und scrollt, wenn das Fenster sehr niedrig ist. Jedes Menü schliesst mit Esc oder einem Klick daneben.

Der Eintrag **Ausgänge** eines Players fügt Ausgänge hinzu oder entfernt sie (Mono, Stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, LTC). Jeder Ausgang ist ein NMOS-Sender, benannt nach dem Player («Band Backing 5.1», «Band Backing Stereo 2»). Ein Player spielt nur auf seine eigenen Ausgänge; gemischt wird im Audio-Mixer.

| Symbol | Name | Was es macht |
| --- | --- | --- |
| **Live stumm** | Live stumm | Der Player wird von den Ausgängen genommen, bleibt aber im Monitor hörbar |
| <img src="icons/c-more.svg" width="16" height="16" alt=""> Drei Punkte | Player-Menü | Umbenennen, Ausgänge, Panning, Timecode, Webseite, Player löschen |
| <img src="icons/c-edit.svg" width="16" height="16" alt=""> Stift | Umbenennen | Den Player umbenennen (neue Namen haben höchstens 24 Zeichen; schon vorhandene längere Namen bleiben unverändert). Auf einer Plattform ändern sich damit die Labels seiner Ausgänge, und geplante Verbindungen finden ihre Sender über das Label: der Dialog warnt, wenn der Player Ausgänge hat |
| <img src="icons/c-x.svg" width="16" height="16" alt=""> Kreuz | Löschen | Den Player oder einen Cue löschen (fragt vorher nach) |
| **GO** | Go | Startet den Standby-Cue und setzt den Standby auf den nächsten |
| <img src="icons/c-prev.svg" width="16" height="16" alt=""> <img src="icons/c-play.svg" width="16" height="16" alt=""> <img src="icons/c-pause.svg" width="16" height="16" alt=""> <img src="icons/c-stop.svg" width="16" height="16" alt=""> <img src="icons/c-next.svg" width="16" height="16" alt=""> | Transport | Vorheriger Cue, Play, Pause, Stop, nächster Cue. Bei jeder Breite nur Symbole, der Name steht im Tooltip. Die fünf Knöpfe teilen sich die Breite der Karte gleichmässig und sind mindestens 44 px breit und hoch |

Badges: **Gestoppt**, **Läuft**, **Pausiert** zeigen den Zustand des Players. **Web · n** zeigt, wie viele Browser die eigene Seite offen haben.

**Nur-Lesen-Ansicht** (eigene Seite eines Players, `/player/<id>`). Ein kleiner Knopf «Nur lesen» (Auge) in der Ecke der Seite sorgt dafür, dass dieser Browser im Show-Modus nur zuschaut: GO, Transport, Cue- und Pad-Tasten, Pegel, der Monitor und die Tasten tun hier nichts, die Bedienelemente sind gedimmt, und der Knopf wird zum Schild «NUR LESEN» (antippen schaltet die Option aus). Positionen, Pegelanzeigen und Zeiten bleiben live. Im Edit-Modus hat die Option keine Wirkung. Die Einstellung liegt im Browser (Standard aus) und gibt es nur auf den eigenen Seiten, nie im Hauptplayer. Das ist ein Komfort der Webseite, keine Sperre: Die Server-API bleibt offen, und andere Browser oder Steuergeräte können den Player weiter bedienen.

### Monitor (Kopfhörer): was er braucht

Der Browser baut die Hörverbindung über den Web-Port des Players auf (`POST /api/v1/whep/…`); eine Seite hinter einem Reverse-Proxy oder einer HTTPS-Vorschaltung funktioniert deshalb. Der Ton selbst läuft über UDP (WebRTC): Der UDP-Port `MEDIAMTX_ICE_UDP_PORT` (Standard `8209`) des Players muss vom Browser aus erreichbar sein (im Container oder Pod veröffentlichen, zum Beispiel als `hostPort`), und `NMOS_HOST_ADDRESS` muss die Adresse sein, unter der der Browser den Host erreicht, weil sie als ICE-Kandidat angeboten wird. Kommt kein Ton an, zeigt die Seite nach etwa 10 Sekunden eine Meldung mit dem UDP-Port. Die Einstellungen stehen im README.

### Player aus der Plattform-Konfiguration

Startet die Plattform den Player mit `PLAYERS_JSON` und ist keine Show gespeichert, sind die Player und Ausgänge der Liste von Anfang an da. Es sind normale Player und Ausgänge: umbenennen, ändern, hinzufügen und entfernen wie gewohnt. Sobald eine Show gespeichert ist, wird die Liste ignoriert.

### Pan, Timecode, Webseite

- **Cue-Punkt (Play startet dort, Stopp springt dorthin zurück):** jeder Klick in die Positionsleiste setzt den Cue-Punkt an dieser Stelle, egal ob der Cue gestoppt ist (Standby-Cue, zum Beispiel 2/3 oder 20 s), läuft oder pausiert (dann springt er auch dorthin). Die Leiste zeigt ihn, Play startet dort und Stopp springt immer zur zuletzt angeklickten Stelle statt an den Anfang. Während ein Cue läuft, setzt **Umschalt + Klick** den Cue-Punkt ohne Sprung. Ein Klick auf einen Marker-Strich wirkt wie ein Klick an dieser Stelle. Der Cue-Punkt wird vergessen, wenn du einen anderen Cue wählst oder abspielst (der erste startet dann wieder von vorne), die Cues änderst oder GO ihn benutzt; er wird nicht in der Show gespeichert.
- **Mono-Datei auf Stereo-Ausgang:** Legst du eine Mono-Datei auf einen Stereo-Ausgang, fragt der Player: «Beide Kanäle» spielt sie links und rechts (der Layer bekommt die Kanäle `1,1`), «Nur links» nur links. Bei 5.1 und anderen Ausgängen wird nicht gefragt.
- **Reihenfolge der Player:** (Edit-Modus) Player-Karte oben an der Kopfzeile halten und an die neue Stelle ziehen. Auf dem Touchscreen die Kopfzeile etwa eine Drittelsekunde gedrückt halten, bis die Karte blass wird, dann den Finger bewegen (wer früher bewegt, scrollt die Seite). Nur die Reihenfolge ändert sich: sie wird in der Show gespeichert und ist für alle gleich, auch im State und in der Liste der Bedienoberfläche. Am Processing ändert sich nichts.
- **Durchlaufen (Auto Continue):** (Cue-List-Player) die Cues folgen von selbst aufeinander: jeder Cue auf «Wie der Player», der von selbst endet, wird vom nächsten abgelöst (nach seiner Wartezeit). Ein Cue auf «Stopp» ist ein Haltepunkt und wartet auf Go. Aus: jeder Cue wartet auf Go. Das Symbol neben dem Kopfhörer leuchtet, wenn es an ist.
- **Liste wiederholen:** (Cue-List-Player) wie die Wiederholung eines CD-Players: Wenn der letzte Cue vorbei ist (er endet von selbst, oder Go wurde auf ihm gedrückt), geht der Standby zurück auf den ersten Cue. Es startet nichts von selbst; mit Durchlaufen folgt der erste Cue auf den letzten, und die Liste läuft endlos. Das Symbol neben dem Kopfhörer leuchtet, wenn es an ist. Beide Schalter ändert man im Edit-Modus.
- **Bedienoberfläche** (Control surface): zeigt den Player auf der Fairlight-Konsole (oder einer anderen Bedienoberfläche): ein oder aus, ein kurzer Anzeigename (bis 24 Zeichen), die Position in der Liste der Konsole und die Konsolen, die den Player sehen und bedienen (Namen; leer = alle). Die Konsole liest die Liste und die Cues dieser Player über die API (`docs/panel-api.md`).
- **Fader-Start eines Pads:** in den Pad-Einstellungen unter *Erweitert* der Knopf **Fader-Start …**. Dieselben Quellen wie beim Player (NMOS IS-07 oder TSL-Tally); öffnet der Fader, startet das Pad (oder nichts), schliesst er, blenden die vom Fader gestarteten Instanzen aus (mit der Fade-out-Zeit des Pads), stoppen sofort oder spielen weiter. Stellst du **Bei erneutem Druck** auf **Überlagern**, kommt bei jedem Öffnen des Faders (und bei jedem Druck) eine neue Instanz obendrauf, wie ein Applaus, der voller wird; bis zu 16 Instanzen, dann blendet die älteste aus. Ein von Hand gestartetes Pad spielt beim Schliessen weiter. Pads und Player mit derselben Quelle teilen sich eine Verbindung. Es gibt keinen Limiter: viele Überlagerungen sind lauter, lass im Mischpult Reserve.
- **Fader-Start:** (Cue-List-Player) der Player folgt einem Mischpult-Fader. Quelle: eine NMOS-IS-07-Event-Source (Adresse `ws://…`, Source-ID) oder TSL-UMD-Tally 3.1/5.0 (Port, Screen, Display-Index, Lampe, Farbe; das Mischpult sendet an den Player). Dann: was beim Öffnen passiert (Standby-Cue abspielen, Go, nichts) und beim Schliessen (Stopp, Pause, nichts). Der Dialog zeigt, ob die Verbindung steht und ob der Fader offen ist. Beim Verbinden startet nichts von selbst.

![Dialog Fader-Start](screenshots/fader-start.png)


![Dialog Bedienoberfläche](screenshots/control-surface.png)

- **Pan:** Panning des Players: aus, feste Position oder über die Zeit.
- **Timecode-Start pro Cue und Kachel:** bei einem Timecode, der der Wiedergabe folgt, kann jeder Cue (Cue-Einstellungen, Feld «Timecode-Start») und jede Kachel (Kachel-Einstellungen) den Timecode bei einem eigenen Wert starten, zum Beispiel `10:00:00:00` für Cue 1 und `11:00:00:00` für Cue 2. Leer: der Startwert des Players. Haben zwei Cues denselben Startwert, bekommen sie ein ⚠ und einen Hinweis. Es wird nichts blockiert.
- **Timecode (TC):** Timecode und LTC dieses Players. Er wird auf einem **eigenen LTC-Ausgang** oder auf dem **Haupt-LTC** gesendet, einem Ausgang, den alle Player teilen (eigener Rahmen in der Meter-Bridge). Player auf dem Haupt-LTC teilen sich einen Generator: der zuletzt gestartete treibt ihn, und alle brauchen dieselbe Framerate. Mehrere LTC-Signale lassen sich nicht mischen, darum gibt es auf dem Haupt-LTC immer genau einen Timecode-Wert.
- **Verzögerung (s):** Im Modus *Folgt dem Abspielen* läuft der LTC so viele Sekunden hinter dem Cue her (0 bis 600). Er beginnt beim Startwert minus der Verzögerung und erreicht den Startwert nach der Verzögerung.
- **Web:** eigene Webseite des Players: ein oder aus, Port, Passwort.

## Cue-Zeile (Cue-List-Player)

| Symbol | Bedeutung |
| --- | --- |
| <img src="icons/c-grip.svg" width="16" height="16" alt=""> Sechs Punkte | Ziehen, um die Reihenfolge zu ändern (Edit-Mode) |
| Zahl | Position des Cues in der Liste |
| Zweite graue Zeile | Anzahl Layer und die Ausgänge, auf die sie spielen |
| <img src="icons/c-play.svg" width="16" height="16" alt=""> Play-Dreieck | Diesen Cue jetzt abspielen (ohne den Standby zu verschieben). Läuft der Cue oder ist er pausiert, ist es ein <img src="icons/c-stop.svg" width="16" height="16" alt=""> Stopp-Quadrat: ein Klick stoppt nur diesen Cue, die anderen laufen weiter |
| <img src="icons/c-edit.svg" width="16" height="16" alt=""> Stift | (Nur im Edit-Modus; im Show-Modus ausgeblendet.) Das Cue-Popup öffnen: oben die Felder des Cues, darunter alle Layer. Der Layer, den man bearbeitet, ist gross (der Wellenform-Editor sitzt direkt darin, kein zweites Fenster; ungespeicherte Änderungen bleiben bis «Save» oder «Revert» erhalten, beim Wechsel des Layers oder Schliessen wird vorher gefragt), die anderen sind schmale Zeilen (Nummer oder Streifen anklicken, um einen zu bearbeiten). Layer an den sechs Punkten ziehen, um sie umzusortieren; «+ Layer» fügt einen hinzu. Änderungen werden sofort gespeichert, «Fertig» oder Esc schliesst. Das Popup füllt das Browserfenster und scrollt darin |
| <img src="icons/c-wave.svg" width="16" height="16" alt=""> Wellenform / Bearbeiten | Den Wellenform-Editor des Layers öffnen: Bereich, Fades, Pegel, Level-Kurve, Normalisieren |
| **Standby** (blau) | Der Cue, der mit dem nächsten Go startet |
| **Läuft** (grün) | Der Cue spielt gerade. Die Füllung zeigt die Position |
| **Pause** (orange) | Der Cue ist pausiert |

![Cue-Popup mit geöffnetem Bereich Erweitert](screenshots/cue-popup.png)

### Aus ZIP importieren

Das ⋮-Menü eines Cue-List-Players hat **Aus ZIP importieren …** (Edit-Modus, Player angehalten). ZIP wählen: Die Audiodateien landen in einem Bibliotheksordner mit dem Namen des ZIP (ein einzelner äusserer Ordner im ZIP entfällt; gleiche Dateien mit gleichem Inhalt werden wiederverwendet, anderer Inhalt bekommt einen freien Namen). Die Cues werden an die Liste angehängt oder ersetzen sie; ein Schalter nimmt auch Audiodateien auf, die die Liste nicht nennt.

Eine optionale `audio-files.csv` im ZIP gibt Reihenfolge und Namen vor:

```
Number,Type,Name,File Target
1,audio,Intro,audio/intro.wav
,section,Pause,
2,audio,"Song, live",audio/song.wav
```

Pro Zeile mit Datei ein Cue, benannt nach `Name` (leer: Dateiname). Zeilen ohne Dateiziel und Zeilen, deren `Type` nicht `audio` ist, werden übersprungen; dieselbe Datei in mehreren Zeilen wird einmal gespeichert und von jedem Cue benutzt. Das Ziel wird über den Pfad gefunden, ohne Gross-/Kleinschreibung, über das Pfadende oder den Dateinamen; Namen, die das ZIP nicht enthält, stehen im Ergebnis. Ohne CSV wird jede Audiodatei ein Cue, in natürlicher Reihenfolge (`2 …` vor `10 …`). Jeder Cue spielt auf dem ersten passenden Ausgang des Players; eine Mono-Datei auf einem Stereo-Ausgang spielt auf beiden Seiten. Danach zeigt eine Übersicht, was hinzukam und was ausgelassen wurde. Dasselbe gibt es als `POST /api/v1/players/{id}/import-zip` (siehe API-Dokument).

### Speicher sparen

Im Show-Modus sind alle Cues eines Players dekodiert im Speicher. Für lange Shows hat das Player-Menü (⋮) **Speicher sparen …** (Edit-Modus; standardmässig aus): Dann bleibt nur ein Fenster von Cues im Speicher, standardmässig drei (der Standby-Cue und die zwei danach; mit Repeat läuft das Fenster zum Anfang weiter), dazu die laufenden Cues und der Cue nach jedem. Während du spielst, werden die nächsten Cues im Hintergrund dekodiert und die hinter dem Fenster freigegeben. Die Prüfung beim Wechsel in den Show-Modus zählt nur das Fenster, so besteht auch eine Show, die grösser ist als der Speicher (die übrigen Dateien müssen vorhanden sein). Ein kleines Symbol auf der Player-Karte zeigt, dass die Option an ist.

Springst du zu einem Cue, der noch nicht im Speicher ist, zeigt seine Zeile **Lädt …** und er startet, sobald er bereit ist; Go auf einen Cue im Fenster ändert nichts. Lässt sich eine Datei nicht dekodieren, endet das Warten und der Zustand trägt den Fehler. Player ohne die Option bleiben unberührt.

### Protokoll

Mit der Taste **Protokoll** in der linken Leiste öffnest du das Sendeprotokoll (standardmässig aus). Ist «Protokoll aufzeichnen» an, wird jeder Start, Handstopp, natürliches Ende und Panic eines Cues oder Pads mit Datum und Zeit, Timecode, Player, Cue, Dateinamen und Auslöser geschrieben (Bildschirm, API, Fader, automatisch, MIDI, Taste oder ein Name, den ein Pult im Header `X-Source` mitschickt). «Nur im Show-Modus protokollieren» (standardmässig an) schreibt nur, solange das Programm im Show-Modus ist; Proben und Tests im Edit-Modus hinterlassen also keine Einträge, und der Dialog zeigt «Wartet auf den Show-Modus», bis du umschaltest. Im Dialog stellst du ein, wie viele Tage bleiben (30), das Grössenlimit (50 MB, die ältesten Tage gehen zuerst) und den freien Platz, unter dem das Schreiben stoppt (100 MB); das Protokoll kann den Datenträger also nie füllen, bei Erreichen einer Grenze pausiert es und sagt es. Heute, die letzten 7 Tage oder alles lässt sich als CSV herunterladen, alles auch als JSON; eine Liste nach Player und Datum filtern, und das Protokoll löschen (Edit-Modus, mit Rückfrage). «Warnungen und Fehler» zeigt die letzten Meldungen des Programms. Das Protokoll liegt im State-Ordner und gehört nicht zur gespeicherten Show.

### Was am Ende eines Cues passiert

Die Symbole stehen am Ende der grauen Zeile des Cues. Eingestellt werden sie im offenen Cue: **Vor diesem Cue** (sofort starten oder auf dem nächsten Beat, Takt oder Marker des laufenden Cues), **Nach diesem Cue**, «Bei Stopp von Hand: weiter mit dem nächsten Cue», **Solo** und **Loop**. Zu den bisherigen Symbolen kommen ein Pfeil nach unten («Bei Stopp von Hand weiter mit dem nächsten Cue»), ein Stoppzeichen («Stopp: der nächste Cue wartet auf GO») und ein Raster (Start auf Beat, Takt oder Marker). Ein Cue mit lauter Standardwerten zeigt kein Symbol. **Timecode-Start** steht oben neben «Cue löschen».

| Symbol | Einstellung | Was es macht |
| --- | --- | --- |
| (kein Symbol) | Wie der Player | Folgt dem Schalter Durchlaufen des Players: aus wartet der nächste Cue auf Go, an startet er, wenn dieser zu Ende ist |
| (kein Symbol) | Stopp | Ein Haltepunkt: der nächste Cue wartet auf Go, auch mit Durchlaufen |
| <img src="icons/c-cont.svg" width="16" height="16" alt=""> Zwei Pfeile nach unten | Auto-Continue | Der nächste Cue startet zusammen mit diesem, nach der Wartezeit, falls eine gesetzt ist (zum Beispiel `+1.5 s`) |
| <img src="icons/c-follow.svg" width="16" height="16" alt=""> Pfeil, der nach rechts abbiegt | Auto-Follow | Der nächste Cue startet, wenn dieser zu Ende ist, nach der Wartezeit, falls eine gesetzt ist |
| <img src="icons/c-loop.svg" width="16" height="16" alt=""> Zwei Pfeile im Kreis | Loop | Der Cue spielt immer wieder, bis er gestoppt wird. Ein Loop-Cue kann kein Auto-Follow haben |
| <img src="icons/c-solo.svg" width="16" height="16" alt=""> Kreis mit Punkt | Solo | Wenn dieser Cue startet, stoppen die laufenden Cues mit einem 50-ms-Fade |

Im offenen Cue gibt es zudem **Start**: «Sofort» (Standard), oder «Auf dem nächsten Schlag / Takt / Marker des laufenden Cues». Läuft ein anderer Cue des Players und hat die erste Datei dieses Cues ein Beat-Raster (oder Marker), startet dieser Cue genau auf dessen nächstem Schlag, Takt oder Marker, samplegenau. Ohne laufenden Cue, ohne Raster oder Marker, bei einem Cue, der in einer Schleife läuft oder pausiert, oder bei einer Stelle mehr als 30 s entfernt startet er sofort. Nicht für Livemusik.

Bei einem Start auf Schlag, Takt oder Marker zeigt der offene Cue auch **Laufender Cue** und **Ausblenden bei der Übergabe**. Standard: Der laufende Cue endet genau in dem Sample, in dem dieser Cue startet (Übergabe: der Ausklang desselben Songs übernimmt), mit einer 2-ms-Blende gegen Knacken; wählbar sind ein harter Schnitt (0 ms), eine kurze 20-ms-Blende oder das Ausblenden des laufenden Cues, oder der laufende Cue läuft weiter. Ein per Übergabe beendeter Cue startet seinen eigenen Folger nicht.

**Master-Layer.** Der oberste Layer eines Cues ist sein Master (bei mehreren Layern mit «Master» markiert; Layer per Ziehen umsortieren, um den Master zu wechseln). Beat-Raster und Marker, die «Auf dem nächsten Schlag / Takt / Marker starten» nutzt, stammen aus der Datei des Masters. Der Cue endet mit seinem längsten Layer. Ein tieferer Layer, der länger läuft als der Master, zeigt den Hinweis «Dieser Layer ist länger als der Master (+x s)» mit dem Knopf «Out an Master anpassen» (Out wird so gesetzt, dass der Layer zusammen mit dem Master endet); der Waveform-Editor markiert mit einer Linie «Master», wo der Master endet. Es wird nichts abgeschnitten und das Speichern nie blockiert. Alle Layer starten zusammen mit dem Cue; die Startverzögerung eines Layers (Standard 0) lässt ihn später beginnen. In und Out schneiden nur die Audiodatei dieses Layers zu (Stille am Anfang oder Ende) und folgen nie einem anderen Layer.

**Erweitert**-Bereiche: selten gebrauchte Felder sind eingeklappt, damit die Dialoge kurz bleiben. Es gibt sie in den Pad-Einstellungen (Gruppe, Fades, Timecode-Start) und bei Fader Start (Schwellwert der IS-07-Zahlen, TSL-Screen, Display-Index, Lampe und Farbe). Ein Bereich öffnet sich von selbst, wenn eines seiner Felder einen anderen Wert als den Standard hat; sonst merkt sich der Browser, ob du ihn offen gelassen hast.

Im offenen Cue gibt es zudem **Bei Stopp von Hand: weiter mit dem nächsten Cue**: nach einem Stopp von Hand (Taste, Pult, Fader Start schliesst; nicht Panic) rückt die Bereitschaft zum nächsten Cue vor, der nicht von selbst startet.

Automatische Starts werden etwa alle 100 ms getaktet, nicht auf das Sample genau. Ein Stop, ein Panic oder ein Solo bricht wartende Cues ab. Ein pausierter Player startet nichts von selbst.

### Farben der Zeitanzeige

Solange ein Titel läuft, sind Positionsbalken, grosse Uhr und Cartwall-Kachel grün. Bei **5 s oder weniger** Restzeit werden sie **orange**, bei **2 s oder weniger rot**. Pausierte Cues und Loop-Pads behalten ihre Farbe. Die grosse Uhr ist nie breiter als ihre Karte, sie läuft also nicht ins Timecode-Feld.

### Scrollen

Die Liste scrollt so, dass der laufende Cue an zweiter Stelle steht und der nächste sichtbar bleibt. Bei wenig Platz steht der laufende Cue oben. Während ein Cue zum Bearbeiten offen ist, scrollt nichts.

## Routing-Matrix

Ein Layer kann jeden Kanal seiner Datei auf jeden Kanal jedes Ausgangs des Players schicken, jeweils mit eigenem Pegel in dB. Ein Layer kann so mehrere Ausgänge gleichzeitig speisen und bleibt sample-genau synchron. Die Matrix ersetzt die einfache Kanalwahl, das Surround-Panning und die Stereo-Pan-Kurve dieses Layers. Im Cue-Popup hat der grosse Layer den Knopf «Routing …». Er macht aus dem aktuellen Ausgang und den Kanälen gleichwertige Zellen und zeigt die **Kanalliste**: eine Zeile pro Dateikanal mit Wellenform, seinen Zielen (Ausgang · Kanal und Pegel in dB, mit dem Kreuz entfernen) und dem Menü «+ Ziel», das alle Ausgänge des Players mit ihren Kanälen auflistet. Ein Kanal kann mehrere Ziele haben (eine Mono-Datei auf L und R oder auf zwei Ausgänge). **Matrix …** öffnet die Expertenansicht: Zeilen sind die Dateikanäle, Spalten alle Ausgänge des Players, nach Ausgang gruppiert (Klick auf den Gruppennamen klappt sie zu). Ein Klick auf eine Zelle schaltet sie ein (0 dB) oder aus; Doppelklick oder eine Zahl tippen und das Mausrad (Shift: gröber) stellen den Pegel ein. Das Vorlagenmenü (1:1, ITU 5.1, Film 5.1 für Dateien in der Reihenfolge L C R Ls Rs LFE, Mono → Stereo, Stereo → Mono) und «1:1» füllen die Zellen des daneben gewählten Ausgangs; «Fertig» speichert. **Routing löschen** geht zurück zu einem Ausgang mit dem Kanalfeld. Ein Layer braucht mindestens eine Zelle. Die API steht in `docs/api.md` (`routing` eines Layers, `POST /api/v1/routing/preset`).

![Kanalliste eines Layers mit Routing](screenshots/routing-channels.png)

![Routing-Matrix: Dateikanäle als Zeilen, alle Ausgänge des Players als Spalten](screenshots/routing-matrix.png)

## Wellenform-Editor

Er sitzt im Cue-Popup, im grossen Layer (im Show-Modus wird er nicht angezeigt). Das Pegelfeld zeigt Spitze und integrierte Lautheit (LUFS) der ganzen Datei, jeweils nach dem Pegel des Layers. Die Datei selbst wird nie verändert.

![Level-Kurve](screenshots/editor-level-curve.png)

![Pan-Kurve](screenshots/editor-pan-curve.png)

![Surround-Pan eines Punktes](screenshots/editor-surround-pan.png)

![Beat-Raster und Marker im Wellenform-Editor](screenshots/editor-markers-grid.png)

![Dialog Export](screenshots/export-dialog.png)

| Element | Was es macht |
| --- | --- |
| In, Out | Der gespielte Bereich. Ränder ziehen, oder den Cursor setzen und *Set In* / *Set Out* nutzen |
| Fade-Griffe (oben) | Fade-in und Fade-out, mit Kurve |
| Pegel, Normalisieren | Ein Pegel für den ganzen Layer; Normalisieren setzt ihn aus gemessenem Peak oder gemessener Lautheit |
| **Exportieren …** | Rendert den gespielten Bereich so, wie er klingt (Fades mit Kurve, Level-Kurve, Pegel; die Kanäle des Layers), als WAV-Datei mit 24 Bit oder 32 Bit Float, 48 kHz, ohne Routing und Pan. *Download* gibt die Datei an den Browser; *In Bibliothek speichern* legt sie zu den anderen Dateien (Edit-Modus; ein vorhandener Name wird erst nach Rückfrage ersetzt, nie eine Datei, die Cues benutzen). *Diese Datei im Layer verwenden* spielt danach die neue Datei ganz ab (der Schnitt ist eingerechnet; Pan, Verzögerung und Mute bleiben). Das Original ändert sich nie. Ein Ergebnis über 4 GiB wird abgelehnt (Bereich kürzer wählen) |
| **Level-Kurve** | Pegel über die Zeit. Einschalten, in den gespielten Bereich klicken, um einen Punkt zu setzen, einen Punkt ziehen (Höhe = Pegel, der untere Rand ist −∞), Doppelklick löscht ihn. Zwischen zwei Punkten läuft der Pegel gleitend in dB; vor dem ersten und nach dem letzten Punkt gilt deren Wert. Die Kurve wirkt zusätzlich zu Pegel und Fades. Die Vorschau des Editors spielt sie mit (und die Fades) |
| **Pan-Kurve** | Position über die Zeit auf einem Stereo-Ausgang (links ↔ rechts). Funktioniert wie die Level-Kurve: klicken setzt einen Punkt (Höhe = Position, die Mitte ist Zentrum), ziehen verschiebt, Doppelklick löscht. Ein Mono-Layer wird mit konstanter Leistung gepannt, ein Stereo-Layer bekommt eine Balance. Nicht für Surround-Ausgänge (dort der Panning-Dialog). «Am Cursor teilen» schneidet auch diese Kurve mit. Die Vorschau spielt sie noch nicht |
| **Pan-Kurve (Surround)** | Bei einem Surround-Ausgang (3, 6, 8, 10 oder 12 Kanäle, Mono- oder Stereo-Datei, Panning für den Player eingeschaltet) zeigt die Pan-Kurve den Azimut über die Zeit (oben −180°, Mitte 0° vorne, unten +180°). Klicken setzt einen Punkt, ziehen verschiebt ihn in Zeit und Azimut, **ein Klick auf einen Punkt** öffnet den Lautsprecherring mit der ganzen Position an diesem Punkt: Azimut, Höhe (10 und 12 Kanäle), Spread, Divergenz, LFE. Den Puck um den Ring ziehen setzt den Azimut, **zur Mitte ziehen die Divergenz** (Ring = 0 %, Mitte = gleicher Pegel auf allen Lautsprechern = 100 %); der Regler «Divergenz» bewegt den Puck mit. Der Ring lässt sich auch mit der Tastatur bedienen: anklicken oder mit Tab anwählen, dann Links/Rechts für den Azimut und Auf/Ab für die Divergenz (Umschalt: 10er-Schritte). «Delete point» (Punkt löschen) ist in diesem Popup. Bei «Fixe Position» gibt es genau einen Punkt. «Am Cursor teilen» schneidet die Kurve mit |
| **Kurve löschen** | Entfernt alle Punkte der Kurve |
| **Verzögerung** (obere Zeile jedes Layers, zwischen Datei und Kanälen) | Dieselbe Startverzögerung direkt in der Layer-Zeile des Cue-Popups (Millisekunden); bleibt mit dem Feld im Editor abgeglichen. Der Pegel in einer Layer-Zeile hat einen Regler und ein Zahlenfeld in dB (Wert tippen, Enter übernimmt; Doppelklick auf den Regler: 0 dB) |
| **Startverzögerung (ms)** | Der Layer startet so lange nach dem Cue-Start: davor ist Stille. Zusammen mit *Am Cursor teilen* fügt das Stille zwischen zwei Teilen ein |
| **Beat-Raster** | Für gleichmässige Studioaufnahmen (ein produzierter Song, ein Klickteppich), nicht für Livemusik. **Tempo** (bpm) eingeben, antippen (**Tap**) oder von **Erkennen** aus den ersten 150 s der Datei schätzen lassen (eine Schätzung: nach Gehör prüfen und korrigieren; weitere Kandidaten wie halbes oder doppeltes Tempo gibt es als Tasten). Den **ersten Schlag** mit «Am Cursor» setzen oder seine Zeit eintippen; **Schläge pro Takt** legt die Takte fest. Das Raster erscheint als feine Linien in der Wellenform (Takte kräftiger). **Am Raster einrasten** lässt Cursor, In, Out und verschobene Marker am nächsten Schlag einrasten (Umschalt beim Verschieben eines Markers schaltet es für diese Bewegung ab). Das Raster gehört zur **Datei**, wird von selbst gespeichert (Edit-Mode), in derselben versteckten Datei wie die Marker, und wird von der Cue-Option «Start» benutzt (siehe Cues) |
| **Marker** (Taste `M`) | Markiert die Cursor-Position. Marker gehören zur **Datei**, nicht zum Layer: sie gelten in jeder Show und in jedem Cue, der die Datei verwendet. Sie markieren nur Stellen zum Ansehen und Anspringen und ändern nichts am Abspielen. Namen (optional) und Zeit stehen in der Liste unter der Wellenform; ⏵ setzt den Cursor dorthin, ✕ löscht. Höchstens 64 pro Datei. Ein Klick auf die Beschriftung in der Wellenform setzt den Cursor auf den Marker. Die Beschriftung seitlich ziehen verschiebt den Marker (Umschalt: zehnmal feiner, bleibt in der Datei); Entf oder Rücktaste löscht den Marker unter dem Cursor. Sie werden von selbst gespeichert (Edit-Mode), in einer versteckten Datei `.<Name>.markers.json` neben der Audiodatei. Im Thumbnail erscheinen sie als dünne Linien, in der Positionsleiste des Cues als Striche: ein Klick darauf springt dorthin, solange der Cue läuft, und setzt im Stopp den Cue-Punkt |
| **Am Cursor teilen** | Schneidet den Layer am Cursor in zwei Cues (Cue-List-Player). Den Cursor setzt man mit einem Klick auf die Wellenform (bei ausgeschalteter Level-Kurve). Der zweite Cue heisst «Name 2». Eine Level-Kurve wird mitgeschnitten |


**Vorschau und Tasten des Editors.** Während die Vorschau läuft, wandert eine rote Abspiellinie durch die Wellenform (die Ansicht folgt), und das Feld Pegel zeigt die Spitze der Vorschau. Leertaste startet oder pausiert die Vorschau am Cursor (beim Stopp springt der Cursor dorthin), **1** und **2** zoomen hinaus und hinein, **M** setzt einen Marker am Cursor (auch im Editor im Cue-Popup; Tippen in einem Feld gilt nie als Editor-Taste). Marker haben einen Griff auf dem Lineal; beim Darüberfahren erscheint der Name, ziehen verschiebt sie. Abspiellinie und Pegel werden um die gemessene Verzögerung des Audios (WebRTC-Statistik) hinter der Serverposition gezeichnet, passend zu dem, was du hörst; der Schalter «Verzögerung ausgleichen» neben Vorhören schaltet das ab, um den Unterschied zu hören (er zeigt die Schätzung, zum Beispiel «≈ 180 ms»); die Steuerung hat eine optionale «Verzögerung der Vorschau (ms)» zum Von-Hand-Einstellen. Die Tasten stehen in der Steuerung unter «Editor-Tasten» und lassen sich dort ändern (gilt für alle Player); gelernte MIDI-, OSC- und Tastenzuweisungen haben in Edit einen Knopf «Taste ändern».

## Cartwall

Eine Datei aus der Mediathek auf eine Kachel ziehen, um sie zu füllen (Edit-Modus). Eine Kachel im Edit-Modus antippen öffnet ihre Einstellungen; das Dreieck auf der Kachel spielt sie zur Probe. Ein kurzer Hinweis unter dem Raster nennt diese Schritte nur, solange die Cartwall noch keine Datei enthält. Unter einer Cue-Liste steht kein solcher Hinweis; eine leere Liste zeigt «Keine Cues. Datei aus der Mediathek hierher ziehen oder + Cue drücken».

| Symbol oder Farbe | Bedeutung |
| --- | --- |
| Kachelfarbe | Die Farbe des Pads (in den Pad-Einstellungen) |
| **Bereit** | Das Pad ist spielbereit |
| **Läuft** (grüne Kachel, Balken unten) | Das Pad spielt. In den letzten Sekunden orange und rot, wie oben |
| **Blendet aus** (orange) | Das Pad stoppt mit seinem Fade-out |
| **Fehlt** | Die Datei des Pads ist nicht in der Mediathek |
| <img src="icons/c-play.svg" width="16" height="16" alt=""> Play-Dreieck auf der Kachel | Testspiel in den Pad-Einstellungen |
| <img src="icons/c-gear.svg" width="16" height="16" alt=""> Zahnrad | Pad-Einstellungen: Datei, Ausgang, Pegel, Modus, Fades, Gruppe |
| <img src="icons/c-more.svg" width="16" height="16" alt=""> Drei Punkte | Cartwall-Menü: **+ Bank**, **Bank umbenennen**, **Rastergrösse …** (Zeilen und Spalten), **Bank löschen** (Edit-Modus), **Vollbild** (Ansicht der Cartwall), danach Umbenennen, Ausgänge, Timecode, Webseite, Bedienoberfläche, Player löschen |
| <img src="icons/pad-gate.svg" width="16" height="16" alt=""> Pfeil auf eine Linie | Modus **Gate**: spielt nur, solange die Kachel gehalten wird |
| <img src="icons/pad-toggle.svg" width="16" height="16" alt=""> Schalter | Modus **Toggle**: Druck startet, nochmal Druck stoppt |
| <img src="icons/pad-loop.svg" width="16" height="16" alt=""> Zwei Pfeile im Kreis | Modus **Loop**: spielt bis zum Stopp |
| (kein Symbol) | Modus **One-Shot**: spielt einmal |

![Cartwall-Menü](screenshots/cartwall-menu.png)

## Stream-Player

| Element | Bedeutung |
| --- | --- |
| Play / Stop | Den Stream starten oder stoppen. Stop ist rot, solange der Stream läuft |
| Pegel | Pegel des Streams, im Show-Modus änderbar |
| Grüner Balken unter dem Status | Wie voll der Puffer ist |
| Zwei dünne Balken | Pegel des Stream-Audios, links und rechts: der Beweis, dass Audio ankommt |
| Status | Gestoppt, Verbindet, Puffert, Spielt, oder «Stream fehlt» mit dem Grund. Eine verlorene Verbindung baut sich von selbst wieder auf |

## Meter-Bridge (rechts, auf schmalen Bildschirmen unten)

Der runde Griff am linken Rand der Bridge (Desktop) schaltet zwischen **normal**, **schmal** (nur Balken, ohne Namen) und **ausgeblendet** (schmaler Streifen) um. Die Player bekommen den frei werdenden Platz; die Wahl bleibt in diesem Browser gespeichert.

Ein Rahmen pro Player, in der Farbe des Players. Der obere Balken der Player-Karte hat dieselbe Farbe, so sieht man, welche Meter zu welchem Player gehören. Der **Haupt-LTC** hat einen eigenen grauen Rahmen.

| Element | Bedeutung |
| --- | --- |
| Kanalnamen | Unter den Balken: M, L R, L R C, 5.1 = L R C LFE Ls Rs, 7.1 = L R C LFE Lss Rss Lrs Rrs, dazu Ltf Rtf Ltr Rtr bei 5.1.4 und 7.1.4; andere Kanalzahlen sind nummeriert |
| Balken | Ein Balken pro Kanal, Skala −60 bis 0 dBFS, weisse Linie = Peak-Hold |
| Grün, gelb, rot | Normaler Pegel, hoher Pegel, nahe Vollaussteuerung |
| Kopfhörer neben dem Ausgangsnamen | Diesen Ausgang im Browser abhören: sein Stereo-Downmix, wie er hinausgeht (der Downmix aus dem Dialog Downmix; 7.1.4 und andere Mehrkanal-Ausgänge werden auf Stereo gefaltet, ein Mono-Ausgang wie LTC kommt auf beiden Seiten). Mehrere Ausgänge können zugleich an sein; sie werden addiert, ein weicher Limiter hält die Summe unter Vollaussteuerung. Es ist das Signal des Ausgangs: ein Player auf «Live stumm» ist dort nicht zu hören. Der allgemeine Kopfhörer links hört weiterhin alles, was die Players spielen |
| Ausgangsname über den Balken | Eine Gruppe pro Ausgang des Players |
| **Stream** | Der Pegel des eigenen Audios eines Stream-Players, vor dem Ausgang |
| (kein Rahmen) | Ein Ausgang, den kein Player nutzt, hat kein Meter |
| «→ Name» unter einem Ausgang | Empfänger, die mit dem Sender des Ausgangs verbunden sind (aus der NMOS-Registry), oder «nicht verbunden» |

### Downmix-Matrix

Der Dialog Downmix zeigt das Preset, das der Monitor nutzt, wie im Audio-Mixer: den Namen, die Wahl «Matrix von [Format] nach [stereo]» (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4) und eine Tabelle mit einer Zeile je Ausgangskanal und einer Spalte je Eingangskanal (L R C LFE Ls Rs …). Die Zellen sind Pegel in dB; **off** ist stumm. Zelle anklicken und eine Zahl von −120 bis +24 eingeben, oder `off` oder `-inf` (alles ab −120 und darunter wird off); Pfeil hoch und runter wechseln die Zeile. Zellen, die von der Referenz (ITU-R BS.775) abweichen, haben einen Rahmen, und die Zeile «Geänderte Paare» nennt die abweichenden Paare. **Anwenden** speichert und der Monitor nutzt es sofort, **Rückgängig** nimmt nicht angewendete Änderungen zurück, **Paar auf Referenz** setzt das gezeigte Paar auf die Referenz. **Exportieren** schreibt das Preset im Format des Audio-Mixers, **Importieren …** liest eines (ein Preset oder die ganzen Mixer-Einstellungen), **Zurück auf Referenz** löscht das gespeicherte Preset. Paare, die das Preset nicht enthält, nutzen die Referenz. Es ist immer nur ein Preset aktiv; aus der Referenz wird «Custom», sobald du eine Änderung anwendest. Der Monitor nutzt die Matrizen nach Stereo.
