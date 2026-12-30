//! Bilder dekodieren (im Hintergrund-Thread).

use image::{AnimationDecoder, RgbaImage};
use rustyvert_core as core;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

pub struct Loaded {
    pub frames: Vec<(RgbaImage, Duration)>,
    pub info: Vec<(String, String)>,
    /// Anzahl Mip-Stufen, 0 wenn keine DDS.
    pub mips: u32,
}

pub fn file_info(path: &Path) -> Vec<(String, String)> {
    vec![
        ("Name".to_string(), path.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        ("Format".to_string(), core::ext_of(path).to_uppercase()),
        ("Bytes".to_string(), crate::ui::file_size(std::fs::metadata(path).map_or(0, |m| m.len()))),
    ]
}

pub fn load(path: &Path, mip: u32) -> Result<Loaded, String> {
    let ext = core::ext_of(path);
    let mut mips = 0;
    let mut frames = match ext.as_str() {
        "dds" => {
            let (img, n) = core::load_dds(path, mip).map_err(|e| e.to_string())?;
            mips = n;
            vec![(img, Duration::ZERO)]
        }
        "gif" | "webp" => animation(path, &ext).unwrap_or_default(),
        _ => Vec::new(),
    };
    if frames.is_empty() {
        let img = core::load(path).map_err(|e| e.to_string())?;
        frames.push((img.into_rgba8(), Duration::ZERO));
    }

    let mut info = file_info(path);
    if frames.len() > 1 {
        info.push(("Frames".to_string(), frames.len().to_string()));
    }
    if let Ok(file) = File::open(path) {
        if let Ok(exif) = exif::Reader::new().read_from_container(&mut BufReader::new(file)) {
            for field in exif.fields().filter(|f| f.ifd_num == exif::In::PRIMARY) {
                let value = field.display_value().with_unit(&exif).to_string();
                if value.len() <= 80 {
                    info.push((field.tag.to_string(), value));
                }
            }
        }
    }
    Ok(Loaded { frames, info, mips })
}

fn animation(path: &Path, ext: &str) -> Option<Vec<(RgbaImage, Duration)>> {
    let reader = BufReader::new(File::open(path).ok()?);
    let frames = match ext {
        "gif" => image::codecs::gif::GifDecoder::new(reader).ok()?.into_frames(),
        _ => {
            let dec = image::codecs::webp::WebPDecoder::new(reader).ok()?;
            if !dec.has_animation() {
                return None;
            }
            dec.into_frames()
        }
    };
    // shortcut: alle Frames im RAM, nach 512 MB wird abgeschnitten; Streaming, falls das stört.
    let mut budget: usize = 512 << 20;
    let mut out = Vec::new();
    for frame in frames.map_while(Result::ok) {
        let delay = Duration::from(frame.delay()).max(Duration::from_millis(20));
        let img = frame.into_buffer();
        budget = budget.saturating_sub(img.len());
        out.push((img, delay));
        if budget < out[0].0.len() {
            break;
        }
    }
    Some(out)
}
