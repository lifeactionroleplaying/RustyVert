#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod batch;
mod cutout;
mod settings_page;
mod thumbs;

use batch::Batch;
use eframe::egui::{self, Key, Modifiers};
use rustyvert_cli::{shell, Outcome};
use rustyvert_core::{self as core, DdsFormat, Kind, Language, Options, Settings, Target};
use rustyvert_viewer::ui::{self, button, icon_button, Icon};
use std::path::{Path, PathBuf};

fn icon() -> egui::IconData {
    let icon = image::load_from_memory(include_bytes!("../../assets/icon-256.png")).expect("Icon ist eingebettet").into_rgba8();
    egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() }
}

fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let result = match rustyvert_cli::run() {
        Outcome::Exit(code) => std::process::exit(code),
        Outcome::Viewer(file) => rustyvert_viewer::run(file, icon()),
        Outcome::Converter(files) => converter(files),
    };
    if let Err(e) = result {
        eprintln!("RustyVert: {e}");
        std::process::exit(1);
    }
}

fn converter(files: Vec<PathBuf>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 620.0])
            .with_min_inner_size([760.0, 460.0])
            .with_drag_and_drop(true)
            .with_transparent(true)
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native("RustyVert", options, Box::new(move |cc| Ok(Box::new(App::new(cc, files)))))
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Convert,
    Cutout,
    Settings,
    Help,
}

struct App {
    settings: Settings,
    saved: Settings,
    page: Page,
    cutout: cutout::Cutout,
    files: Vec<PathBuf>,
    target: Target,
    options: Options,
    batch: Option<Batch>,
    thumbs: thumbs::Thumbs,
    registered: bool,
    defaults: settings_page::Defaults,
    show_types: bool,
    /// Zuletzt gewählter Typ im Kachelfenster, für die Anleitung.
    picked: Option<&'static str>,
    /// Ergebnis von "Alle festlegen".
    note: String,
    types_focused: bool,
    focused: bool,
    status: String,
}

