//! Seite "Hintergrund entfernen": Vorschau mit Vorher/Nachher, Optionen, Stapel.

use crate::{batch::Batch, output_dir_ui, App};
use eframe::egui::{self, Color32, Pos2, Rect, Sense};
use image::{imageops, GrayImage, RgbaImage};
use rustyvert_bgremove::{self as bgremove, Finish};
use rustyvert_core::{self as core, Kind, Language, Target};
use rustyvert_viewer::ui::{self, button, icon_button, Icon};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// Längste Kante der Vorschau.
const PREVIEW: u32 = 1400;

struct Loaded {
    image: RgbaImage,
    mask: GrayImage,
    /// Vorschau / Original, damit die weiche Kante gleich aussieht wie im Ergebnis.
    scale: f32,
}

#[derive(Default)]
enum State {
    #[default]
    Empty,
    Working(Receiver<Result<Loaded, String>>),
    Ready(Box<Loaded>),
    Failed(String),
}

pub struct Cutout {
    selected: usize,
    shown: Option<PathBuf>,
    state: State,
    before: Option<egui::TextureHandle>,
    after: Option<(Finish, egui::TextureHandle)>,
    split: f32,
    finish: Finish,
    target: Target,
}

impl Default for Cutout {
    fn default() -> Self {
        Self {
            selected: 0,
            shown: None,
            state: State::Empty,
            before: None,
            after: None,
            split: 0.5,
            finish: Finish::default(),
            target: Target::Png,
        }
    }
}

fn texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img);
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

fn load(path: &Path) -> Result<Loaded, String> {
    let full = core::load(path).map_err(|e| e.to_string())?;
    let mask = bgremove::mask(&full).map_err(|e| e.to_string())?;
    let small = if full.width() > PREVIEW || full.height() > PREVIEW { full.thumbnail(PREVIEW, PREVIEW) } else { full.clone() };
    let mask = imageops::resize(&mask, small.width(), small.height(), imageops::FilterType::Triangle);
    Ok(Loaded { scale: small.width() as f32 / full.width() as f32, image: small.into_rgba8(), mask })
}

impl Cutout {
    /// Neue Auswahl im Hintergrund berechnen; immer nur eine gleichzeitig.
    fn update(&mut self, ctx: &egui::Context, path: &Path) {
        if let State::Working(results) = &self.state {
            self.state = match results.try_recv() {
                Ok(Ok(loaded)) => {
                    self.before = Some(texture(ctx, "before", &loaded.image));
                    State::Ready(Box::new(loaded))
                }
                Ok(Err(e)) => State::Failed(e),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => State::Failed("Absturz bei der Berechnung".into()),
            };
        }
        if self.shown.as_deref() == Some(path) {
            return;
        }
        self.shown = Some(path.to_path_buf());
        self.before = None;
        self.after = None;
        let (tx, results) = channel();
        let (path, ctx) = (path.to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(load(&path));
            ctx.request_repaint();
        });
        self.state = State::Working(results);
    }

    pub fn preview(&mut self, ui: &mut egui::Ui, images: &[PathBuf], lang: Language) {
        self.selected = self.selected.min(images.len() - 1);
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Prev, lang.tr("Vorheriges Bild", "Previous image"), false).clicked() {
                self.selected = (self.selected + images.len() - 1) % images.len();
            }
            if icon_button(ui, Icon::Next, lang.tr("Nächstes Bild", "Next image"), false).clicked() {
                self.selected = (self.selected + 1) % images.len();
            }
            let name = images[self.selected].file_name().unwrap_or_default().to_string_lossy();
            ui.weak(format!("{} / {}", self.selected + 1, images.len()));
            ui.add(egui::Label::new(name).truncate());
        });
        self.update(ui.ctx(), &images[self.selected]);

        match &self.state {
            State::Ready(loaded) => {
                if self.after.as_ref().map_or(true, |(f, _)| *f != self.finish) {
                    let finish = Finish { feather: self.finish.feather * loaded.scale, ..self.finish };
                    let out = bgremove::compose(&loaded.image, &loaded.mask, finish);
                    self.after = Some((self.finish, texture(ui.ctx(), "after", &out)));
                }
                if let (Some(before), Some((_, after))) = (&self.before, &self.after) {
                    let (area, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                    let size = before.size_vec2();
                    let scale = (area.width() / size.x).min(area.height() / size.y).min(1.0);
                    let shown = Rect::from_center_size(area.center(), size * scale);
                    if let Some(p) = response.interact_pointer_pos() {
                        self.split = ((p.x - shown.left()) / shown.width()).clamp(0.0, 1.0);
                    }
                    response.widget_info(|| egui::WidgetInfo::slider(true, self.split as f64, lang.tr("Vorher/Nachher", "Before/after")));
                    let x = shown.left() + shown.width() * self.split;
                    let painter = ui.painter_at(area);
                    ui::checkerboard(&painter, shown);
                    let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    // Links das Original, rechts das Ergebnis.
                    let left = Rect::from_min_max(shown.min, Pos2::new(x, shown.bottom()));
                    let right = Rect::from_min_max(Pos2::new(x, shown.top()), shown.max);
                    painter.image(before.id(), left, Rect::from_min_max(Pos2::ZERO, Pos2::new(self.split, 1.0)), Color32::WHITE);
                    painter.with_clip_rect(right).image(after.id(), shown, full, Color32::WHITE);
                    painter.vline(x, shown.y_range(), egui::Stroke::new(2.0_f32, Color32::WHITE));
                    painter.circle_filled(Pos2::new(x, shown.center().y), 9.0, Color32::WHITE);
                }
            }
            State::Failed(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            _ => {
                ui.centered_and_justified(|ui| ui.spinner());
            }
        }
    }
}

