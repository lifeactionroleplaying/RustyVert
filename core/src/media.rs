//! Video und Audio über die mitgelieferte ffmpeg.exe.

use crate::{Error, Options, Result, Target};
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Neben der Exe, im Unterordner `ffmpeg`, sonst aus dem PATH.
fn tool(name: &str) -> PathBuf {
    let file = format!("{name}.exe");
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.push(dir.join("ffmpeg"));
        dirs.push(dir);
    }
    #[cfg(any(test, debug_assertions))]
    dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../third_party/ffmpeg"));
    dirs.into_iter().map(|d| d.join(&file)).find(|p| p.is_file()).unwrap_or_else(|| file.into())
}

/// Befehl ohne Konsolenfenster; nur lokale Dateien und Pipes als Ein-/Ausgabe.
pub fn command(name: &str) -> Command {
    let mut c = Command::new(tool(name));
    c.creation_flags(0x0800_0000).stdin(Stdio::null());
    c.args(["-hide_banner", "-v", "error"]);
    c
}

/// Eingabedatei anhängen. Die Whitelist verhindert, dass Wiedergabelisten ins Netz greifen.
pub fn input(c: &mut Command, path: &Path) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    c.args(["-protocol_whitelist", "file,pipe"]).arg("-i").arg(path);
}

fn missing(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        Error::Ffmpeg("ffmpeg.exe nicht gefunden".into())
    } else {
        e.into()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Info {
    /// Sekunden, 0 wenn unbekannt.
    pub duration: f64,
    /// Größe wie angezeigt (Drehung berücksichtigt); 0 ohne Videospur.
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
}

pub fn probe(path: &Path) -> Result<Info> {
    let mut c = command("ffprobe");
    c.args(["-show_entries", "format=duration:stream=codec_type,codec_name,width,height,avg_frame_rate:stream_side_data=rotation:stream_disposition=attached_pic"]);
    c.args(["-of", "default=noprint_wrappers=1"]);
    input(&mut c, path);
    let out = c.output().map_err(missing)?;
    if !out.status.success() {
        return Err(Error::Ffmpeg(last_line(&out.stderr)));
    }
    Ok(parse_probe(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_probe(text: &str) -> Info {
    #[derive(Default)]
    struct Stream {
        kind: String,
        codec: String,
        width: u32,
        height: u32,
        fps: f64,
        rotation: i32,
        cover: bool,
    }
    let mut streams: Vec<Stream> = Vec::new();
    let mut info = Info::default();
    // Jeder Stream beginnt mit codec_name.
    for (key, value) in text.lines().filter_map(|l| l.trim().split_once('=')) {
        if key == "codec_name" {
            streams.push(Stream { codec: value.to_string(), ..Default::default() });
            continue;
        }
        if key == "duration" {
            info.duration = value.parse().unwrap_or(0.0);
            continue;
        }
        let Some(s) = streams.last_mut() else { continue };
        match key {
            "codec_type" => s.kind = value.to_string(),
            "width" => s.width = value.parse().unwrap_or(0),
            "height" => s.height = value.parse().unwrap_or(0),
            "avg_frame_rate" => {
                let (n, d) = value.split_once('/').unwrap_or((value, "1"));
                let (n, d): (f64, f64) = (n.parse().unwrap_or(0.0), d.parse().unwrap_or(0.0));
                s.fps = if d > 0.0 { n / d } else { 0.0 };
            }
            "rotation" => s.rotation = value.parse::<f64>().unwrap_or(0.0) as i32,
            "DISPOSITION:attached_pic" => s.cover = value == "1",
            _ => {}
        }
    }
    for s in streams {
        match s.kind.as_str() {
            // Cover-Bilder in MP3 sind kein Video.
            "video" if !s.cover && info.video_codec.is_none() => {
                (info.width, info.height) = if s.rotation % 180 != 0 { (s.height, s.width) } else { (s.width, s.height) };
                info.fps = s.fps;
                info.video_codec = Some(s.codec);
            }
            "audio" if info.audio_codec.is_none() => info.audio_codec = Some(s.codec),
            _ => {}
        }
    }
    info
}

fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ffmpeg-Fehler").to_string()
}

/// ffmpeg ausführen; `progress` bekommt 0.0–1.0, `cancel` beendet den Prozess.
fn run(mut c: Command, duration: f64, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<()> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(missing)?;
    let stderr = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    if let Some(out) = child.stdout.take() {
        // `-progress` liefert etwa zweimal pro Sekunde einen Block.
        for line in BufReader::new(out).lines().map_while(std::io::Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Cancelled);
            }
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
                if duration > 0.0 {
                    progress((us / 1e6 / duration).clamp(0.0, 1.0) as f32);
                }
            }
        }
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(Error::Ffmpeg(last_line(&errors)))
    }
}

