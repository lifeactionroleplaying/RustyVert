<p align="center"><img src="assets/icon-128.png" alt="RustyVert logo" width="128"></p>

<h1 align="center">RustyVert</h1>

<p align="center">Converter, photo and video viewer and background remover for Windows 11, written entirely in Rust.</p>

## Features

- **Convert:** images, video and audio, including across types (MP4 → MP3, video → GIF, PNG → DDS with mipmaps), many files at once
- **Viewer:** view and draw on photos, play and trim videos
- **Remove background:** runs entirely on your PC, no internet needed
- **Windows:** right-click menu, dark/light, Mica and Acrylic
- **Languages:** German and English, switch under **Settings → Appearance → Language**
- **Graphics card:** optional video encoding with NVENC, Quick Sync or AMF

## Installation

Download `RustyVert-Setup.exe` from **Releases** and run it. In the setup you choose German or English, the destination folder, and whether you want a desktop icon, a Start menu entry and the right-click menu. Uninstall it under Windows Settings → Apps. No administrator rights needed.
The file is not signed: if Windows warns you, click **More info → Run anyway**.

## Screenshots

![Converter](docs/screenshots/konvertieren.png)
![Viewer](docs/screenshots/viewer.png)
![Settings](docs/screenshots/einstellungen.png)
![Help](docs/screenshots/hilfe.png)

## Building

Requires Rust (stable, MSVC), the Visual Studio Build Tools with "Desktop development with C++" and FFmpeg
(BtbN build `win64-gpl-shared`): put `ffmpeg.exe`, `ffprobe.exe` and the DLLs into `third_party\ffmpeg\`.
The build copies them to `target\<profile>\ffmpeg\`; that folder has to stay next to the exe.

For background removal, put these into `third_party\ai\` (copied to `ai\` next to the exe in the same way):
- `onnxruntime.dll` from the NuGet package `Microsoft.ML.OnnxRuntime.DirectML` 1.24.4 (MIT); Windows ships DirectML
- `birefnet-general-lite.onnx`: the file `BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx` from release `v0.0.0`
  of `danielgatis/rembg`, renamed (BiRefNet, MIT)

```powershell
cargo test --workspace
```

```powershell
cargo build --release
```

The FFmpeg used here is GPL-licensed; if you redistribute RustyVert, you have to meet its terms.

## Usage

| Command | Effect |
|---|---|
| `rustyvert.exe` | Converter |
| `rustyvert.exe file` / `open file` | Viewer window |
| `rustyvert.exe add file…` | Converter with these files |
| `rustyvert.exe convert --to mp3 file…` | Convert without a window |
| `rustyvert.exe removebg [--webp] image…` | Remove the background, saves "name (freigestellt).png" |
| `rustyvert.exe register` / `unregister` | Context menu and "Open with" (HKCU, no admin) |

To make it the default app: right-click a file → Open with → Choose another app → RustyVert → Always.
Do not move the exe afterwards, or register it again.

**Viewer keys:** `←/→` previous/next file, `Del` recycle bin, `I` info, `F11` full screen.
Photo: mouse wheel zoom, `0` fit, `R` rotate, `Ctrl+Z` undo, `Ctrl+S` save a copy.
Video: `Space` pause, `,` `.` step one frame.
**Converter:** `Ctrl+O` open, `Ctrl+Enter` convert.

## Layout

| Crate | Contents |
|---|---|
| `core` | Formats, conversion (images in Rust, video/audio via FFmpeg), settings |
| `bgremove` | Background removal with BiRefNet on ONNX Runtime (DirectML, otherwise CPU) |
| `viewer` | Viewer window, player, drawing, shared look |
| `cli` | Command line, notifications, registry |
| `app` | Converter window, builds `rustyvert.exe` |
| `shell-ext` | `IExplorerCommand` for the Windows 11 menu |
| `installer` | Setup and uninstaller program |

**GUI framework:** `egui` (eframe), which keeps zooming, drawing and video frames simple.

## Limitations

- RAW and JPEG XR are read with the Windows codecs; HEIC and AVIF fall back to the bundled FFmpeg. HEIC cannot be written.
- Animated WebP keeps only the first frame when converted; GIF can be turned into MP4/WebM.
- Drawings and trims are always saved as a new file, the original stays. The edited image copy has no EXIF data.
- Trimming re-encodes (frame-accurate), so it takes a while for long videos.
- Removing backgrounds from the classic context menu starts one process per file, which reloads the model each time;
  for many images the page inside the app is faster.
- Existing files are never overwritten; new files are numbered.
