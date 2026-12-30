//! Eigenständiges Viewer-Fenster: Fotos (mit Zeichnen), Videos (mit Schnitt), Audio.

mod draw;
mod load;
mod player;
mod recycle;
pub mod ui;

use draw::{Stroke, Tool};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Key, Modifiers, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2,
    ViewportCommand,
};
use load::Loaded;
use player::Player;
use rustyvert_core::{self as core, media, Kind, Language, Settings};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;
use ui::{button, icon_button, Icon};

const COLORS: [[u8; 3]; 6] = [[255, 74, 61], [255, 210, 61], [74, 222, 128], [61, 139, 255], [255, 255, 255], [0, 0, 0]];
const THUMBS: usize = 14;

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    All,
    R,
    G,
    B,
    A,
}

/// Aktionen, die ungespeicherte Zeichnungen verwerfen würden.
enum Action {
    Open(PathBuf),
    Close,
    Delete,
}

struct Edit {
    tool: Tool,
    color: [u8; 3],
    /// Strichstärke in Bildschirmpunkten.
    width: f32,
}

struct Photo {
    pending: Option<Receiver<Result<Loaded, String>>>,
    image: Option<Result<Loaded, String>>,
    texture: Option<TextureHandle>,
    frame: usize,
    frame_since: Instant,
    channel: Channel,
    mip: u32,
    /// None = an Fenster anpassen.
    zoom: Option<f32>,
    offset: Vec2,
    /// Zuletzt gezeigter Zoom, für die Statusleiste.
    shown_zoom: f32,
    edit: Option<Edit>,
    strokes: Vec<Stroke>,
    history: Vec<Vec<Stroke>>,
    transformed: bool,
}

struct Trim {
    start: f64,
    end: f64,
    thumbs: Vec<Option<TextureHandle>>,
    incoming: Receiver<(usize, image::RgbaImage)>,
}

struct Job {
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    done: Receiver<Result<PathBuf, String>>,
}

enum Content {
    None,
    Photo(Box<Photo>),
    Media(Box<Player>, Option<Trim>),
    Error(String),
}

struct Viewer {
    lang: Language,
    settings: Settings,
    focused: bool,
    path: Option<PathBuf>,
    siblings: Vec<PathBuf>,
    content: Content,
    show_info: bool,
    job: Option<Job>,
    message: Option<(String, Instant)>,
    confirm: Option<Action>,
    allow_close: bool,
    seek_drag: Option<f64>,
    title: String,
    ctx: egui::Context,
}

fn siblings_of(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else { return Vec::new() };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| core::is_supported(p) && p.is_file())
        .collect();
    files.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    files
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Fenster öffnen und `file` anzeigen; kehrt beim Schließen zurück.
pub fn run(file: PathBuf, icon: egui::IconData) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([720.0, 440.0])
            .with_decorations(false)
            .with_drag_and_drop(true)
            .with_transparent(true)
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "RustyVert Viewer",
        options,
        Box::new(move |cc| {
            let settings = Settings::load();
            ui::setup(&cc.egui_ctx);
            ui::apply_look(&cc.egui_ctx, cc, &settings);
            let mut viewer = Viewer {
                lang: settings.language,
                settings,
                focused: true,
                path: None,
                siblings: Vec::new(),
                content: Content::None,
                show_info: false,
                job: None,
                message: None,
                confirm: None,
                allow_close: false,
                seek_drag: None,
                title: String::new(),
                ctx: cc.egui_ctx.clone(),
            };
            viewer.open(file, &cc.egui_ctx);
            Ok(Box::new(viewer))
        }),
    )
}

