<p align="center"><img src="assets/icon-128.png" alt="RustyVert-Logo" width="128"></p>

<h1 align="center">RustyVert</h1>

<p align="center">Converter, Foto- und Video-Viewer und Hintergrund-Entferner für Windows 11, komplett in Rust.</p>

## Was es kann

- **Konvertieren:** Bilder, Videos und Audio, auch gemischt (MP4 → MP3, Video → GIF, PNG → DDS mit Mipmaps), viele Dateien auf einmal
- **Viewer:** Fotos ansehen und bezeichnen, Videos abspielen und schneiden
- **Hintergrund entfernen:** läuft komplett auf deinem PC, ohne Internet
- **Windows:** Rechtsklick-Menü, Dunkel/Hell, Mica und Acrylic, Deutsch und Englisch
- **Grafikkarte:** Videos auf Wunsch mit NVENC, Quick Sync oder AMF

## Installieren

`RustyVert-Setup.exe` unter **Releases** herunterladen und starten, Adminrechte sind nicht nötig.
Die Datei ist nicht signiert: Meldet sich Windows, auf **Weitere Informationen → Trotzdem ausführen** klicken.

## Bilder

![Konverter](docs/screenshots/konvertieren.png)
![Viewer](docs/screenshots/viewer.png)
![Einstellungen](docs/screenshots/einstellungen.png)
![Hilfe](docs/screenshots/hilfe.png)
## Bauen

Benötigt Rust (stable, MSVC), die Visual Studio Build Tools mit "Desktopentwicklung mit C++" und FFmpeg
(BtbN-Build `win64-gpl-shared`): `ffmpeg.exe`, `ffprobe.exe` und die DLLs nach `third_party\ffmpeg\`.
Der Build kopiert sie nach `target\<profil>\ffmpeg\`; dieser Ordner muss neben der Exe bleiben.

Für "Hintergrund entfernen" nach `third_party\ai\` (wird ebenso nach `ai\` neben die Exe kopiert):
- `onnxruntime.dll` aus dem NuGet-Paket `Microsoft.ML.OnnxRuntime.DirectML` 1.24.4 (MIT); DirectML bringt Windows mit
- `birefnet-general-lite.onnx`: im Release `v0.0.0` von `danielgatis/rembg` die Datei
  `BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx`, umbenannt (BiRefNet, MIT)

```powershell
cargo test --workspace
```

```powershell
cargo build --release
```

FFmpeg in diesem Build steht unter der GPL; wer RustyVert weitergibt, muss deren Bedingungen einhalten.

## Benutzen

| Aufruf | Wirkung |
|---|---|
| `rustyvert.exe` | Konverter |
| `rustyvert.exe datei` / `open datei` | Viewer-Fenster |
| `rustyvert.exe add datei…` | Konverter mit diesen Dateien |
| `rustyvert.exe convert --to mp3 datei…` | ohne Fenster konvertieren |
| `rustyvert.exe removebg [--webp] bild…` | Hintergrund entfernen, speichert "name (freigestellt).png" |
| `rustyvert.exe register` / `unregister` | Kontextmenü und "Öffnen mit" (HKCU, ohne Admin) |

Als Standard-App: Rechtsklick auf eine Datei > Öffnen mit > Andere App auswählen > RustyVert > Immer.
Die Exe danach nicht verschieben, sonst neu eintragen.

**Viewer-Tasten:** `←/→` Datei, `Entf` Papierkorb, `I` Info, `F11` Vollbild.
Foto: Mausrad Zoom, `0` anpassen, `R` drehen, `Strg+Z` rückgängig, `Strg+S` Kopie speichern.
Video: `Leertaste` Pause, `,` `.` Einzelbild.
**Konverter:** `Strg+O` öffnen, `Strg+Enter` konvertieren.

## Aufbau

| Crate | Inhalt |
|---|---|
| `core` | Formate, Konvertierung (Bilder in Rust, Video/Audio über FFmpeg), Einstellungen |
| `bgremove` | Freistellen mit BiRefNet über ONNX Runtime (DirectML, sonst CPU) |
| `viewer` | Viewer-Fenster, Player, Zeichnen, gemeinsames Design |
| `cli` | Kommandozeile, Benachrichtigungen, Registry |
| `app` | Konverter-Fenster, erzeugt `rustyvert.exe` |
| `shell-ext` | `IExplorerCommand` für das Win11-Menü |

**GUI-Framework:** `egui` (eframe): Zoomen, Zeichnen und Video-Bilder sind damit einfach.

## Einschränkungen

- RAW und JPEG XR werden über die Windows-Codecs gelesen, HEIC und AVIF notfalls über das mitgelieferte FFmpeg. HEIC kann nicht geschrieben werden.
- Animierte WebP werden beim Konvertieren nur mit dem ersten Bild übernommen; GIF lässt sich zu MP4/WebM wandeln.
- Zeichnungen und Schnitte werden immer als neue Datei gespeichert, das Original bleibt. Die bearbeitete
  Bildkopie enthält keine EXIF-Daten.
- Der Schnitt kodiert neu (bildgenau), dauert also bei langen Videos.
- Freistellen über das klassische Kontextmenü startet je Datei einen Prozess, der das Modell neu lädt; bei vielen
  Bildern ist die Seite im Programm schneller.
- Vorhandene Dateien werden nie überschrieben, sondern nummeriert.
