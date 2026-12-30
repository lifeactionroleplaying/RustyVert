//! Formate, Zielauswahl, Bild-Konvertierung und Einstellungen.

pub mod media;
mod settings;
mod wic;

pub use settings::{Effect, Language, Settings, Theme};

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use img_parts::{ImageEXIF, ImageICC};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Image(#[from] image::ImageError),
    #[error("DDS: {0}")]
    Dds(String),
    #[error("SVG: {0}")]
    Svg(String),
    #[error("Windows-Codec: {0} (RAW braucht die passende Windows-Erweiterung aus dem Store)")]
    Wic(#[from] windows::core::Error),
    #[error("Nicht unterstütztes Format")]
    Unsupported,
    #[error("FFmpeg: {0}")]
    Ffmpeg(String),
    #[error("KI: {0}")]
    Ai(String),
    #[error("Abgebrochen")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

const WIC_EXTS: &[&str] = &["heic", "heif", "avif", "avifs", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "pef", "srw", "nrw", "jxr", "wdp"];
/// Liest ffmpeg.
const FFMPEG_IMAGE_EXTS: &[&str] = &["psd", "jp2", "j2k", "pcx", "dpx", "sgi", "xbm", "xpm"];

const IMAGE_EXTS: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jpe", "jfif", "webp", "bmp", "gif", "tif", "tiff", "ico", "tga", "dds", "svg", "jxl",
    "qoi", "hdr", "exr", "ff", "pnm", "ppm", "pgm", "pbm", "heic", "heif", "avif", "avifs", "cr2", "cr3", "nef", "arw",
    "dng", "orf", "rw2", "raf", "pef", "srw", "nrw", "jxr", "wdp", "psd", "jp2", "j2k", "pcx", "dpx", "sgi", "xbm", "xpm",
];
const VIDEO_EXTS: &[&str] = &[
    "mp4", "webm", "mkv", "mov", "avi", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "ogv", "vob",
];
const AUDIO_EXTS: &[&str] = &[
    "mp3", "wav", "flac", "ogg", "oga", "aac", "m4a", "opus", "wma", "aiff", "aif", "ac3", "amr", "mka", "ape", "wv",
];

/// Alle lesbaren Endungen (klein geschrieben).
pub fn input_exts() -> impl Iterator<Item = &'static str> {
    IMAGE_EXTS.iter().chain(VIDEO_EXTS).chain(AUDIO_EXTS).copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Audio,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let ext = ext_of(path);
    let ext = ext.as_str();
    if IMAGE_EXTS.contains(&ext) {
        Some(Kind::Image)
    } else if VIDEO_EXTS.contains(&ext) {
        Some(Kind::Video)
    } else if AUDIO_EXTS.contains(&ext) {
        Some(Kind::Audio)
    } else {
        None
    }
}

macro_rules! targets {
    ($($name:ident => $ext:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Target { $($name),* }

        impl Target {
            pub const ALL: &'static [Target] = &[$(Self::$name),*];

            pub fn ext(self) -> &'static str {
                match self { $(Self::$name => $ext),* }
            }
        }
    };
}

targets! {
    Png => "png", Jpg => "jpg", Webp => "webp", Avif => "avif", Dds => "dds", Bmp => "bmp", Tiff => "tiff",
    Ico => "ico", Tga => "tga", Qoi => "qoi",
    Mp4 => "mp4", Webm => "webm", Mkv => "mkv", Mov => "mov", Avi => "avi", Wmv => "wmv", Gif => "gif",
    Mp3 => "mp3", Wav => "wav", M4a => "m4a", Flac => "flac", Ogg => "ogg", Aac => "aac", Opus => "opus",
    Wma => "wma", Aiff => "aiff",
}

use Target as T;
const IMAGE_TARGETS: &[T] = &[T::Png, T::Jpg, T::Webp, T::Avif, T::Dds, T::Gif, T::Bmp, T::Tiff, T::Ico, T::Tga, T::Qoi];
const VIDEO_TARGETS: &[T] = &[
    T::Mp4, T::Webm, T::Mkv, T::Mov, T::Avi, T::Gif, T::Wmv, T::Mp3, T::Wav, T::M4a, T::Flac, T::Ogg, T::Aac, T::Opus,
];
const AUDIO_TARGETS: &[T] =
    &[T::Mp3, T::Wav, T::M4a, T::Flac, T::Ogg, T::Aac, T::Opus, T::Webm, T::Wma, T::Aiff];