impl Viewer {
    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        let path = std::path::absolute(&path).unwrap_or(path);
        self.siblings = siblings_of(&path);
        self.title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        ctx.send_viewport_cmd(ViewportCommand::Title(format!("{} – RustyVert", self.title)));
        self.seek_drag = None;
        self.content = Content::None;
        self.content = match core::kind_of(&path) {
            Some(Kind::Image) => Content::Photo(Box::new(Photo {
                pending: Some(load_in_background(path.clone(), 0, ctx)),
                image: None,
                texture: None,
                frame: 0,
                frame_since: Instant::now(),
                channel: Channel::All,
                mip: 0,
                zoom: None,
                offset: Vec2::ZERO,
                shown_zoom: 1.0,
                edit: None,
                strokes: Vec::new(),
                history: Vec::new(),
                transformed: false,
            })),
            Some(_) => match Player::open(path.clone(), ctx) {
                Ok(player) => Content::Media(Box::new(player), None),
                Err(e) => Content::Error(e),
            },
            None => Content::Error(self.lang.tr("Nicht unterstütztes Format", "Unsupported format").into()),
        };
        self.path = Some(path);
    }

    fn dirty(&self) -> bool {
        matches!(&self.content, Content::Photo(p) if p.transformed || !p.strokes.is_empty())
    }

    /// Ausführen, vorher nachfragen, falls Änderungen verloren gingen.
    fn request(&mut self, action: Action, ctx: &egui::Context) {
        if self.dirty() || matches!(action, Action::Delete) {
            self.confirm = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    fn perform(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Open(path) => self.open(path, ctx),
            Action::Close => {
                self.allow_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Action::Delete => {
                let Some(path) = self.path.clone() else { return };
                let next = self.neighbour(1).filter(|n| *n != path);
                // Player zuerst schließen, ffmpeg hält die Datei offen.
                self.content = Content::None;
                if recycle::recycle(&path) {
                    match next {
                        Some(n) => self.open(n, ctx),
                        None => self.perform(Action::Close, ctx),
                    }
                } else {
                    self.open(path, ctx);
                    self.say(self.lang.tr("Löschen fehlgeschlagen", "Delete failed").to_string());
                }
            }
        }
    }

    fn neighbour(&self, delta: isize) -> Option<PathBuf> {
        let pos = self.siblings.iter().position(|s| Some(s) == self.path.as_ref())?;
        let next = (pos as isize + delta).rem_euclid(self.siblings.len() as isize) as usize;
        Some(self.siblings[next].clone())
    }

    fn step(&mut self, delta: isize, ctx: &egui::Context) {
        if let Some(next) = self.neighbour(delta) {
            self.request(Action::Open(next), ctx);
        }
    }

    fn say(&mut self, text: String) {
        self.message = Some((text, Instant::now()));
    }

    fn save_drawing(&mut self) {
        let (Some(path), Content::Photo(p)) = (self.path.clone(), &mut self.content) else { return };
        let Some(Ok(loaded)) = &p.image else { return };
        let Some(out) = draw::render(&loaded.frames[0].0, &p.strokes) else { return };
        match core::save_edited(&image::DynamicImage::ImageRgba8(out), &path) {
            Ok(saved) => {
                p.strokes.clear();
                p.history.clear();
                p.transformed = false;
                p.edit = None;
                let name = saved.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.siblings = siblings_of(&path);
                // Die Kopie anzeigen.
                let ctx = self.ctx.clone();
                self.open(saved, &ctx);
                self.say(format!("{} {name}", self.lang.tr("Gespeichert:", "Saved:")));
            }
            Err(e) => self.say(e.to_string()),
        }
    }

    fn save_trim(&mut self, ctx: &egui::Context) {
        let (Some(path), Content::Media(_, Some(trim))) = (self.path.clone(), &self.content) else { return };
        let (start, end) = (trim.start, trim.end);
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, done) = channel();
        let (p, c, ctx) = (progress.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let report = |f: f32| {
                p.store((f * 1000.0) as u32, Ordering::Relaxed);
                ctx.request_repaint();
            };
            let _ = tx.send(media::trim(&path, start, end, &c, &report).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        self.job = Some(Job { progress, cancel, done });
    }

    fn start_trim(&mut self, ctx: &egui::Context) {
        let (Some(path), Content::Media(player, trim)) = (self.path.clone(), &mut self.content) else { return };
        if trim.is_some() {
            *trim = None;
            return;
        }
        let duration = player.info.duration;
        if duration <= 0.0 {
            return;
        }
        player.set_playing(false, ctx);
        let (tx, incoming) = channel();
        if player.has_video() {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                for i in 0..THUMBS {
                    let at = duration * (i as f64 + 0.5) / THUMBS as f64;
                    let Ok(img) = media::frame(&path, at, 90) else { continue };
                    if tx.send((i, img)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        *trim = Some(Trim { start: 0.0, end: duration, thumbs: vec![None; THUMBS], incoming });
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.confirm.is_some() {
            return;
        }
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if pressed(Key::F11) || pressed(Key::F) || (fullscreen && pressed(Key::Escape)) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
        }
        if pressed(Key::ArrowRight) {
            self.step(1, ctx);
        }
        if pressed(Key::ArrowLeft) {
            self.step(-1, ctx);
        }
        if pressed(Key::Delete) {
            self.request(Action::Delete, ctx);
        }
        if pressed(Key::I) {
            self.show_info = !self.show_info;
        }
        let undo = ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z));
        let save = ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S));
        match &mut self.content {
            Content::Photo(p) => {
                if pressed(Key::Num0) {
                    p.zoom = None;
                    p.offset = Vec2::ZERO;
                }
                if pressed(Key::R) {
                    p.rotate(ctx);
                }
                if undo {
                    p.undo();
                }
                if save && self.dirty() {
                    self.save_drawing();
                }
            }
            Content::Media(player, _) => {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
                    let playing = !player.playing();
                    player.set_playing(playing, ctx);
                }
                if pressed(Key::Period) {
                    player.step(true, ctx);
                }
                if pressed(Key::Comma) {
                    player.step(false, ctx);
                }
            }
            _ => {}
        }
    }

    /// Eigene Titelleiste wie in Windows Fotos.
    fn title_bar(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        egui::TopBottomPanel::top("title").exact_height(46.0).show(ctx, |ui| {
            let bar = ui.max_rect().expand2(egui::vec2(8.0, 6.0));
            let drag = ui.interact(bar, ui.id().with("drag"), Sense::click_and_drag());
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            ui.painter().text(bar.center(), Align2::CENTER_CENTER, &self.title, egui::FontId::proportional(13.0), ui.visuals().text_color());
            ui.horizontal_centered(|ui| {
                match &self.content {
                    Content::Photo(p) if p.image.as_ref().is_some_and(|i| i.as_ref().is_ok_and(|l| l.frames.len() == 1)) => {
                        let on = p.edit.is_some();
                        if button(ui, Some(Icon::Pen), lang.tr("Zeichnen", "Draw"), "draw", ui::Kind::Normal, on).clicked() {
                            if let Content::Photo(p) = &mut self.content {
                                p.edit = if on { None } else { Some(Edit { tool: Tool::Pen, color: COLORS[0], width: 4.0 }) };
                            }
                        }
                    }
                    Content::Media(_, trim) => {
                        let on = trim.is_some();
                        if button(ui, Some(Icon::Scissors), lang.tr("Trimmen", "Trim"), "trim", ui::Kind::Normal, on).clicked() {
                            self.start_trim(ctx);
                        }
                    }
                    _ => {}
                }
                if icon_button(ui, Icon::Trash, lang.tr("In den Papierkorb (Entf)", "Move to recycle bin (Del)"), false).clicked() {
                    self.request(Action::Delete, ctx);
                }
                if icon_button(ui, Icon::Convert, lang.tr("Konvertieren", "Convert"), false).clicked() {
                    self.open_converter();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, Icon::Close, lang.tr("Schließen", "Close"), false).clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    if icon_button(ui, Icon::Maximize, lang.tr("Maximieren", "Maximize"), false).clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                    if icon_button(ui, Icon::Minimize, lang.tr("Minimieren", "Minimize"), false).clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                });
            });
        });
    }

    fn open_converter(&mut self) {
        let Some(path) = &self.path else { return };
        let result = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("add").arg(path).spawn());
        if let Err(e) = result {
            self.say(e.to_string());
        }
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        egui::TopBottomPanel::bottom("status").exact_height(40.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                if let Some(path) = &self.path {
                    ui.weak(core::ext_of(path).to_uppercase());
                    let size = match &self.content {
                        Content::Photo(p) => p.image.as_ref().and_then(|i| i.as_ref().ok()).map(|l| l.frames[0].0.dimensions()),
                        Content::Media(player, _) if player.has_video() => Some(player.size()),
                        _ => None,
                    };
                    if let Some((w, h)) = size {
                        ui.add_space(10.0);
                        ui.weak(format!("{w} × {h}"));
                    }
                    ui.add_space(10.0);
                    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
                    ui.weak(ui::file_size(bytes));
                }
                ui.add_space(10.0);
                if icon_button(ui, Icon::Info, "Info (I)", self.show_info).clicked() {
                    self.show_info = !self.show_info;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    if icon_button(ui, Icon::Fullscreen, lang.tr("Vollbild (F11)", "Fullscreen (F11)"), false).clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
                    }
                    let Content::Photo(p) = &mut self.content else { return };
                    let zoom = p.shown_zoom;
                    // Logarithmisch von 5 % bis 1600 %.
                    let pos = ((zoom / 0.05).ln() / (320.0_f32).ln()).clamp(0.0, 1.0);
                    if let (_, Some(new)) = ui::track(ui, 130.0, pos, "Zoom") {
                        p.zoom = Some(0.05 * 320.0_f32.powf(new));
                    }
                    ui.weak(format!("{:.0} %", zoom * ctx.pixels_per_point() * 100.0));
                    if icon_button(ui, Icon::Fit, lang.tr("Anpassen (0)", "Fit (0)"), false).clicked() {
                        p.zoom = None;
                        p.offset = Vec2::ZERO;
                    }
                    let mips = p.image.as_ref().and_then(|i| i.as_ref().ok()).map_or(0, |l| l.mips);
                    if mips > 0 {
                        let before = p.mip;
                        egui::ComboBox::from_id_salt("mip").selected_text(format!("Mip {}", p.mip)).show_ui(ui, |ui| {
                            for m in 0..mips {
                                ui.selectable_value(&mut p.mip, m, format!("Mip {m}"));
                            }
                        });
                        if before != p.mip {
                            if let Some(path) = &self.path {
                                p.pending = Some(load_in_background(path.clone(), p.mip, ctx));
                            }
                        }
                        let before = p.channel;
                        for (c, name) in [(Channel::A, "A"), (Channel::B, "B"), (Channel::G, "G"), (Channel::R, "R"), (Channel::All, "RGBA")] {
                            ui.selectable_value(&mut p.channel, c, name);
                        }
                        if before != p.channel {
                            p.upload(ctx);
                        }
                    }
                });
            });
        });
    }

    /// Steuerleiste (schwebend) bzw. Schnitt-Ansicht für Video und Audio.
    fn media_controls(&mut self, ctx: &egui::Context, area: Rect) {
        let lang = self.lang;
        let mut save = false;
        let job = self.job.as_ref().map(|j| (j.progress.load(Ordering::Relaxed) as f32 / 1000.0, j.cancel.clone()));
        let Content::Media(player, trim) = &mut self.content else { return };
        let width = (area.width() - 40.0).min(860.0);
        // Beim Schneiden, Spulen und bei offener Auswahl bleibt die Leiste stehen.
        let keep = trim.is_some() || self.seek_drag.is_some();
        let visible = reveal(ctx, "controls", area, keep);
        floating(ctx, "controls", area, visible, |ui| {
            ui.set_width(width);
            let duration = player.info.duration.max(0.001);
            if let Some(trim) = trim {
                timeline(ui, ctx, trim, player, duration);
                ui.horizontal(|ui| {
                    let playing = player.playing();
                    if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, "Play", false).clicked() {
                        if !playing && (player.position() < trim.start || player.position() >= trim.end - 0.05) {
                            player.seek(trim.start, ctx);
                        }
                        player.set_playing(!playing, ctx);
                    }
                    ui.weak(format!(
                        "{} – {}  ({:.1} s)",
                        clock(trim.start),
                        clock(trim.end),
                        trim.end - trim.start
                    ));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &job {
                        Some((progress, cancel)) => {
                            if button(ui, None, lang.tr("Abbrechen", "Cancel"), "cancel", ui::Kind::Normal, false).clicked() {
                                cancel.store(true, Ordering::Relaxed);
                            }
                            ui.add(egui::ProgressBar::new(*progress).desired_width(160.0));
                        }
                        None => {
                            save = button(ui, Some(Icon::Save), lang.tr("Kopie speichern", "Save copy"), "save", ui::Kind::Primary, false).clicked();
                        }
                    });
                });
                // Vorschau am Ende des Ausschnitts anhalten.
                if player.playing() && player.position() >= trim.end {
                    player.set_playing(false, ctx);
                }
                return;
            }
            ui.horizontal(|ui| {
                ui.set_height(34.0);
                let playing = player.playing();
                if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, lang.tr("Wiedergabe (Leertaste)", "Play (Space)"), false).clicked() {
                    player.set_playing(!playing, ctx);
                }
                if icon_button(ui, Icon::Back, "-10 s", false).clicked() {
                    player.seek(player.position() - 10.0, ctx);
                }
                if icon_button(ui, Icon::Forward, "+30 s", false).clicked() {
                    player.seek(player.position() + 30.0, ctx);
                }
                let muted = player.muted();
                if icon_button(ui, if muted { Icon::Mute } else { Icon::Volume }, lang.tr("Ton", "Sound"), false).clicked() {
                    player.set_volume(player.volume(), !muted);
                }
                if let (_, Some(v)) = ui::track(ui, 70.0, player.volume(), lang.tr("Lautstärke", "Volume")) {
                    player.set_volume(v, false);
                }
                let at = self.seek_drag.unwrap_or_else(|| player.position());
                time(ui, clock(at));
                // Von rechts aufgebaut, der Positionsbalken füllt genau den Rest.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let speed = player.speed();
                    if button(ui, None, &format!("{speed}×"), "speed", ui::Kind::Ghost, false).on_hover_text(lang.tr("Geschwindigkeit", "Speed")).clicked() {
                        let speeds = [1.0, 1.5, 2.0, 0.5];
                        let next = speeds.iter().position(|&s| s == speed).map_or(0, |i| (i + 1) % speeds.len());
                        player.set_speed(speeds[next], ctx);
                    }
                    if icon_button(ui, Icon::Loop, lang.tr("Wiederholen", "Repeat"), player.looping).clicked() {
                        player.looping = !player.looping;
                    }
                    time(ui, clock(player.info.duration));
                    let width = ui.available_width().max(80.0);
                    let (response, new) = ui::track(ui, width, (at / duration) as f32, lang.tr("Position", "Position"));
                    if let Some(new) = new {
                        self.seek_drag = Some(new as f64 * duration);
                    }
                    // Erst beim Loslassen springen, sonst startet ffmpeg dutzendfach.
                    if response.drag_stopped() || response.clicked() {
                        if let Some(to) = self.seek_drag.take() {
                            player.seek(to, ctx);
                        }
                    }
                });
            });
        });
        if save {
            self.save_trim(ctx);
        }
    }

    fn draw_toolbar(&mut self, ctx: &egui::Context, area: Rect) {
        let lang = self.lang;
        let dirty = self.dirty();
        let mut save = false;
        let Content::Photo(p) = &mut self.content else { return };
        let Some(edit) = &mut p.edit else { return };
        let (mut rotate, mut flip, mut undo) = (false, false, false);
        let visible = reveal(ctx, "draw", area, false);
        floating(ctx, "draw", area, visible, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(34.0);
                for (tool, icon, name) in [
                    (Tool::Pen, Icon::Pen, lang.tr("Stift", "Pen")),
                    (Tool::Marker, Icon::Marker, lang.tr("Marker", "Highlighter")),
                    (Tool::Rect, Icon::Square, lang.tr("Rechteck", "Rectangle")),
                    (Tool::Arrow, Icon::Arrow, lang.tr("Pfeil", "Arrow")),
                    (Tool::Eraser, Icon::Eraser, lang.tr("Radierer", "Eraser")),
                ] {
                    if icon_button(ui, icon, name, edit.tool == tool).clicked() {
                        edit.tool = tool;
                    }
                }
                ui.separator();
                for color in COLORS {
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    let [r, g, b] = color;
                    ui.painter().circle_filled(rect.center(), 8.0, Color32::from_rgb(r, g, b));
                    let ring = if edit.color == color { 2.0_f32 } else { 0.5 };
                    ui.painter().circle_stroke(rect.center(), 10.0, egui::Stroke::new(ring, ui.visuals().text_color()));
                    if response.clicked() {
                        edit.color = color;
                    }
                }
                ui.separator();
                if let (_, Some(v)) = ui::track(ui, 70.0, (edit.width - 1.0) / 19.0, lang.tr("Strichstärke", "Width")) {
                    edit.width = 1.0 + v * 19.0;
                }
                undo = icon_button(ui, Icon::Undo, lang.tr("Rückgängig (Strg+Z)", "Undo (Ctrl+Z)"), false).clicked();
                rotate = icon_button(ui, Icon::Rotate, lang.tr("Drehen (R)", "Rotate (R)"), false).clicked();
                flip = icon_button(ui, Icon::Flip, lang.tr("Spiegeln", "Flip"), false).clicked();
                ui.separator();
                ui.add_enabled_ui(dirty, |ui| {
                    save = button(ui, Some(Icon::Save), lang.tr("Kopie speichern", "Save copy"), "save", ui::Kind::Primary, false).clicked();
                });
            });
        });
        if rotate {
            p.rotate(ctx);
        }
        if flip {
            p.flip(ctx);
        }
        if undo {
            p.undo();
        }
        if save {
            self.save_drawing();
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = &self.confirm else { return };
        let lang = self.lang;
        let delete = matches!(action, Action::Delete);
        let mut choice = None;
        egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(if delete {
                lang.tr("Datei in den Papierkorb verschieben?", "Move file to the recycle bin?")
            } else {
                lang.tr("Ungespeicherte Änderungen verwerfen?", "Discard unsaved changes?")
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let yes = if delete { lang.tr("Löschen", "Delete") } else { lang.tr("Verwerfen", "Discard") };
                if button(ui, None, yes, "yes", ui::Kind::Primary, false).clicked() {
                    choice = Some(true);
                }
                if button(ui, None, lang.tr("Abbrechen", "Cancel"), "no", ui::Kind::Normal, false).clicked() {
                    choice = Some(false);
                }
            });
        });
        match choice {
            Some(true) => {
                if let Some(action) = self.confirm.take() {
                    self.perform(action, ctx);
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }
}

/// Schwebende Leiste unten in `area`.
/// Zeitangabe, mittig wie die Knöpfe gesetzt.
fn time(ui: &mut egui::Ui, text: String) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0 + 7.0 * text.len() as f32, 34.0), Sense::hover());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), ui.visuals().text_color());
}