impl App {
    fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>) -> Self {
        let settings = Settings::load();
        ui::setup(&cc.egui_ctx);
        ui::apply_look(&cc.egui_ctx, cc, &settings);
        let mut app = Self {
            saved: settings.clone(),
            settings,
            page: Page::Convert,
            cutout: cutout::Cutout::default(),
            files: Vec::new(),
            target: Target::Png,
            options: Options::default(),
            batch: None,
            thumbs: thumbs::Thumbs::new(&cc.egui_ctx),
            registered: shell::is_registered(),
            defaults: settings_page::query_defaults(),
            show_types: false,
            picked: None,
            note: String::new(),
            types_focused: false,
            focused: true,
            status: String::new(),
        };
        app.add_files(files);
        // Die Erkennung startet ffmpeg und soll das Fenster nicht aufhalten.
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            core::media::detect_gpu();
            ctx.request_repaint();
        });
        app
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let known: std::collections::HashSet<&PathBuf> = self.files.iter().collect();
        let new: Vec<_> = core::collect_files(&paths).into_iter().filter(|f| !known.contains(f)).collect();
        self.files.extend(new);
    }

    /// Neue Dateien sollen sichtbar sein.
    fn leave_settings(&mut self) {
        if matches!(self.page, Page::Settings | Page::Help) {
            self.page = Page::Convert;
        }
    }

    fn running(&self) -> bool {
        self.batch.as_ref().is_some_and(Batch::running)
    }

    fn pick_files(&mut self) {
        let exts: Vec<&str> = core::input_exts().collect();
        if let Some(files) = rfd::FileDialog::new().add_filter("Medien / Media", &exts).pick_files() {
            self.leave_settings();
            self.add_files(files);
        }
    }

    fn pick_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.leave_settings();
            self.add_files(vec![dir]);
        }
    }

    /// Ziele, die mindestens eine Datei der Liste braucht.
    fn targets(&self) -> Vec<Target> {
        // Je Endung nur einmal fragen.
        let mut exts: Vec<String> = self.files.iter().map(|f| core::ext_of(f)).collect();
        exts.sort();
        exts.dedup();
        let per_ext: Vec<_> = exts.iter().map(|e| core::targets_for(Path::new(&format!("x.{e}")))).collect();
        Target::ALL.iter().copied().filter(|t| per_ext.iter().any(|ts| ts.contains(t))).collect()
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.files.is_empty() || self.running() {
            return;
        }
        let files: Vec<_> = self.files.iter().filter(|f| core::targets_for(f).contains(&self.target)).cloned().collect();
        let options = Options { hardware: self.settings.hardware, ..self.options.clone() };
        let (target, out_dir) = (self.target, self.settings.output_dir.clone());
        self.batch = Some(Batch::start(files, self.settings.jobs, ctx, move |file, cancel, progress| {
            core::convert_with(file, target, &options, out_dir.as_deref(), cancel, progress)
        }));
    }

    fn rail(&mut self, ctx: &egui::Context) {
        let lang = self.settings.language;
        egui::SidePanel::left("rail").resizable(false).exact_width(52.0).show(ctx, |ui| {
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                if icon_button(ui, Icon::Convert, lang.tr("Konvertieren", "Convert"), self.page == Page::Convert).clicked() {
                    self.page = Page::Convert;
                }
                if icon_button(ui, Icon::Cutout, lang.tr("Hintergrund entfernen", "Remove background"), self.page == Page::Cutout).clicked() {
                    self.page = Page::Cutout;
                }
                if icon_button(ui, Icon::Plus, lang.tr("Dateien hinzufügen (Strg+O)", "Add files (Ctrl+O)"), false).clicked() {
                    self.pick_files();
                }
                if icon_button(ui, Icon::Folder, lang.tr("Ordner hinzufügen", "Add folder"), false).clicked() {
                    self.pick_folder();
                }
                ui.add_enabled_ui(!self.files.is_empty() && !self.running(), |ui| {
                    if icon_button(ui, Icon::Trash, lang.tr("Liste leeren", "Clear list"), false).clicked() {
                        self.files.clear();
                        self.batch = None;
                        self.cutout = cutout::Cutout::default();
                    }
                });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    if icon_button(ui, Icon::Gear, lang.tr("Einstellungen", "Settings"), self.page == Page::Settings).clicked() {
                        self.page = if self.page == Page::Settings { Page::Convert } else { Page::Settings };
                    }
                    if icon_button(ui, Icon::Help, lang.tr("Hilfe", "Help"), self.page == Page::Help).clicked() {
                        self.page = if self.page == Page::Help { Page::Convert } else { Page::Help };
                    }
                });
            });
        });
    }

    /// Rechte Spalte: Format, Optionen, Konvertieren.
    fn output_panel(&mut self, ctx: &egui::Context) {
        let lang = self.settings.language;
        let targets = self.targets();
        if !targets.contains(&self.target) {
            self.target = targets.first().copied().unwrap_or(Target::Png);
        }
        let frame = egui::Frame::new().fill(ui::side_fill(&ctx.style().visuals)).inner_margin(16);
        egui::SidePanel::right("output").resizable(false).exact_width(290.0).frame(frame).show(ctx, |ui| {
            ui.strong(lang.tr("Ausgabe", "Output"));
            ui.add_space(6.0);
            let running = self.running();
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!self.files.is_empty(), |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    if running {
                        if button(ui, Some(Icon::Close), lang.tr("Abbrechen", "Cancel"), "cancel", ui::Kind::Normal, false).clicked() {
                            if let Some(b) = &self.batch {
                                b.cancel();
                            }
                        }
                    } else if button(ui, Some(Icon::Convert), lang.tr("Konvertieren", "Convert"), "convert", ui::Kind::Primary, false).clicked() {
                        self.start(ctx);
                    }
                });
                if let Some(batch) = &self.batch {
                    let text = format!("{} / {}", batch.done(), batch.total);
                    ui.add(egui::ProgressBar::new(batch.fraction()).text(text));
                    if !batch.errors.is_empty() {
                        egui::ScrollArea::vertical().id_salt("errors").max_height(100.0).show(ui, |ui| {
                            for e in &batch.errors {
                                ui.colored_label(ui.visuals().error_fg_color, e);
                            }
                        });
                    }
                }
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_enabled_ui(!running && !self.files.is_empty(), |ui| {
                        egui::ScrollArea::vertical().id_salt("options").show(ui, |ui| self.options_ui(ui, lang, &targets));
                    });
                });
            });
        });
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, lang: Language, targets: &[Target]) {
        let target = self.target;
        let video_files = self.files.iter().any(|f| core::kind_of(f) == Some(Kind::Video));
        let image_files = self.files.iter().any(|f| core::kind_of(f) == Some(Kind::Image));
        let video = matches!(target, Target::Mp4 | Target::Mkv | Target::Mov | Target::Webm | Target::Avi | Target::Wmv | Target::Gif)
            && (video_files || target != Target::Gif);
        let audio = matches!(target, Target::Mp3 | Target::M4a | Target::Aac | Target::Ogg | Target::Opus | Target::Wma);
        let o = &mut self.options;
        egui::Grid::new("output").num_columns(2).spacing([12.0, 10.0]).min_col_width(90.0).show(ui, |ui| {
            ui.label("Format");
            egui::ComboBox::from_id_salt("target").selected_text(target.ext().to_uppercase()).show_ui(ui, |ui| {
                for &t in targets {
                    ui.selectable_value(&mut self.target, t, t.ext().to_uppercase());
                }
            });
            ui.end_row();

            if matches!(target, Target::Mp4 | Target::Mkv | Target::Mov) {
                ui.label("Codec");
                egui::ComboBox::from_id_salt("codec").selected_text(if o.h265 { "H.265" } else { "H.264" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut o.h265, false, "H.264");
                    ui.selectable_value(&mut o.h265, true, "H.265");
                });
                ui.end_row();

                ui.label(lang.tr("Grafikkarte", "Graphics card"));
                hardware_ui(ui, lang, &mut self.settings.hardware);
                ui.end_row();
            }
            if matches!(target, Target::Mp4 | Target::Mkv | Target::Mov | Target::Webm) {
                ui.label("CRF").on_hover_text(lang.tr("Kleiner = bessere Qualität", "Lower = better quality"));
                ui.add(egui::Slider::new(&mut o.crf, 14..=40));
                ui.end_row();
            }
            if video && (video_files || image_files) {
                ui.label(lang.tr("Auflösung", "Resolution"));
                let name = |h: Option<u32>| h.map_or("Original".to_string(), |h| format!("{h}p"));
                egui::ComboBox::from_id_salt("height").selected_text(name(o.max_height)).show_ui(ui, |ui| {
                    for h in [None, Some(2160), Some(1440), Some(1080), Some(720), Some(480)] {
                        ui.selectable_value(&mut o.max_height, h, name(h));
                    }
                });
                ui.end_row();

                ui.label("FPS");
                let name = |f: Option<u32>| f.map_or("Original".to_string(), |f| f.to_string());
                egui::ComboBox::from_id_salt("fps").selected_text(name(o.fps)).show_ui(ui, |ui| {
                    for f in [None, Some(60), Some(30), Some(24), Some(15)] {
                        ui.selectable_value(&mut o.fps, f, name(f));
                    }
                });
                ui.end_row();
            }
            if audio || (video && target != Target::Gif) {
                ui.label("Audio");
                egui::ComboBox::from_id_salt("abr").selected_text(format!("{} kbit/s", o.audio_kbps)).show_ui(ui, |ui| {
                    for k in [320, 256, 192, 128, 96] {
                        ui.selectable_value(&mut o.audio_kbps, k, format!("{k} kbit/s"));
                    }
                });
                ui.end_row();
            }
            if audio || matches!(target, Target::Wav | Target::Flac | Target::Aiff) {
                ui.label("Samplerate");
                let name = |r: Option<u32>| r.map_or("Original".to_string(), |r| format!("{r} Hz"));
                egui::ComboBox::from_id_salt("rate").selected_text(name(o.sample_rate)).show_ui(ui, |ui| {
                    for r in [None, Some(48000), Some(44100), Some(22050)] {
                        ui.selectable_value(&mut o.sample_rate, r, name(r));
                    }
                });
                ui.end_row();
            }

            if target == Target::Dds {
                ui.label(lang.tr("Kompression", "Compression"));
                ui.horizontal(|ui| {
                    for (f, name) in [(DdsFormat::Bc1, "BC1"), (DdsFormat::Bc3, "BC3"), (DdsFormat::Bc7, "BC7")] {
                        ui.selectable_value(&mut o.dds, f, name);
                    }
                });
                ui.end_row();
                ui.label("Mipmaps");
                ui.checkbox(&mut o.mipmaps, "");
                ui.end_row();
            }
            ui.label(lang.tr("Metadaten", "Metadata"));
            ui.checkbox(&mut o.keep_metadata, lang.tr("behalten", "keep"));
            ui.end_row();

            ui.label(lang.tr("Ordner", "Folder"));
            output_dir_ui(ui, lang, &mut self.settings.output_dir);
            ui.end_row();
        });
    }

    fn list_ui(&mut self, ui: &mut egui::Ui) {
        let lang = self.settings.language;
        if self.files.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.38);
                if button(ui, Some(Icon::Plus), lang.tr("Dateien öffnen", "Open files"), "open", ui::Kind::Normal, false).clicked() {
                    self.pick_files();
                }
                ui.add_space(8.0);
                ui.weak(lang.tr("oder Dateien hier ablegen", "or drop them anywhere"));
            });
            return;
        }
        let mut remove = None;
        let running = self.running();
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 52.0, self.files.len(), |ui, range| {
            for i in range {
                let path = &self.files[i];
                ui.allocate_ui(egui::vec2(ui.available_width(), 52.0), |ui| {
                    ui.horizontal_centered(|ui| {
                        self.thumbs.show(ui, path);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled_ui(!running, |ui| {
                                if icon_button(ui, Icon::Close, lang.tr("Entfernen", "Remove"), false).clicked() {
                                    remove = Some(i);
                                }
                            });
                            if icon_button(ui, Icon::Eye, lang.tr("Ansehen", "View"), false).clicked() {
                                let spawned = std::env::current_exe()
                                    .and_then(|exe| std::process::Command::new(exe).arg("open").arg(path).spawn());
                                if let Err(e) = spawned {
                                    self.status = e.to_string();
                                }
                            }
                            ui.weak(self.thumbs.size(path));
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(egui::Label::new(name).truncate()).on_hover_text(path.display().to_string());
                            });
                        });
                    });
                });
            }
        });
        if let Some(i) = remove {
            self.files.remove(i);
        }
    }
}