impl App {
    pub fn images(&self) -> Vec<PathBuf> {
        self.files.iter().filter(|f| core::kind_of(f) == Some(Kind::Image)).cloned().collect()
    }

    pub fn cutout_panel(&mut self, ctx: &egui::Context) {
        let lang = self.settings.language;
        let images = self.images();
        let frame = egui::Frame::new().fill(ui::side_fill(&ctx.style().visuals)).inner_margin(16);
        egui::SidePanel::right("cutout").resizable(false).exact_width(290.0).frame(frame).show(ctx, |ui| {
            ui.strong(lang.tr("Hintergrund entfernen", "Remove background"));
            ui.add_space(6.0);
            let running = self.running();
            ui.add_enabled_ui(!running, |ui| {
                let c = &mut self.cutout;
                egui::Grid::new("cutout").num_columns(2).spacing([12.0, 10.0]).min_col_width(90.0).show(ui, |ui| {
                    ui.label(lang.tr("Weiche Kante", "Feather"));
                    ui.add(egui::Slider::new(&mut c.finish.feather, 0.0..=20.0).suffix(" px"));
                    ui.end_row();

                    ui.label(lang.tr("Hintergrund", "Background"));
                    ui.horizontal(|ui| {
                        let mut colored = c.finish.background.is_some();
                        if ui.checkbox(&mut colored, lang.tr("Farbe", "Colour")).changed() {
                            c.finish.background = colored.then_some([255; 3]);
                        }
                        if let Some(rgb) = &mut c.finish.background {
                            ui.color_edit_button_srgb(rgb);
                        }
                    });
                    ui.end_row();

                    ui.label("Format");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut c.target, Target::Png, "PNG");
                        ui.selectable_value(&mut c.target, Target::Webp, "WEBP");
                    });
                    ui.end_row();

                    ui.label(lang.tr("Ordner", "Folder"));
                    output_dir_ui(ui, lang, &mut self.settings.output_dir);
                    ui.end_row();
                });
            });
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!images.is_empty(), |ui| {
                    if running {
                        if button(ui, Some(Icon::Close), lang.tr("Abbrechen", "Cancel"), "cancel", ui::Kind::Normal, false).clicked() {
                            if let Some(b) = &self.batch {
                                b.cancel();
                            }
                        }
                    } else {
                        let text = if images.len() > 1 { lang.tr("Alle freistellen", "Cut out all") } else { lang.tr("Freistellen", "Cut out") };
                        if button(ui, Some(Icon::Cutout), text, "cutout", ui::Kind::Primary, false).clicked() {
                            let (target, finish, out_dir) = (self.cutout.target, self.cutout.finish, self.settings.output_dir.clone());
                            // Ein Job reicht: das Modell rechnet ohnehin nacheinander.
                            self.batch = Some(Batch::start(images.clone(), 1, ctx, move |file, _, _| {
                                bgremove::remove_file(file, target, finish, out_dir.as_deref())
                            }));
                        }
                    }
                });
                if let Some(batch) = &self.batch {
                    let text = format!("{} / {}", batch.done(), batch.total);
                    ui.add(egui::ProgressBar::new(batch.fraction()).text(text));
                    for e in batch.errors.iter().take(4) {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                }
            });
        });
    }
}