/// Video-Encoder auf der Grafikkarte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gpu {
    Nvidia,
    Intel,
    Amd,
}

impl Gpu {
    pub fn name(self) -> &'static str {
        match self {
            Gpu::Nvidia => "NVIDIA NVENC",
            Gpu::Intel => "Intel Quick Sync",
            Gpu::Amd => "AMD AMF",
        }
    }

    fn encoder(self, h265: bool) -> &'static str {
        match (self, h265) {
            (Gpu::Nvidia, false) => "h264_nvenc",
            (Gpu::Nvidia, true) => "hevc_nvenc",
            (Gpu::Intel, false) => "h264_qsv",
            (Gpu::Intel, true) => "hevc_qsv",
            (Gpu::Amd, false) => "h264_amf",
            (Gpu::Amd, true) => "hevc_amf",
        }
    }

    /// Encoder und Qualität; `crf` hat bei allen ungefähr dieselbe Skala.
    fn args(self, h265: bool, crf: &str) -> Vec<&str> {
        let mut a = vec!["-c:v", self.encoder(h265)];
        match self {
            Gpu::Nvidia => a.extend(["-preset", "p5", "-rc", "vbr", "-cq", crf, "-b:v", "0", "-pix_fmt", "yuv420p"]),
            Gpu::Intel => a.extend(["-preset", "medium", "-global_quality", crf, "-pix_fmt", "nv12"]),
            Gpu::Amd => a.extend(["-quality", "quality", "-rc", "cqp", "-qp_i", crf, "-qp_p", crf, "-pix_fmt", "yuv420p"]),
        }
        a
    }
}

static GPU: OnceLock<Option<Gpu>> = OnceLock::new();

/// Welche Grafikkarte kann encodieren? Probiert es einmal mit ein paar Bildern aus (dauert kurz).
pub fn detect_gpu() -> Option<Gpu> {
    *GPU.get_or_init(|| {
        [Gpu::Nvidia, Gpu::Intel, Gpu::Amd].into_iter().find(|gpu| {
            let mut c = command("ffmpeg");
            c.args(["-f", "lavfi", "-i", "color=size=640x360:rate=30", "-frames:v", "5"]);
            c.args(gpu.args(false, "23")).args(["-f", "null", "-"]);
            c.stdout(Stdio::null()).stderr(Stdio::null());
            c.status().is_ok_and(|s| s.success())
        })
    })
}

/// Ergebnis der Erkennung, ohne zu warten: `None` = läuft noch.
pub fn detected_gpu() -> Option<Option<Gpu>> {
    GPU.get().copied()
}