fn hardware_ui(ui: &mut egui::Ui, lang: Language, on: &mut bool) {
    match core::media::detected_gpu() {
        Some(Some(gpu)) => {
            ui.checkbox(on, gpu.name());
        }
        Some(None) => {
            ui.weak(lang.tr("nicht verfügbar", "not available"));
        }
        None => {
            ui.spinner();
        }
    }
}

fn output_dir_ui(ui: &mut egui::Ui, lang: Language, dir: &mut Option<PathBuf>) {
    ui.horizontal(|ui| {
        let text = match dir {
            Some(d) => d.file_name().unwrap_or(d.as_os_str()).to_string_lossy().into_owned(),
            None => lang.tr("wie Original", "as source").to_string(),
        };
        if ui.button(text).clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                *dir = Some(d);
            }
        }
        if dir.is_some() && ui.button("×").clicked() {
            *dir = None;
        }
    });
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        ui::clear_color(visuals)
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(batch) = &mut self.batch {
            batch.poll();
        }
        // Standard-Apps neu lesen, wenn man aus den Windows-Einstellungen zurückkommt.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused {
            self.defaults = settings_page::query_defaults();
        }
        self.focused = focused;
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            self.leave_settings();
            self.add_files(dropped);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
            self.pick_files();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) && self.page == Page::Convert {
            self.start(ctx);
        }

        self.rail(ctx);
        match self.page {
            Page::Convert => self.output_panel(ctx),
            Page::Cutout => self.cutout_panel(ctx),
            Page::Settings | Page::Help => {}
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            match self.page {
                Page::Convert => self.list_ui(ui),
                Page::Cutout => {
                    let images = self.images();
                    if images.is_empty() {
                        self.list_ui(ui);
                    } else {
                        self.cutout.preview(ui, &images, self.settings.language);
                    }
                }
                Page::Settings => self.settings_ui(ui),
                Page::Help => self.help_ui(ui),
            }
            if !self.status.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.status);
            }
        });

        self.types_window(ctx);

        if self.settings != self.saved {
            ui::apply_look(ctx, frame, &self.settings);
            // Menütexte folgen der Sprache.
            if self.settings.language != self.saved.language && self.registered {
                self.status = shell::register(self.settings.language).err().map(|e| format!("{e:#}")).unwrap_or_default();
            }
            self.settings.save();
            self.saved = self.settings.clone();
        }
    }
}
