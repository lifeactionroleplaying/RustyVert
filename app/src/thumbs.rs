//! Vorschaubilder der Liste, im Hintergrund erzeugt.

use eframe::egui;
use rustyvert_core::{self as core, media, Kind};
use rustyvert_viewer::ui::{paint_icon, Icon};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

struct Entry {
    texture: Option<egui::TextureHandle>,
    size: String,
}

pub struct Thumbs {
    entries: HashMap<PathBuf, Entry>,
    wanted: Sender<PathBuf>,
    ready: Receiver<(PathBuf, image::RgbaImage)>,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let (wanted, jobs) = channel::<PathBuf>();
        let (done, ready) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for path in jobs {
                let image = std::panic::catch_unwind(|| match core::kind_of(&path) {
                    Some(Kind::Image) => core::load(&path).ok().map(|i| i.thumbnail(80, 80).into_rgba8()),
                    Some(Kind::Video) => media::frame(&path, 1.0, 80).or_else(|_| media::frame(&path, 0.0, 80)).ok(),
                    _ => None,
                });
                if let Ok(Some(image)) = image {
                    if done.send((path, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
        });
        Self { entries: HashMap::new(), wanted, ready }
    }

    fn entry(&mut self, path: &Path) -> &mut Entry {
        self.entries.entry(path.to_path_buf()).or_insert_with(|| {
            let _ = self.wanted.send(path.to_path_buf());
            let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
            Entry { texture: None, size: rustyvert_viewer::ui::file_size(bytes) }
        })
    }

    pub fn size(&mut self, path: &Path) -> String {
        self.entry(path).size.clone()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, path: &Path) {
        while let Ok((done, img)) = self.ready.try_recv() {
            let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
            if let Some(entry) = self.entries.get_mut(&done) {
                entry.texture = Some(ui.ctx().load_texture(done.to_string_lossy(), color, egui::TextureOptions::LINEAR));
            }
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0, ui.visuals().widgets.inactive.bg_fill);
        match &self.entry(path).texture {
            Some(t) => {
                let size = t.size_vec2();
                let scale = (rect.width() / size.x).min(rect.height() / size.y);
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                ui.painter().image(t.id(), egui::Rect::from_center_size(rect.center(), size * scale), uv, egui::Color32::WHITE);
            }
            None => {
                let icon = match core::kind_of(path) {
                    Some(Kind::Audio) => Icon::Music,
                    Some(Kind::Video) => Icon::Play,
                    _ => Icon::Eye,
                };
                paint_icon(ui.painter(), rect.center(), 18.0, icon, ui.visuals().weak_text_color());
            }
        }
    }
}