/// 1 = sichtbar, 0 = nach unten weggefahren. Sichtbar, solange die Maus unten ist oder `keep` gilt.
fn reveal(ctx: &egui::Context, id: &str, area: Rect, keep: bool) -> f32 {
    let near = ctx.input(|i| i.pointer.latest_pos().is_some_and(|p| p.y > area.bottom() - 130.0));
    // Kurz zeigen, wenn die Leiste neu ist, damit man sie findet.
    let since = egui::Id::new((id, "since"));
    let now = ctx.input(|i| i.time);
    let first = ctx.data_mut(|d| *d.get_temp_mut_or(since, now));
    let fresh = now - first < 2.5;
    if fresh {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(2.6 - (now - first)));
    }
    let shown = near || keep || fresh;
    ctx.animate_bool_with_time_and_easing(egui::Id::new((id, "reveal")), shown, 0.28, egui::emath::easing::cubic_out)
}

fn floating(ctx: &egui::Context, id: &str, area: Rect, visible: f32, add: impl FnOnce(&mut egui::Ui)) {
    if visible <= 0.001 {
        return;
    }
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .constrain(false)
        .fixed_pos(egui::pos2(area.center().x, area.bottom() - 14.0 + (1.0 - visible) * 130.0))
        .show(ctx, |ui| {
            // Beim Wegfahren nicht über die Statusleiste malen.
            ui.set_clip_rect(area);
            let v = ui.visuals();
            egui::Frame::new()
                .fill(v.window_fill.gamma_multiply(0.95))
                .stroke(v.widgets.inactive.bg_stroke)
                .corner_radius(8)
                .inner_margin(8)
                .show(ui, add);
        });
}

