//! Hintergrund entfernen mit BiRefNet über ONNX Runtime (DirectML, sonst CPU). Läuft offline.

use image::{imageops, DynamicImage, GrayImage, Luma, RgbaImage};
use ort::ep::DirectML;
use ort::session::Session;
use ort::value::Tensor;
use rustyvert_core::{self as core, Error, Result, Target};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Eingabegröße des Modells.
const SIZE: u32 = 1024;
const MODEL: &str = "birefnet-general-lite.onnx";
/// Normierung wie beim Training (ImageNet).
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Nachbearbeitung der Maske.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Finish {
    /// Weiche Kante: Radius in Pixeln des Bildes.
    pub feather: f32,
    /// `None` = durchsichtig.
    pub background: Option<[u8; 3]>,
}

fn ai(e: impl std::fmt::Display) -> Error {
    Error::Ai(e.to_string())
}

/// Liegt neben der Exe in `ai\`, beim Entwickeln in third_party.
fn asset(name: &str) -> Result<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("ai"))).into_iter().collect();
    if cfg!(any(test, debug_assertions)) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../third_party/ai"));
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file()).ok_or_else(|| Error::Ai(format!("ai\\{name} fehlt neben der Exe")))
}

fn open_session(use_gpu: bool) -> Result<Session> {
    let env = ort::init_from(asset("onnxruntime.dll")?).map_err(ai)?.with_telemetry(false).build().map_err(ai)?;
    let model = asset(MODEL)?;
    let gpu = || -> Result<Session> {
        // DirectML verlangt: ohne Memory-Pattern.
        let builder = Session::builder(&env).map_err(ai)?.with_memory_pattern(false).map_err(ai)?;
        let mut builder = builder.with_execution_providers([DirectML::default().build().error_on_failure()]).map_err(ai)?;
        builder.commit_from_file(&model).map_err(ai)
    };
    let cpu = || Session::builder(&env).map_err(ai)?.commit_from_file(&model).map_err(ai);
    if !use_gpu {
        return cpu();
    }
    gpu().or_else(|e| {
        tracing::warn!(%e, "DirectML nicht nutzbar, rechne auf der CPU");
        cpu()
    })
}

fn run(session: &mut Option<Session>, input: &[f32]) -> Result<Vec<f32>> {
    let session = session.as_mut().ok_or_else(|| Error::Ai("kein Modell".into()))?;
    // Erst nach dem Laden der Runtime: sonst greift ort zur alten onnxruntime.dll aus System32.
    let tensor = Tensor::from_array(([1usize, 3, SIZE as usize, SIZE as usize], input.to_vec())).map_err(ai)?;
    let outputs = session.run(ort::inputs![tensor]).map_err(ai)?;
    let (_, out) = outputs[0].try_extract_tensor::<f32>().map_err(ai)?;
    Ok(out.to_vec())
}

/// Vordergrund-Maske in Bildgröße (255 = behalten).
pub fn mask(img: &DynamicImage) -> Result<GrayImage> {
    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    let small = imageops::resize(&img.to_rgb8(), SIZE, SIZE, imageops::FilterType::Triangle);
    let max = small.pixels().flat_map(|p| p.0).max().unwrap_or(0).max(1) as f32;
    let n = (SIZE * SIZE) as usize;
    let mut input = vec![0f32; 3 * n];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            input[c * n + i] = (p[c] as f32 / max - MEAN[c]) / STD[c];
        }
    }
    let mut guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(open_session(true)?);
    }
    let out = match run(&mut guard, &input) {
        Ok(out) => out,
        // Manche Grafikkarten lehnen das Modell erst beim Rechnen ab.
        Err(e) => {
            tracing::warn!(%e, "Grafikkarte gescheitert, rechne auf der CPU");
            *guard = Some(open_session(false)?);
            run(&mut guard, &input)?
        }
    };
    if out.len() < n {
        return Err(Error::Ai("unerwartete Modellausgabe".into()));
    }
    // Das Modell liefert Logits.
    let out: Vec<f32> = out[..n].iter().map(|v| 1.0 / (1.0 + (-v).exp())).collect();
    let (lo, hi) = out.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let range = (hi - lo).max(f32::EPSILON);
    let small = GrayImage::from_fn(SIZE, SIZE, |x, y| Luma([((out[(y * SIZE + x) as usize] - lo) / range * 255.0) as u8]));
    Ok(imageops::resize(&small, img.width(), img.height(), imageops::FilterType::Triangle))
}

/// Maske anwenden; `mask` muss so groß wie `img` sein.
pub fn compose(img: &RgbaImage, mask: &GrayImage, finish: Finish) -> RgbaImage {
    let soft = (finish.feather > 0.05).then(|| imageops::fast_blur(mask, finish.feather));
    let mask = soft.as_ref().unwrap_or(mask);
    let mut out = img.clone();
    for (p, m) in out.pixels_mut().zip(mask.pixels()) {
        let a = (p[3] as u32 * m[0] as u32 / 255) as u8;
        match finish.background {
            None => p[3] = a,
            Some(bg) => {
                for c in 0..3 {
                    p[c] = ((p[c] as u32 * a as u32 + bg[c] as u32 * (255 - a as u32)) / 255) as u8;
                }
                p[3] = 255;
            }
        }
    }
    out
}

/// Datei freistellen und als "name (freigestellt).png/webp" speichern.
pub fn remove_file(input: &Path, target: Target, finish: Finish, out_dir: Option<&Path>) -> Result<PathBuf> {
    let img = core::load(input)?;
    let mask = mask(&img)?;
    let out = compose(&img.to_rgba8(), &mask, finish);
    core::save_as(&DynamicImage::ImageRgba8(out), input, "freigestellt", target, out_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_applies_mask_and_background() {
        let img = RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]));
        let mask = GrayImage::from_fn(2, 1, |x, _| Luma([if x == 0 { 0 } else { 255 }]));
        let clear = compose(&img, &mask, Finish::default());
        assert_eq!((clear.get_pixel(0, 0)[3], clear.get_pixel(1, 0)[3]), (0, 255));
        let white = compose(&img, &mask, Finish { background: Some([255; 3]), ..Default::default() });
        assert_eq!(white.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(white.get_pixel(1, 0).0, [10, 20, 30, 255]);
    }

    #[test]
    fn model_finds_the_subject() {
        if asset(MODEL).is_err() {
            eprintln!("Modell fehlt, übersprungen");
            return;
        }
        // Dunkle Scheibe auf hellem Grund.
        let img = RgbaImage::from_fn(640, 480, |x, y| {
            let d = (x as f32 - 320.0).hypot(y as f32 - 240.0);
            image::Rgba(if d < 140.0 { [180, 40, 30, 255] } else { [235, 235, 232, 255] })
        });
        let m = mask(&DynamicImage::ImageRgba8(img)).unwrap();
        assert!(m.get_pixel(320, 240)[0] > 200, "Mitte {}", m.get_pixel(320, 240)[0]);
        assert!(m.get_pixel(10, 10)[0] < 50, "Ecke {}", m.get_pixel(10, 10)[0]);
    }
}