impl Target {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        let s = normalize_ext(&s);
        Self::ALL.iter().copied().find(|t| t.ext() == s)
    }

    /// Wird von ffmpeg geschrieben (außer GIF aus einem Standbild).
    fn is_media(self) -> bool {
        VIDEO_TARGETS.contains(&self) || AUDIO_TARGETS.contains(&self)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdsFormat {
    Bc1,
    Bc3,
    Bc7,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// 1–100, für JPG, WebP und AVIF. WebP mit 100 ist verlustfrei.
    pub quality: u8,
    /// Längste Kante in Pixeln; größere Bilder werden verkleinert.
    pub max_size: Option<u32>,
    pub keep_metadata: bool,
    pub dds: DdsFormat,
    pub mipmaps: bool,
    /// Video-Qualität: kleiner ist besser.
    pub crf: u8,
    pub h265: bool,
    /// H.264/H.265 auf der Grafikkarte, falls möglich.
    pub hardware: bool,
    pub max_height: Option<u32>,
    pub fps: Option<u32>,
    pub audio_kbps: u32,
    pub sample_rate: Option<u32>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            quality: 90,
            max_size: None,
            keep_metadata: true,
            dds: DdsFormat::Bc7,
            mipmaps: true,
            crf: 23,
            h265: false,
            hardware: false,
            max_height: None,
            fps: None,
            audio_kbps: 192,
            sample_rate: None,
        }
    }
}

pub fn ext_of(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn normalize_ext(ext: &str) -> &str {
    match ext {
        "jpeg" | "jpe" | "jfif" => "jpg",
        "tif" => "tiff",
        "oga" => "ogg",
        "aif" => "aiff",
        other => other,
    }
}

pub fn is_supported(path: &Path) -> bool {
    kind_of(path).is_some()
}

/// Sinnvolle Ziele für eine Eingabedatei; leer, wenn nicht lesbar.
pub fn targets_for(path: &Path) -> Vec<Target> {
    let ext = ext_of(path);
    let ext = normalize_ext(&ext);
    let list: &[Target] = match kind_of(path) {
        // Animiertes GIF lässt sich auch in ein Video wandeln.
        Some(Kind::Image) if ext == "gif" => {
            &[T::Mp4, T::Webm, T::Png, T::Jpg, T::Webp, T::Avif, T::Dds, T::Bmp, T::Tiff, T::Ico, T::Tga, T::Qoi]
        }
        Some(Kind::Image) => IMAGE_TARGETS,
        Some(Kind::Video) => VIDEO_TARGETS,
        Some(Kind::Audio) => AUDIO_TARGETS,
        None => &[],
    };
    list.iter().copied().filter(|t| t.ext() != ext).collect()
}

/// Kurzliste fürs Kontextmenü: Windows zeigt höchstens 16 Untereinträge.
pub fn menu_targets(path: &Path) -> Vec<Target> {
    let mut targets = targets_for(path);
    targets.truncate(if kind_of(path) == Some(Kind::Video) { 10 } else { 12 });
    targets
}
/// Dateien und (rekursiv) Ordner zu einer Liste lesbarer Dateien auflösen. Verknüpfungen in Ordnern werden übersprungen.
pub fn collect_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path(), out),
                Ok(t) if t.is_file() && is_supported(&e.path()) => out.push(e.path()),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut out);
        } else if is_supported(p) {
            out.push(p.clone());
        }
    }
    out
}

/// Bild laden, EXIF-Drehung ist angewendet.
pub fn load(path: &Path) -> Result<DynamicImage> {
    Ok(load_with_metadata(path)?.0)
}

struct Metadata {
    exif: Option<Vec<u8>>,
    icc: Option<Vec<u8>>,
}