/// Vorschaubilder mit zwei Griffen für Anfang und Ende.
fn timeline(ui: &mut egui::Ui, ctx: &egui::Context, trim: &mut Trim, player: &mut Player, duration: f64) {
    while let Ok((i, img)) = trim.incoming.try_recv() {
        let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
        trim.thumbs[i] = Some(ctx.load_texture(format!("thumb{i}"), color, TextureOptions::LINEAR));
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), Sense::hover());
    let strip = rect.shrink2(egui::vec2(12.0, 4.0));
    let painter = ui.painter_at(rect);
    painter.rect_filled(strip, 4.0, ui.visuals().widgets.active.bg_fill);
    let cell = strip.width() / THUMBS as f32;
    for (i, thumb) in trim.thumbs.iter().enumerate() {
        let Some(t) = thumb else { continue };
        let target = Rect::from_min_size(strip.min + egui::vec2(cell * i as f32, 0.0), egui::vec2(cell, strip.height()));
        // Mittig zuschneiden statt verzerren.
        let size = t.size_vec2();
        let share = ((target.width() / target.height()) / (size.x / size.y)).min(1.0);
        let uv = Rect::from_min_max(egui::pos2((1.0 - share) / 2.0, 0.0), egui::pos2((1.0 + share) / 2.0, 1.0));
        painter.image(t.id(), target, uv, Color32::WHITE);
    }
    let x_of = |t: f64| strip.left() + (t / duration) as f32 * strip.width();
    let shade = Color32::from_black_alpha(170);
    painter.rect_filled(Rect::from_min_max(strip.min, egui::pos2(x_of(trim.start), strip.bottom())), 0.0, shade);
    painter.rect_filled(Rect::from_min_max(egui::pos2(x_of(trim.end), strip.top()), strip.max), 0.0, shade);
    let selected = Rect::from_min_max(egui::pos2(x_of(trim.start), strip.top()), egui::pos2(x_of(trim.end), strip.bottom()));
    let accent = ui.visuals().selection.bg_fill;
    painter.rect_stroke(selected, 4.0, egui::Stroke::new(2.0_f32, accent), egui::StrokeKind::Middle);
    let head = x_of(player.position());
    painter.line_segment([egui::pos2(head, rect.top()), egui::pos2(head, rect.bottom())], egui::Stroke::new(1.5_f32, accent));

    let time_at = |x: f32| ((x - strip.left()) / strip.width()).clamp(0.0, 1.0) as f64 * duration;
    for (is_start, x) in [(true, x_of(trim.start)), (false, x_of(trim.end))] {
        let grip = Rect::from_center_size(egui::pos2(x, strip.center().y), egui::vec2(12.0, rect.height()));
        let response = ui.interact(grip, ui.id().with(("grip", is_start)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
        painter.rect_filled(Rect::from_center_size(grip.center(), egui::vec2(8.0, strip.height())), 3.0, accent);
        if let (true, Some(p)) = (response.dragged(), response.interact_pointer_pos()) {
            if is_start {
                trim.start = time_at(p.x).min(trim.end - 0.1).max(0.0);
            } else {
                trim.end = time_at(p.x).max(trim.start + 0.1).min(duration);
            }
        }
        if response.drag_stopped() {
            player.seek(if is_start { trim.start } else { trim.end }, ctx);
        }
    }
    let click = ui.interact(strip.shrink2(egui::vec2(8.0, 0.0)), ui.id().with("scrub"), Sense::click());
    if let (true, Some(p)) = (click.clicked(), click.interact_pointer_pos()) {
        player.seek(time_at(p.x), ctx);
    }
}

fn load_in_background(path: PathBuf, mip: u32, ctx: &egui::Context) -> Receiver<Result<Loaded, String>> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(load::load(&path, mip));
        ctx.request_repaint();
    });
    rx
}