/// Ausgabeoptionen für ein Ziel.
fn output_args(target: Target, o: &Options, gpu: Option<Gpu>) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    let crf = o.crf.to_string();
    let abr = format!("{}k", o.audio_kbps);
    // H.264 und VP9 brauchen gerade Kantenlängen.
    let scale = match o.max_height {
        Some(h) => format!("scale=-2:'trunc(min({h},ih)/2)*2'"),
        None => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string(),
    };
    let filter = match o.fps {
        Some(fps) => format!("{scale},fps={fps}"),
        None => scale,
    };
    match target {
        Target::Mp4 | Target::Mkv | Target::Mov => {
            match gpu {
                Some(gpu) => add(&gpu.args(o.h265, &crf)),
                None => add(&["-c:v", if o.h265 { "libx265" } else { "libx264" }, "-crf", &crf, "-preset", "medium", "-pix_fmt", "yuv420p"]),
            }
            add(&["-vf", &filter, "-c:a", "aac", "-b:a", &abr]);
            if o.h265 && target != Target::Mkv {
                add(&["-tag:v", "hvc1"]);
            }
            if target != Target::Mkv {
                add(&["-movflags", "+faststart"]);
            }
        }
        Target::Webm => {
            // Bei reinen Audiodateien ignoriert ffmpeg die Video-Optionen.
            add(&["-c:v", "libvpx-vp9", "-crf", &crf, "-b:v", "0", "-row-mt", "1", "-cpu-used", "2"]);
            add(&["-pix_fmt", "yuv420p", "-vf", &filter, "-c:a", "libopus", "-b:a", &abr]);
        }
        Target::Avi => add(&["-c:v", "mpeg4", "-q:v", "4", "-vf", &filter, "-c:a", "libmp3lame", "-b:a", &abr]),
        Target::Wmv => add(&["-c:v", "wmv2", "-q:v", "4", "-vf", &filter, "-c:a", "wmav2", "-b:a", &abr]),
        Target::Gif => {
            let width = o.max_height.map_or("min(640,iw)".to_string(), |h| format!("-2:'min({h},ih)'"));
            let size = if o.max_height.is_some() { width } else { format!("'{width}':-2") };
            let fps = o.fps.unwrap_or(15);
            let graph = format!("fps={fps},scale={size}:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse");
            add(&["-vf", &graph, "-an", "-loop", "0"]);
        }
        Target::Mp3 => add(&["-vn", "-c:a", "libmp3lame", "-b:a", &abr]),
        Target::Wav => add(&["-vn", "-c:a", "pcm_s16le"]),
        Target::Aiff => add(&["-vn", "-c:a", "pcm_s16be"]),
        Target::Flac => add(&["-vn", "-c:a", "flac"]),
        Target::Ogg => add(&["-vn", "-c:a", "libvorbis", "-b:a", &abr]),
        Target::Aac | Target::M4a => add(&["-vn", "-c:a", "aac", "-b:a", &abr]),
        Target::Opus => add(&["-vn", "-c:a", "libopus", "-b:a", &abr]),
        Target::Wma => add(&["-vn", "-c:a", "wmav2", "-b:a", &abr]),
        _ => {}
    }
    // Opus kennt nur 48 kHz und Teiler davon.
    if let Some(rate) = o.sample_rate.filter(|_| !matches!(target, Target::Opus | Target::Webm | Target::Gif)) {
        add(&["-ar", &rate.to_string()]);
    }
    add(&["-map_metadata", if o.keep_metadata { "0" } else { "-1" }]);
    a
}

