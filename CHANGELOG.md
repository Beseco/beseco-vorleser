# Änderungsprotokoll

Alle nennenswerten Änderungen an Hedgie (bis 0.5 „Vorleser“). Die Versionsnummern folgen [Semantic Versioning](https://semver.org/lang/de/).

## 0.11.0 – 2026-12-24

- Neu: **Tempo und Lautstärke per Tastenkombination** – Strg+Alt+Pfeil hoch/runter ändert das Tempo um eine Stufe, Strg+Alt+Pfeil rechts/links die Lautstärke um 10 Prozentpunkte, auch während des Vorlesens, ohne dass es abbricht. Eine kurze Meldung zeigt den neuen Wert; er wird gemerkt. Windows-Stimmen übernehmen die Änderung sofort, KI-Stimmen die Lautstärke sofort und das Tempo ab dem nächsten Satz. Die Tasten stehen in `settings.ini` (`hotkey_faster`, `hotkey_slower`, `hotkey_louder`, `hotkey_quieter`); Pfeiltasten sind dort jetzt als „Hoch“, „Runter“, „Links“, „Rechts“ erlaubt
- Intern: Der Programmcode ist aufgeräumt – der große Programmkern ist nach Aufgaben auf mehrere Dateien verteilt (Vorlesen, Dokument, Menüs, Tastenkürzel, KI, Diktat, Einstellungen); für Nutzer ändert sich nichts

## 0.10.1 – 2026-12-24

- Behoben: Der Bau der Setup-Datei bei GitHub brach ab (Installationsprogramm-Baukasten in falscher Version angefordert). Inhaltlich entspricht 0.10.1 der Version 0.10.0, die deshalb keine Setup-Datei bekam

Änderungen von 0.10:

- Neu: Die im Wörterbuch eingetragene **Aussprache** wird beim Vorlesen (Windows- und KI-Stimmen) und beim Speichern als Audio verwendet, z. B. „GPO“ → „Ge Pe O“. Ersetzt werden nur ganze Wörter (Groß-/Kleinschreibung beachtet); die Markierung beim Mitlesen bleibt am Originaltext
- Behoben: Beim Diktieren gingen Wörter verloren – leise Wortanfänge, kurze Ein-Wort-Sätze wie „Ja.“, eine leise Stimme direkt nach dem Start, das letzte Wort beim Beenden und Teile sehr langer Sätze ohne Pause. Außerdem verschluckt Hedgie keine echten Sätze mehr, nur weil sie „Copyright“ oder „Untertitel“ enthalten
- Neu: Beim Zusammenfassen langer Texte zeigt das Ergebnisfeld jetzt „Lese Teil x von y“, einen Fortschrittsbalken und die ungefähre Restzeit (ab dem zweiten Teil); kurze Texte zeigen „Wird zusammengefasst …“
- Neu: Läuft das Vordergrundfenster mit Administratorrechten, zeigt Hedgie jetzt einen Hinweis, statt still nichts zu tun (Windows blockiert dort Markierung und Diktat)
- **Hörbuch-Modus:** Beim erneuten Öffnen einer Datei geht es an der zuletzt gelesenen Stelle weiter (für die letzten 50 Dateien, gespeichert in `%APPDATA%\Vorleser\lesestand.json`; abschaltbar zusammen mit „Text und Lesestand merken“)
- Neu: Hedgie erkennt Kapitel – EPUB über das Inhaltsverzeichnis, DOCX/ODT an den Überschriften 1–3, HTML an h1–h3, PDF an den Lesezeichen. Das neue Menü **Gehe zu** listet sie; ein Klick springt hin, beim Vorlesen geht es dort weiter. Alt+Bild ab / Alt+Bild auf: nächstes bzw. voriges Kapitel
- Neu: **Lesezeichen** mit Strg+D setzen, im Menü „Gehe zu“ anspringen oder alle entfernen (bis zu 20 je Datei, bleiben beim erneuten Öffnen erhalten)
- Neu: **Kapitel einzeln als MP3 speichern** (Datei-Menü): je Kapitel eine Datei „Name - 01 - Kapiteltitel.mp3“ mit Titel, Album und Nummer als ID3-Tag
- Dokumente ohne erkennbare Kapitel werden gelesen wie bisher
- **Schöneres Lesefenster:** Kapitelüberschriften erscheinen groß und fett, Absätze haben Abstand, 1,5-facher Zeilenabstand, die Textspalte ist auf rund 70 Zeichen begrenzt und mittig, Fließtext in Georgia. Schriftgröße mit Strg+Mausrad oder Strg+Plus/Minus (Strg+0 zurück). Eingefügter Text kommt immer ohne Formatierung ins Textblatt; der vorgelesene Text bleibt unverändert
- Behoben: Manche E-Books (z. B. von Rowohlt/Bookwire) brachten Hedgie beim Öffnen zum Absturz – ausgelöst durch ein geschütztes Leerzeichen direkt vor Anführungszeichen wie „»“. Solche Bücher öffnen sich jetzt normal. Geht beim Einlesen einer Datei trotzdem etwas schief, meldet Hedgie „Die Datei lässt sich nicht lesen.“ statt sich zu beenden

## 0.7.3 – 2026-12-10

- Behoben: Windows-Stimmen lasen auf manchen PCs stumm vor. Die Markierung lief mit, aber es war nichts zu hören. Ursache war ein fest eingetragenes Ausgabegerät in den Windows-Spracheinstellungen, das Software wie Oculus auf ihr virtuelles Audiogerät setzt. Windows-Stimmen geben jetzt wie die KI-Stimmen immer auf dem Windows-Standardgerät aus

## 0.7.2 – 2026-12-10

- Behoben: Mit Windows-Stimmen lief das Vorlesen manchmal scheinbar weiter (Markierung wanderte mit), war aber nicht zu hören. Das passierte, wenn Windows inzwischen auf ein anderes Ausgabegerät umgeschaltet hatte, etwa beim An- oder Abstecken eines Headsets, über Bluetooth, Dockingstation oder Remotedesktop. Hedgie verbindet sich jetzt bei jedem Vorlesen mit dem aktuellen Standardgerät

- **Neue Einstellungen:** übersichtlich in fünf Seiten mit Navigation links – Vorlesen, Diktieren, KI-Assistent, Tastenkürzel, Allgemein. Die bisherigen „KI-Einstellungen“ sind dort aufgegangen (Seite KI-Assistent, mit KI-Check „Dieser PC“). Neu einstellbar: Mikrofon, Spracherkennung, automatische Korrektur nach dem Diktat, Korrekturstufe und eigene Anweisung, Mit Windows starten. Öffnen mit Strg+, oder Extras → Einstellungen
- **Aufgeräumte Menüs:** In der Menüleiste stehen nur noch Befehle. „Stimme“ ist unter „Wiedergabe“ gewandert; Schalter wie Mikrofon, Füllwörter, Mini-Pille, Autostart und Officeassistent stehen jetzt in den Einstellungen. Auch das Menü im Infobereich ist kürzer
- Neu: **Letzte Diktate** – die letzten zehn Diktate bleiben erhalten (Assistent, Infobereich und Rechtsklick auf die Mini-Pille); ein Klick legt eines in die Zwischenablage. Gespeichert nur auf diesem PC unter `%APPDATA%\Vorleser\diktate.json`
- Neu: Vorlesen-Knopf in der Diktier-Pille liest das ganze Diktat noch einmal vor (läuft es noch, wird es vorher beendet). Danach bleibt die Pille stehen, bis du dich entscheidest: ✓ so lassen oder ✨ mit KI korrigieren
- Neu: Füllwörter wie „äh“, „ähm“, „hm“ und versehentlich doppelt gesprochene Wörter („ich ich habe“) lässt Hedgie beim Diktieren gleich weg; abschaltbar unter Assistent. Auch die KI-Korrektur lässt sie weg
- Diktier-Pille mit eingerichteter KI: drei Knöpfe. ✓ beendet das Diktat und lässt den Text so, wie er erkannt wurde (auch ohne automatische Korrektur im Hedgie-Fenster); ✨ beendet und korrigiert mit KI. Bisher korrigierte ✓ immer

## 0.7.1 – 2026-11-05

- KI-Stimmen schreiben beim Vorlesen keine Temp-Dateien mehr: Piper liefert jeden Satz über eine Named Pipe direkt in den Speicher. Virenscanner wie Trend Micro Apex One hielten das ständige Anlegen und Löschen der WAV-Dateien im Temp-Ordner für Ransomware und beendeten Hedgie mitten im Vorlesen
- Mit großen KI-Stimmen wird beim Mitlesen auch ein kurzer erster Satz markiert
- Der MP3-Export legt seine Zwischendatei unter `%LOCALAPPDATA%\Vorleser\cache` statt im Temp-Ordner ab
- Neu: Ist nichts markiert, liest Strg+Alt+V (und der sprechende Kopf der Mini-Pille) den Text aus der Zwischenablage vor. Zum Schutz von Passwörtern nur ab sechs Wörtern und nicht, wenn ein Passwortmanager den Inhalt als vertraulich gekennzeichnet hat
- Hedgie wird jetzt für alle Benutzer nach `C:\Program Files\Beubl-IT\Hedgie` installiert; der Installer braucht dafür Administratorrechte
- Die Programmdatei heißt jetzt `Beseco-Vorleser.exe` (auch in der portablen ZIP)
- Beim Update wird die bisherige Installation unter `%LOCALAPPDATA%\Programs\Hedgie` entfernt; Einstellungen, KI-Zugang und heruntergeladene Stimmen bleiben erhalten. Ist die alte Programmdatei noch gesperrt, wird sie beim nächsten Windows-Start gelöscht

## 0.6.3 – 2026-10-23

- Mini-Player und Stimmenfeld im Fenster zeigen den Hedgie-Igel statt der Anfangsbuchstaben der Stimme

## 0.6.2 – 2026-10-23

- Neu: Design wählbar unter Extras → Einstellungen → Design: „Wie Windows“, „Hell“ oder „Dunkel“; wirkt sofort, ohne Neustart

### Aus 0.6.1 (nicht einzeln veröffentlicht): Name überall

- Windows zeigt nach dem Update auch bei „Öffnen mit“, in der Lautstärkemischung und in den Benachrichtigungseinstellungen „Hedgie“ statt „Vorleser“
- Bilder auf der Projektseite zeigen Hedgie mit dem Igel-Symbol

## 0.6.0 – 2026-10-22

- **Aus Vorleser wird Hedgie.** Das Programm kann inzwischen mehr als vorlesen: diktieren, korrigieren, zusammenfassen und Besprechungen protokollieren. Der neue Name gehört zum Igel mit Kopfhörern, dem neuen Programmsymbol
- Einstellungen, KI-Zugang, heruntergeladene Stimmen und Autostart bleiben beim Update erhalten; die alte Verknüpfung „Vorleser“ im Startmenü wird durch „Hedgie“ ersetzt

### Aus 0.5.9 (nicht einzeln veröffentlicht): neues Symbol

- Neues Programmsymbol: der Vorleser-Igel mit Kopfhörern (Infobereich, Fenster, Installer); Logo und Maskottchen liegen in `docs/brand`

## 0.5.8 – 2026-10-22

- KI: Ist der Anbieter kurz ausgelastet („Zu viele Anfragen“, HTTP 429) oder hat er einen kurzzeitigen Serverfehler, versucht der Vorleser es nach 2, 5 und 10 Sekunden selbst erneut; der Fenstertitel zeigt die Wartezeit, Abbrechen geht jederzeit

## 0.5.7 – 2026-10-22

- Mini-Pille und Mini-Player erscheinen auch, wenn das Vorleser-Fenster nur minimiert wird (nicht nur beim Schließen)

## 0.5.6 – 2026-10-22

- Mini-Pille: wandert mit auf den Bildschirm, auf dem gerade gearbeitet wird; lässt sich mit der Maus an eine andere Stelle ziehen und bleibt dort (Rechtsklick → Position zurücksetzen); eingeklappt besser zu sehen (heller Rand, blauer Punkt)

### Aus 0.5.5 (nicht einzeln veröffentlicht): Stimme passend zur Sprache

- Neu: Stimme passend zur Sprache: englischer Text wird mit einer englischen Stimme gelesen, deutscher mit einer deutschen (erkannt werden Deutsch, Englisch, Französisch, Spanisch, Italienisch und Niederländisch). Genommen wird die zuletzt für diese Sprache gewählte Stimme, sonst eine vorhandene, KI-Stimmen zuerst; danach gilt wieder die eingestellte Stimme. Abschaltbar in den Einstellungen

### Aus 0.5.4 (nicht einzeln veröffentlicht): KI schreibt live

- Die KI schreibt live: Zusammenfassung, Protokoll und Korrektur erscheinen rechts Wort für Wort, während sie entstehen
- Während die KI arbeitet, wird „Zusammenfassen“ bzw. „Korrigieren“ zu „Abbrechen“; das bis dahin Geschriebene bleibt stehen

### Aus 0.5.3 (nicht einzeln veröffentlicht): PDFs

- PDFs mit Textebene werden direkt gelesen: viel schneller und zeichengenau (Umlaute, Zahlen, Fachbegriffe); gescannte Seiten gehen weiter über die Texterkennung
- Kopf- und Fußzeilen in PDFs werden übersprungen: Zeilen, die oben oder unten auf vielen Seiten an derselben Stelle wiederkehren, und Seitenzahlen („Seite 3 von 12“, „- 3 -“); abschaltbar in den Einstellungen
- Auf Wunsch prüft zusätzlich die KI die Ränder der Seiten (Einstellungen, Officeassistent); dabei gehen nur die ersten und letzten drei Zeilen jeder Seite an die KI, bei einem Cloud-Anbieter erst nach Rückfrage

### Aus 0.5.2 (nicht einzeln veröffentlicht): Aufnahme zu Protokoll

- Neu: Aufnahme zu Protokoll (Assistent → Aufnahme zu Protokoll …, oder die Datei einfach ins Fenster ziehen): MP3, M4A, WAV, WMA, FLAC und Ton aus MP4-Videos werden lokal mit Whisper abgeschrieben, mit Zeitmarken; mit KI entsteht daraus gleich ein Protokoll mit Teilnehmern, Themen, Beschlüssen, Aufgaben und offenen Punkten
- „Protokoll“ als vierte Art beim Zusammenfassen, auch für eingefügte Abschriften
- Fortschritt im Fenstertitel, Abbrechen über Assistent → Abschrift abbrechen

## 0.5.1 – 2026-10-22

- Neues Design: Textblatt in Lesegröße, unten eine Wiedergabe-Leiste mit großem Vorlesen/Pause-Knopf, Satz zurück/vor, „Satz 3 von 9“ mit Fortschrittslinie, Stimme und Geschwindigkeit („1,2×“) zum Anklicken; hell oder dunkel wie in Windows eingestellt (auch Titel- und Menüleiste)
- Officeassistent als Seitenleiste mit den Registern Zusammenfassen, Diktieren und Korrigieren; Art und Stufe als Knöpfe, Ergebnis mit „Übernehmen“, „Kopieren“ und „Vorlesen“
- Neu: Mini-Pille am unteren Bildschirmrand, immer im Vordergrund, solange das Fenster zu ist (abschaltbar unter Extras bzw. in den Einstellungen): unter der Maus zeigt sie Mikrofon (diktieren) und den sprechenden Kopf (markierten Text vorlesen)
- Neu: kompakte Diktier-Pille: ✕ beenden, Pegel, ✓ fertig (mit KI: gleich korrigieren); Zustand und Zielprogramm stehen im Hinweis darüber
- Neu: Diktieren in jedes Programm (Strg+Alt+D): der Text erscheint dort an der Schreibmarke; getippt wird nur in das Programm, in dem das Diktat begonnen hat. „Korrigieren“ ersetzt dort den diktierten Text durch die korrigierte Fassung
- Neu: Mini-Player beim Vorlesen aus anderen Programmen: Satz zurück/vor, Pause, Geschwindigkeit, Fenster öffnen, Stopp
- Neu: Mikrofon wählbar (Assistent → Mikrofon)

### Außerdem neu seit 0.4.0 (Version 0.5.0 wurde nicht einzeln veröffentlicht)

- Neu: Beseco Officeassistent, optional unter Extras oder im Installer einschaltbar; ausgeschaltet ändert sich nichts
- Arbeitsbereich mit geteilter Ansicht: links der Text, rechts die Zusammenfassung, die gleich vorgelesen wird
- Zusammenfassen (F9) kurz, in Stichpunkten oder ausführlich; lange Texte werden in Teilen verarbeitet
- KI-Anbieter: eigener Server oder dieser PC (Ollama) oder Cloud-Anbieter mit OpenAI-kompatibler Schnittstelle (z. B. IONOS AI Model Hub); Modelle abrufen und Verbindung testen
- KI-Check: zeigt Prozessor, Arbeitsspeicher und Grafikkarte und empfiehlt lokal, Server oder Cloud
- Der Schlüssel wird mit dem Windows-Konto verschlüsselt gespeichert
- Neu: Diktieren (F8) mit lokaler Spracherkennung (Whisper): der Text erscheint während des Sprechens an der Schreibmarke, Aufnahmen verlassen den Rechner nicht. Modell (schnell, genau, sehr genau) einmalig unter Assistent → Diktieren einrichten herunterladen
- Neu: Korrigieren (Umschalt+F8) in Stufen: nur Rechtschreibung, Satzbau glätten, umformulieren oder eigene Vorgabe (z. B. „als freundliche E-Mail“); nach einem Diktat automatisch, wenn eine KI eingerichtet ist
- Die Deinstallation entfernt heruntergeladene Modelle der Spracherkennung
- Neu: Einrichtungsassistent für die KI (Assistent → KI einrichten): auf diesem PC, Ollama-Server im Firmennetz, Cloud-Anbieter mit API-Schlüssel oder ohne KI. Auf diesem PC installiert er bei Bedarf Ollama und lädt ein passendes Sprachmodell; er wählt das Modell aus und prüft die Verbindung. Öffnet sich auch beim ersten Start, wenn der Officeassistent im Installer gewählt wurde
- Ohne eingerichtete KI sind deren Schaltflächen und Menüpunkte gesperrt, statt des Status steht „KI einrichten …“ da; Diktieren geht immer
- Lokale Modelle mit Denkfunktion (z. B. qwen3.5) antworten ohne langes Nachdenken: deutlich schneller auf PCs ohne Grafikkarte
- Aufgeräumtes Hauptfenster: Stimme, Geschwindigkeit, Hörprobe und KI-Stimmen stehen jetzt in den Einstellungen (und wie bisher im Menü „Stimme“); unten zeigt das Fenster die eingestellte Stimme. „Immer im Vordergrund“ unter Extras

## 0.4.0 – 2026-10-21

- Neu: Dateien vorlesen: Word (DOCX), OpenDocument (ODT), RTF, PDF, EPUB, HTML, Textdateien und Bilder; über Datei → Öffnen, durch Hineinziehen oder „Öffnen mit“ im Explorer
- Neu: Texterkennung (OCR) mit der Windows-Texterkennung: Bildschirmausschnitt per Rahmen erkennen und vorlesen (Strg+Alt+O), PDFs und gescannte Dokumente
- Neu: Anleitung beim ersten Start im Textfeld; Hilfe → Anleitung anzeigen / vorlesen
- Große Dateien werden im Hintergrund gelesen, der Fenstertitel zeigt den Fortschritt

## 0.3.0 – 2026-10-20

- Neu: KI-Stimmen (Piper) mit deutlich natürlicherem Klang: Thorsten, Thorsten HD und Kerstin auf Deutsch, Linda und Kristin auf Englisch. Download mit einem Klick über „KI-Stimmen …“, danach ohne Internet
- Mitlesen mit KI-Stimmen satzweise, WAV-Export auch mit KI-Stimmen
- Die Deinstallation entfernt heruntergeladene KI-Stimmen
- Neu: Menüleiste (Datei, Bearbeiten, Wiedergabe, Stimme, Extras, Hilfe) mit Tastenkürzeln: F5 Vorlesen, F6 Pause, F7 Stopp, Strg+O Öffnen, Strg+S als Audiodatei speichern
- Neu: Textdateien öffnen, auch durch Hineinziehen ins Fenster
- Neu: Sprachsystem mit Sprachdateien; weitere Sprachen lassen sich ohne Programmierung ergänzen (siehe `lang/README.md`). Die Sprache wechselt sofort, ohne Neustart
- Nach Updates suchen jetzt auch von Hand (Hilfe → Nach Updates suchen)
- Neu: satzweise springen mit Alt+← / Alt+→ (auch während des Vorlesens) und den Schaltflächen „◀ Satz“ / „Satz ▶“
- Neu: F5 liest ab der Schreibmarke; nach Stopp steht sie am Anfang des zuletzt gesprochenen Satzes
- Neu: Text und Leseposition werden beim Beenden gemerkt, damit es nach einem Neustart weitergeht (abschaltbar)
- Neu: Speichern als MP3 (über den MP3-Encoder von Windows), WAV bleibt wählbar
- Neu: Proxy fürs Firmennetz: wpad.dat und Anmeldung mit dem Windows-Konto, wahlweise eigene Proxy-Adresse
- Behoben: Nach einem Neustart des Vorlesens konnten Meldungen des abgebrochenen Durchgangs das neue Vorlesen vorzeitig beenden

## 0.2.0 – 2026-10-20

- Online-Stimmen werden nicht mehr angeboten (unzuverlässig, Text ginge an fremde Dienste)
- Neu: englische Oberfläche; die Sprache folgt Windows und lässt sich in den Einstellungen umstellen
- Neu: Hinweis auf neue Versionen (einmal täglich über GitHub, in den Einstellungen abschaltbar)
- WAV-Export läuft im Hintergrund; das Fenster bleibt bedienbar
- Wird Text aus einem anderen Programm ins Fenster übernommen, holt Strg+Z den vorherigen Inhalt zurück
- Vorlagen für Fehlermeldungen und Wünsche auf GitHub
- Versionshinweise auf GitHub entstehen automatisch aus diesem Änderungsprotokoll

## 0.1.0 – 2026-10-13

Erste öffentliche Version.

- Markierten Text aus beliebigen Programmen per Tastenkombination vorlesen (Standard: Strg+Alt+V)
- Vorleser-Menü an der Mausposition per Strg+Rechtsklick oder Strg+Alt+M
- Pause, Fortsetzen, Stopp; Zwischenablage vorlesen
- Fenster mit Textfeld, Stimmenauswahl, Hörprobe und Geschwindigkeit
- Mitlesen: Das gesprochene Wort wird im Fenster markiert
- Fenster auf Wunsch immer im Vordergrund
- Alle installierten Windows-Stimmen (SAPI 5 und OneCore), nach Sprache gruppiert
- Textbereinigung für PDF-Text: Zeilenumbrüche, Silbentrennung, Links
- Text als WAV-Datei speichern
- Einstellungsfenster für Tastenkombinationen, Maus-Auslöser und Lautstärke
- Autostart mit Windows, Symbol im Infobereich
- Installer ohne Administratorrechte und portable ZIP-Variante