fn load_with_metadata(path: &Path) -> Result<(DynamicImage, Metadata)> {
    let none = Metadata { exif: None, icc: None };
    let ext = ext_of(path);
    match ext.as_str() {
        "svg" => Ok((load_svg(path)?, none)),
        "dds" => Ok((DynamicImage::ImageRgba8(load_dds(path, 0)?.0), none)),
        "jxl" => {
            let file = std::io::BufReader::new(std::fs::File::open(path)?);
            decode(jxl_oxide::integration::JxlDecoder::new(file)?)
        }
        // Ohne die Store-Erweiterung liest das mitgelieferte FFmpeg HEIC und AVIF.
        "heic" | "heif" | "avif" | "avifs" => Ok((wic::load(path).or_else(|e| media::load_image(path).map_err(|_| e))?, none)),
        e if WIC_EXTS.contains(&e) => Ok((wic::load(path)?, none)),
        e if FFMPEG_IMAGE_EXTS.contains(&e) => Ok((media::load_image(path)?, none)),
        _ => {
            // Endung zuerst (TGA hat keine Magic Bytes), Inhalt hat Vorrang.
            let reader = ImageReader::open(path)?.with_guessed_format()?;
            decode(reader.into_decoder()?)
        }
    }
}

fn decode(mut dec: impl ImageDecoder) -> Result<(DynamicImage, Metadata)> {
    let orientation = dec.orientation()?;
    let icc = dec.icc_profile()?;
    let mut exif = dec.exif_metadata()?;
    if let Some(chunk) = exif.as_mut() {
        // Die Drehung steckt danach in den Pixeln.
        let _ = image::metadata::Orientation::remove_from_exif_chunk(chunk);
    }
    let mut img = DynamicImage::from_decoder(dec)?;
    img.apply_orientation(orientation);
    Ok((img, Metadata { exif, icc }))
}

/// Eine Mip-Stufe einer DDS-Datei und die Anzahl der Stufen.
pub fn load_dds(path: &Path, mip: u32) -> Result<(RgbaImage, u32)> {
    let dds = ddsfile::Dds::read(std::io::BufReader::new(std::fs::File::open(path)?))
        .map_err(|e| Error::Dds(e.to_string()))?;
    let mips = dds.get_num_mipmap_levels().max(1);
    let img = image_dds::image_from_dds(&dds, mip.min(mips - 1)).map_err(|e| Error::Dds(e.to_string()))?;
    Ok((img, mips))
}

fn load_svg(path: &Path) -> Result<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options { resources_dir: path.parent().map(Path::to_path_buf), ..Default::default() };
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_data(&std::fs::read(path)?, &opt).map_err(|e| Error::Svg(e.to_string()))?;
    let size = tree.size().to_int_size();
    // Obergrenze gegen SVGs mit absurden Abmessungen (Speicher).
    let scale = (8192.0 / size.width().max(size.height()) as f32).min(1.0);
    let w = ((size.width() as f32 * scale) as u32).max(1);
    let h = ((size.height() as f32 * scale) as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(|| Error::Svg("ungültige Größe".into()))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let data = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    let img = RgbaImage::from_raw(w, h, data.collect()).ok_or(Error::Unsupported)?;
    Ok(DynamicImage::ImageRgba8(img))
}

fn flatten_on_white(img: &DynamicImage) -> DynamicImage {
    let mut rgba = img.to_rgba8();
    for p in rgba.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).to_rgb8())
}