/// `out` muss bereits reserviert sein; bei Fehler wird die Datei gelöscht.
fn write_into(out: &Path, c: Command, duration: f64, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<()> {
    let result = run(c, duration, cancel, progress);
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

pub(crate) fn convert(
    input_path: &Path,
    target: Target,
    opts: &Options,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<PathBuf> {
    let info = probe(input_path)?;
    let stem = input_path.file_stem().unwrap_or_default().to_string_lossy();
    let encode = |gpu: Option<Gpu>| -> Result<PathBuf> {
        let out = crate::reserve(dir, &stem, target.ext())?;
        let mut c = command("ffmpeg");
        c.args(["-y", "-nostats", "-progress", "pipe:1"]);
        input(&mut c, input_path);
        c.args(output_args(target, opts, gpu)).arg(&out);
        write_into(&out, c, info.duration, cancel, progress)?;
        Ok(out)
    };
    let wants_gpu = opts.hardware && info.video_codec.is_some() && matches!(target, Target::Mp4 | Target::Mkv | Target::Mov);
    if let Some(gpu) = wants_gpu.then(detect_gpu).flatten() {
        match encode(Some(gpu)) {
            Err(Error::Ffmpeg(e)) => tracing::warn!(%e, "Grafikkarte abgelehnt, rechne auf dem Prozessor"),
            result => return result,
        }
    }
    encode(None)
}

/// Ausschnitt `start..end` (Sekunden) bildgenau als neue Datei im selben Ordner speichern.
pub fn trim(path: &Path, start: f64, end: f64, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf> {
    if !(end > start && start >= 0.0) {
        return Err(Error::Ffmpeg("leerer Ausschnitt".into()));
    }
    let ext = crate::ext_of(path);
    // Behält das Format; was sich nicht schreiben lässt, wird zu MP4 bzw. M4A.
    let target = Target::parse(&ext).filter(|t| t.is_media()).unwrap_or(match crate::kind_of(path) {
        Some(crate::Kind::Audio) => Target::M4a,
        _ => Target::Mp4,
    });
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = format!("{} (Schnitt)", path.file_stem().unwrap_or_default().to_string_lossy());
    let out = crate::reserve(dir, &stem, target.ext())?;
    let mut c = command("ffmpeg");
    c.args(["-y", "-nostats", "-progress", "pipe:1"]);
    c.args(["-ss", &format!("{start:.3}"), "-t", &format!("{:.3}", end - start)]);
    input(&mut c, path);
    let opts = Options { crf: 18, audio_kbps: 192, ..Default::default() };
    if target != Target::Gif {
        c.args(output_args(target, &opts, None));
    }
    c.arg(&out);
    write_into(&out, c, end - start, cancel, progress)?;
    Ok(out)
}

/// Ein Einzelbild bei `at` Sekunden, höchstens `height` Pixel hoch.
pub fn frame(path: &Path, at: f64, height: u32) -> Result<image::RgbaImage> {
    let mut c = command("ffmpeg");
    if at > 0.0 {
        c.args(["-ss", &format!("{at:.3}")]);
    }
    input(&mut c, path);
    c.args(["-an", "-frames:v", "1", "-vf", &format!("scale=-2:'min({height},ih)'")]);
    c.args(["-f", "image2pipe", "-c:v", "png", "pipe:1"]);
    let out = c.output().map_err(missing)?;
    if out.stdout.is_empty() {
        return Err(Error::Ffmpeg(last_line(&out.stderr)));
    }
    Ok(image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)?.into_rgba8())
}

/// Bildformate, die `image` nicht kennt (PSD, JPEG 2000, PCX, …).
pub(crate) fn load_image(path: &Path) -> Result<image::DynamicImage> {
    let mut c = command("ffmpeg");
    input(&mut c, path);
    c.args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "pipe:1"]);
    let out = c.output().map_err(missing)?;
    if out.stdout.is_empty() {
        return Err(Error::Ffmpeg(last_line(&out.stderr)));
    }
    Ok(image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rotated_video_with_cover_free_audio() {
        let i = parse_probe(
            "codec_name=h264\ncodec_type=video\nwidth=1920\nheight=1080\navg_frame_rate=30000/1001\nrotation=-90\n\
             codec_name=aac\ncodec_type=audio\navg_frame_rate=0/0\nduration=2.500000\n",
        );
        assert_eq!((i.width, i.height, i.duration), (1080, 1920, 2.5));
        assert!((i.fps - 29.97).abs() < 0.01);
        assert_eq!(i.audio_codec.as_deref(), Some("aac"));
        let cover = parse_probe("codec_name=mp3\ncodec_type=audio\ncodec_name=png\ncodec_type=video\nDISPOSITION:attached_pic=1\n");
        assert!(cover.video_codec.is_none());
    }

    #[test]
    fn converts_and_trims_real_media() {
        let dir = std::env::temp_dir().join(format!("rustyvert-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("Clip ä.mkv");
        let mut c = command("ffmpeg");
        c.args(["-f", "lavfi", "-i", "testsrc=size=321x241:rate=25:duration=2", "-f", "lavfi", "-i", "sine=duration=2"]);
        c.args(["-c:v", "mpeg4", "-c:a", "aac"]).arg(&clip);
        assert!(c.status().expect("ffmpeg fehlt: third_party/ffmpeg").success());

        let never = AtomicBool::new(false);
        let opts = Options::default();
        for t in crate::targets_for(&clip) {
            let out = convert(&clip, t, &opts, &dir, &never, &|_| {}).unwrap_or_else(|e| panic!("{t:?}: {e}"));
            assert!(std::fs::metadata(&out).unwrap().len() > 0, "{t:?}");
        }
        let cut = trim(&clip, 0.5, 1.5, &never, &|_| {}).unwrap();
        assert!((probe(&cut).unwrap().duration - 1.0).abs() < 0.2);
        assert_eq!(cut.file_name().unwrap(), "Clip ä (Schnitt).mkv");

        // Mit Grafikkarte, falls der PC eine passende hat; sonst rechnet der Prozessor.
        for h265 in [false, true] {
            let opts = Options { hardware: true, h265, ..Default::default() };
            let out = convert(&clip, Target::Mp4, &opts, &dir, &never, &|_| {}).unwrap();
            let codec = probe(&out).unwrap().video_codec;
            assert_eq!(codec.as_deref(), Some(if h265 { "hevc" } else { "h264" }));
        }
        eprintln!("Grafikkarte: {:?}", detect_gpu());

        // Audio: alle Ziele, auch mit fester Samplerate.
        let wav = dir.join("ton.wav");
        let mut c = command("ffmpeg");
        c.args(["-f", "lavfi", "-i", "sine=duration=1"]).arg(&wav);
        assert!(c.status().unwrap().success());
        let opts = Options { sample_rate: Some(44100), ..Default::default() };
        for t in crate::targets_for(&wav) {
            convert(&wav, t, &opts, &dir, &never, &|_| {}).unwrap_or_else(|e| panic!("{t:?}: {e}"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