impl Photo {
    fn upload(&mut self, ctx: &egui::Context) {
        let Some(Ok(img)) = &self.image else { return };
        let Some((frame, _)) = img.frames.get(self.frame) else { return };
        let mut rgba = std::borrow::Cow::Borrowed(frame);
        if self.channel != Channel::All {
            for p in rgba.to_mut().pixels_mut() {
                let v = p[match self.channel {
                    Channel::R => 0,
                    Channel::G => 1,
                    Channel::B => 2,
                    _ => 3,
                }];
                p.0 = [v, v, v, 255];
            }
        }
        // Die Grafikkarte hat eine maximale Texturgröße.
        let max = ctx.input(|i| i.max_texture_side) as u32;
        if rgba.width() > max || rgba.height() > max {
            let s = max as f32 / rgba.width().max(rgba.height()) as f32;
            let (w, h) = ((rgba.width() as f32 * s) as u32, (rgba.height() as f32 * s) as u32);
            rgba = std::borrow::Cow::Owned(image::imageops::thumbnail(&*rgba, w.max(1), h.max(1)));
        }
        let color = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba);
        self.texture = Some(ctx.load_texture("photo", color, TextureOptions::LINEAR));
    }

    /// Bild um 90° drehen, Zeichnungen mitdrehen.
    fn rotate(&mut self, ctx: &egui::Context) {
        let Some(Ok(img)) = &mut self.image else { return };
        let height = img.frames[0].0.height() as f32;
        for (frame, _) in &mut img.frames {
            *frame = image::imageops::rotate90(frame);
        }
        for stroke in self.strokes.iter_mut().chain(self.history.iter_mut().flatten()) {
            for p in &mut stroke.points {
                *p = [height - p[1], p[0]];
            }
        }
        self.transformed = true;
        self.upload(ctx);
    }

    fn flip(&mut self, ctx: &egui::Context) {
        let Some(Ok(img)) = &mut self.image else { return };
        let width = img.frames[0].0.width() as f32;
        for (frame, _) in &mut img.frames {
            image::imageops::flip_horizontal_in_place(frame);
        }
        for stroke in self.strokes.iter_mut().chain(self.history.iter_mut().flatten()) {
            for p in &mut stroke.points {
                p[0] = width - p[0];
            }
        }
        self.transformed = true;
        self.upload(ctx);
    }

    fn undo(&mut self) {
        if let Some(previous) = self.history.pop() {
            self.strokes = previous;
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, lang: Language) {
        let ctx = ui.ctx().clone();
        if let Some(Ok(result)) = self.pending.as_ref().map(|r| r.try_recv()) {
            self.pending = None;
            self.image = Some(result);
            self.frame = 0;
            self.frame_since = Instant::now();
            self.texture = None;
            self.upload(&ctx);
        }
        // Animation weiterschalten.
        if let Some(Ok(img)) = &self.image {
            if img.frames.len() > 1 {
                let delay = img.frames[self.frame].1;
                if self.frame_since.elapsed() >= delay {
                    self.frame = (self.frame + 1) % img.frames.len();
                    self.frame_since = Instant::now();
                    self.upload(&ctx);
                }
                ctx.request_repaint_after(delay.saturating_sub(self.frame_since.elapsed()));
            }
        }

        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let note = |text: &str| {
            painter.text(rect.center(), Align2::CENTER_CENTER, text, egui::FontId::proportional(14.0), ui.visuals().weak_text_color());
        };
        let (frame, tex) = match (&self.image, &self.texture) {
            (Some(Err(e)), _) => return note(e),
            (Some(Ok(img)), Some(tex)) => (&img.frames[self.frame].0, tex),
            _ => return note(lang.tr("Lädt …", "Loading …")),
        };
        let size = egui::vec2(frame.width() as f32, frame.height() as f32);
        let area = rect.shrink2(egui::vec2(48.0, 12.0));
        let fit = (area.width() / size.x).min(area.height() / size.y).min(1.0);
        let mut zoom = self.zoom.unwrap_or(fit);
        if let Some(mouse) = response.hover_pos() {
            let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
            let factor = ctx.input(|i| i.zoom_delta()) * (scroll * 0.005).exp();
            if factor != 1.0 {
                let new = (zoom * factor).clamp(fit.min(0.05), 64.0);
                // Punkt unter der Maus bleibt stehen.
                let from_center = mouse - rect.center() - self.offset;
                self.offset -= from_center * (new / zoom - 1.0);
                zoom = new;
                self.zoom = Some(new);
            }
        }
        self.shown_zoom = zoom;

        // Im Zeichenmodus malt die linke Taste, die mittlere/rechte verschiebt.
        let drawing = self.edit.is_some();
        if !drawing && response.dragged() || response.dragged_by(egui::PointerButton::Middle) || response.dragged_by(egui::PointerButton::Secondary) {
            self.offset += response.drag_delta();
        }
        if !drawing && response.double_clicked() {
            self.zoom = None;
            self.offset = Vec2::ZERO;
        }
        let shown = Rect::from_center_size(rect.center() + self.offset, size * zoom);
        ui::checkerboard(&painter, shown.intersect(rect));
        painter.image(tex.id(), shown, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);

        if let Some(edit) = &self.edit {
            let to_image = |p: Pos2| [(p.x - shown.left()) / zoom, (p.y - shown.top()) / zoom];
            let primary = egui::PointerButton::Primary;
            let pointer = response.interact_pointer_pos().map(to_image);
            if let Some(p) = pointer {
                let pressed = response.drag_started_by(primary) || response.clicked_by(primary);
                if edit.tool == Tool::Eraser {
                    if pressed || response.dragged_by(primary) {
                        let radius = 8.0 / zoom;
                        if self.strokes.iter().any(|s| s.touches(p, radius)) {
                            self.history.push(self.strokes.clone());
                            self.strokes.retain(|s| !s.touches(p, radius));
                        }
                    }
                } else if pressed {
                    // Der Druckpunkt, nicht die Stelle, an der das Ziehen erkannt wurde.
                    let start = ctx.input(|i| i.pointer.press_origin()).map_or(p, to_image);
                    self.history.push(self.strokes.clone());
                    self.strokes.push(Stroke { tool: edit.tool, color: edit.color, width: edit.width / zoom, points: vec![start] });
                    if response.drag_started_by(primary) {
                        self.strokes.last_mut().into_iter().for_each(|s| s.points.push(p));
                    }
                } else if response.dragged_by(primary) {
                    if let Some(stroke) = self.strokes.last_mut() {
                        if stroke.points.last() != Some(&p) {
                            stroke.points.push(p);
                        }
                    }
                }
            }
            if response.hovered() {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            }
        }
        for stroke in &self.strokes {
            let [r, g, b] = stroke.color;
            let color = Color32::from_rgba_unmultiplied(r, g, b, stroke.alpha());
            let width = stroke.line_width() * zoom;
            for line in stroke.outline() {
                let points: Vec<Pos2> = line.iter().map(|p| shown.min + egui::vec2(p[0], p[1]) * zoom).collect();
                if let [only] = points[..] {
                    painter.circle_filled(only, width / 2.0, color);
                } else {
                    painter.add(egui::Shape::line(points, egui::Stroke::new(width, color)));
                }
            }
        }
    }
}