fn encode(img: &DynamicImage, target: Target, opts: &Options) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    let quality = opts.quality.clamp(1, 100);
    let rgba = || DynamicImage::ImageRgba8(img.to_rgba8());
    match target {
        Target::Jpg => {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            flatten_on_white(img).write_with_encoder(enc)?;
        }
        Target::Webp => {
            let buf = img.to_rgba8();
            let enc = webp::Encoder::from_rgba(&buf, buf.width(), buf.height());
            let config_result = enc.encode_simple(quality == 100, quality as f32);
            return config_result.map(|m| m.to_vec()).map_err(|e| {
                Error::Io(std::io::Error::other(format!("WebP (max. 16383 px pro Seite): {e:?}")))
            });
        }
        Target::Avif => {
            let enc = image::codecs::avif::AvifEncoder::new_with_speed_quality(&mut out, 6, quality);
            rgba().write_with_encoder(enc)?;
        }
        Target::Ico => {
            let small = if img.width() > 256 || img.height() > 256 {
                img.resize(256, 256, image::imageops::FilterType::Lanczos3)
            } else {
                img.clone()
            };
            DynamicImage::ImageRgba8(small.to_rgba8()).write_to(&mut out, ImageFormat::Ico)?;
        }
        Target::Dds => {
            let format = match opts.dds {
                DdsFormat::Bc1 => image_dds::ImageFormat::BC1RgbaUnorm,
                DdsFormat::Bc3 => image_dds::ImageFormat::BC3RgbaUnorm,
                DdsFormat::Bc7 => image_dds::ImageFormat::BC7RgbaUnorm,
            };
            let mipmaps = if opts.mipmaps {
                image_dds::Mipmaps::GeneratedAutomatic
            } else {
                image_dds::Mipmaps::Disabled
            };
            let dds = image_dds::dds_from_image(&img.to_rgba8(), format, image_dds::Quality::Normal, mipmaps)
                .map_err(|e| Error::Dds(e.to_string()))?;
            dds.write(&mut out).map_err(|e| Error::Dds(e.to_string()))?;
        }
        // PNG und TIFF behalten 16 Bit.
        Target::Png => img.write_to(&mut out, ImageFormat::Png)?,
        Target::Tiff => img.write_to(&mut out, ImageFormat::Tiff)?,
        Target::Bmp => rgba().write_to(&mut out, ImageFormat::Bmp)?,
        Target::Gif => rgba().write_to(&mut out, ImageFormat::Gif)?,
        Target::Tga => rgba().write_to(&mut out, ImageFormat::Tga)?,
        Target::Qoi => rgba().write_to(&mut out, ImageFormat::Qoi)?,
        _ => return Err(Error::Unsupported),
    }
    Ok(out.into_inner())
}

/// EXIF und Farbprofil übernehmen (nur JPG, PNG, WebP).
fn with_metadata(bytes: Vec<u8>, meta: Metadata) -> Vec<u8> {
    if meta.exif.is_none() && meta.icc.is_none() {
        return bytes;
    }
    let Ok(Some(mut img)) = img_parts::DynImage::from_bytes(bytes.clone().into()) else { return bytes };
    img.set_exif(meta.exif.map(Into::into));
    img.set_icc_profile(meta.icc.map(Into::into));
    img.encoder().bytes().to_vec()
}

/// Legt eine neue, leere Datei an, ohne je etwas zu überschreiben: `name.png`, `name (1).png`, …
fn reserve(dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
    std::fs::create_dir_all(dir)?;
    for n in 0..10_000 {
        let name = if n == 0 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Io(std::io::ErrorKind::AlreadyExists.into()))
}

fn write_new(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = reserve(dir, stem, ext)?;
    let written = std::fs::OpenOptions::new().write(true).open(&path).and_then(|mut f| f.write_all(bytes));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(path)
}

/// Bearbeitetes Bild neben dem Original speichern, im selben Format, sonst als PNG.
pub fn save_edited(img: &DynamicImage, source: &Path) -> Result<PathBuf> {
    let target = Target::parse(&ext_of(source)).filter(|t| IMAGE_TARGETS.contains(t) && *t != T::Ico).unwrap_or(T::Png);
    save_as(img, source, "bearbeitet", target, None)
}

/// Als "name (suffix).ext" speichern, ohne etwas zu überschreiben; `out_dir = None` = neben das Original.
pub fn save_as(img: &DynamicImage, source: &Path, suffix: &str, target: Target, out_dir: Option<&Path>) -> Result<PathBuf> {
    let bytes = encode(img, target, &Options { quality: 95, ..Default::default() })?;
    let stem = format!("{} ({suffix})", source.file_stem().unwrap_or_default().to_string_lossy());
    let dir = out_dir.or_else(|| source.parent()).unwrap_or(Path::new("."));
    write_new(dir, &stem, target.ext(), &bytes)
}

/// `out_dir = None` schreibt in den Ordner der Originaldatei.
pub fn convert(input: &Path, target: Target, opts: &Options, out_dir: Option<&Path>) -> Result<PathBuf> {
    convert_with(input, target, opts, out_dir, &AtomicBool::new(false), &|_| {})
}