/// Fenster ohne Rahmen: Ränder zum Vergrößern.
fn resize_edges(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let Some(p) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let screen = ctx.screen_rect();
    const M: f32 = 6.0;
    let (w, e) = (p.x < screen.left() + M, p.x > screen.right() - M);
    let (n, s) = (p.y < screen.top() + M, p.y > screen.bottom() - M);
    let (direction, cursor) = match (n, s, w, e) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNorthWest),
        (true, _, _, true) => (D::NorthEast, CursorIcon::ResizeNorthEast),
        (_, true, true, _) => (D::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (D::North, CursorIcon::ResizeNorth),
        (_, true, ..) => (D::South, CursorIcon::ResizeSouth),
        (_, _, true, _) => (D::West, CursorIcon::ResizeWest),
        (_, _, _, true) => (D::East, CursorIcon::ResizeEast),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

impl eframe::App for Viewer {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        ui::clear_color(visuals)
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Im Konverter geänderte Einstellungen übernehmen, sobald das Fenster wieder aktiv ist.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            let settings = Settings::load();
            if settings != self.settings {
                ui::apply_look(ctx, frame, &settings);
                self.lang = settings.language;
                self.settings = settings;
            }
        }
        self.focused = focused;
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty() && !self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm = Some(Action::Close);
        }
        if let Some(done) = self.job.as_ref().and_then(|j| j.done.try_recv().ok()) {
            self.job = None;
            match done {
                Ok(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    if let Some(current) = &self.path {
                        self.siblings = siblings_of(current);
                    }
                    self.say(format!("{} {name}", self.lang.tr("Gespeichert:", "Saved:")));
                }
                Err(e) => self.say(e),
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            self.request(Action::Open(path), ctx);
        }
        self.keyboard(ctx);
        if let Content::Media(player, _) = &mut self.content {
            player.update(ctx);
        }

        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if !fullscreen {
            self.title_bar(ctx);
            self.status_bar(ctx);
        }
        if self.show_info {
            let info = match (&self.content, &self.path) {
                (Content::Photo(p), _) => p.image.as_ref().and_then(|i| i.as_ref().ok()).map(|l| l.info.clone()),
                (Content::Media(player, _), Some(path)) => {
                    let mut info = load::file_info(path);
                    let i = &player.info;
                    info.push((self.lang.tr("Dauer", "Duration").into(), clock(i.duration)));
                    if let Some(v) = &i.video_codec {
                        info.push(("Video".into(), format!("{v}, {:.2} fps", i.fps)));
                    }
                    if let Some(a) = &i.audio_codec {
                        info.push(("Audio".into(), a.clone()));
                    }
                    Some(info)
                }
                _ => None,
            };
            if let Some(info) = info {
                egui::SidePanel::right("info").default_width(250.0).show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (k, v) in info {
                            ui.weak(k);
                            ui.label(v);
                            ui.add_space(4.0);
                        }
                    });
                });
            }
        }

        // Etwas dunkler als die Leisten, mit derselben Deckkraft.
        let visuals = &ctx.style().visuals;
        let gray = if visuals.dark_mode { 10 } else { 232 };
        let background = Color32::from_rgba_unmultiplied(gray, gray, gray, visuals.panel_fill.a());
        let central = egui::CentralPanel::default().frame(egui::Frame::new().fill(background)).show(ctx, |ui| {
            let area = ui.max_rect();
            let lang = self.lang;
            match &mut self.content {
                Content::Photo(p) => p.show(ui, lang),
                Content::Media(player, _) => {
                    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
                    if let (true, Some(tex)) = (player.has_video(), &player.texture) {
                        let size = tex.size_vec2();
                        let scale = (rect.width() / size.x).min(rect.height() / size.y);
                        let shown = Rect::from_center_size(rect.center(), size * scale);
                        ui.painter().image(tex.id(), shown, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
                    } else if !player.has_video() {
                        ui::paint_icon(ui.painter(), rect.center() - egui::vec2(0.0, 30.0), 80.0, Icon::Music, ui.visuals().weak_text_color());
                    }
                    if response.clicked() {
                        let playing = !player.playing();
                        player.set_playing(playing, ui.ctx());
                    }
                }
                Content::Error(e) => {
                    ui.centered_and_justified(|ui| ui.weak(e.as_str()));
                }
                Content::None => {}
            }
            // Blättern an den Seiten.
            let drawing = matches!(&self.content, Content::Photo(p) if p.edit.is_some());
            if self.siblings.len() > 1 && !drawing {
                for (delta, icon, x, name) in [
                    (-1, Icon::Prev, area.left() + 26.0, lang.tr("Vorherige (←)", "Previous (←)")),
                    (1, Icon::Next, area.right() - 26.0, lang.tr("Nächste (→)", "Next (→)")),
                ] {
                    let spot = Rect::from_center_size(egui::pos2(x, area.center().y), Vec2::splat(34.0));
                    let ctx = ui.ctx().clone();
                    if ui.put(spot, |ui: &mut egui::Ui| icon_button(ui, icon, name, false)).clicked() {
                        self.step(delta, &ctx);
                    }
                }
            }
            area
        });
        let area = central.inner;
        self.media_controls(ctx, area);
        self.draw_toolbar(ctx, area);

        if let Some((text, since)) = &self.message {
            if since.elapsed().as_secs() < 4 {
                egui::Area::new(egui::Id::new("message"))
                    .order(egui::Order::Tooltip)
                    .pivot(Align2::CENTER_TOP)
                    .fixed_pos(egui::pos2(area.center().x, area.top() + 12.0))
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(text.as_str()));
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                self.message = None;
            }
        }
        self.confirm_dialog(ctx);
        resize_edges(ctx);
    }
}