/// Wie `convert`, für Video/Audio mit Fortschritt (0.0–1.0) und Abbruch.
pub fn convert_with(
    input: &Path,
    target: Target,
    opts: &Options,
    out_dir: Option<&Path>,
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<PathBuf> {
    let kind = kind_of(input).ok_or(Error::Unsupported)?;
    let dir = out_dir.or_else(|| input.parent()).unwrap_or(Path::new("."));
    let animated_gif = ext_of(input) == "gif" && matches!(target, T::Mp4 | T::Webm);
    if kind != Kind::Image || animated_gif {
        if !targets_for(input).contains(&target) && normalize_ext(&ext_of(input)) != target.ext() {
            return Err(Error::Unsupported);
        }
        return media::convert(input, target, opts, dir, cancel, progress);
    }
    let (mut img, meta) = load_with_metadata(input)?;
    if let Some(max) = opts.max_size.filter(|&m| m > 0 && (img.width() > m || img.height() > m)) {
        img = img.resize(max, max, image::imageops::FilterType::Lanczos3);
    }
    let mut bytes = encode(&img, target, opts)?;
    if opts.keep_metadata {
        bytes = with_metadata(bytes, meta);
    }
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let out = write_new(dir, &stem, target.ext(), &bytes)?;
    tracing::info!(?input, ?out, "konvertiert");
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustyvert-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample(dir: &Path) -> PathBuf {
        let p = dir.join("a.png");
        RgbaImage::from_fn(32, 16, |x, _| image::Rgba([x as u8 * 8, 0, 0, if x < 16 { 0 } else { 255 }]))
            .save(&p)
            .unwrap();
        p
    }

    #[test]
    fn converts_to_every_target_and_reads_it_back() {
        let dir = temp("all");
        let input = sample(&dir);
        for &t in IMAGE_TARGETS {
            let out = convert(&input, t, &Options::default(), None).unwrap_or_else(|e| panic!("{t:?}: {e}"));
            if t == Target::Avif {
                // Der Ersatzweg für PCs ohne AVIF-Codec.
                let img = media::load_image(&out).unwrap();
                assert_eq!((img.width(), img.height()), (32, 16));
            } else {
                let img = load(&out).unwrap_or_else(|e| panic!("{t:?}: {e}"));
                assert_eq!((img.width(), img.height()), (32, 16), "{t:?}");
            }
        }
    }

    #[test]
    fn never_overwrites() {
        let dir = temp("names");
        let input = sample(&dir);
        let a = convert(&input, Target::Jpg, &Options::default(), None).unwrap();
        let b = convert(&input, Target::Jpg, &Options::default(), None).unwrap();
        assert_eq!(a, dir.join("a.jpg"));
        assert_eq!(b, dir.join("a (1).jpg"));
        // Transparenz wird bei JPG weiß, nicht schwarz.
        assert!(load(&a).unwrap().to_rgb8().get_pixel(2, 2)[1] > 240);
    }

    #[test]
    fn targets_match_input() {
        assert!(!targets_for(Path::new("x.JPEG")).contains(&Target::Jpg));
        assert!(targets_for(Path::new("x.svg")).contains(&Target::Png));
        assert!(targets_for(Path::new("x.txt")).is_empty());
        assert!(targets_for(Path::new("x.mp4")).contains(&Target::Mp3));
        assert!(!targets_for(Path::new("x.mp3")).contains(&Target::Png));
        assert!(input_exts().all(|e| menu_targets(Path::new(&format!("x.{e}"))).len() <= 15));
        assert_eq!(Target::parse("TIF"), Some(Target::Tiff));
    }

    #[test]
    fn svg_dds_and_resize() {
        let dir = temp("svg");
        let svg = dir.join("s.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="red"/></svg>"#).unwrap();
        let dds = convert(&svg, Target::Dds, &Options::default(), None).unwrap();
        let (mip1, mips) = load_dds(&dds, 1).unwrap();
        assert!(mips > 1);
        assert_eq!(mip1.dimensions(), (32, 16));
        let small = convert(&svg, Target::Png, &Options { max_size: Some(16), ..Default::default() }, None).unwrap();
        assert_eq!(load(&small).unwrap().width(), 16);
    }
}
