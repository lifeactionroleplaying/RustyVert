//! Das Installer-Fenster im Design des Programms.

use crate::{default_dir, install, tr, Choices, Result};
use eframe::egui;
use rustyvert_core::{Effect, Settings};
use rustyvert_viewer::ui::{self, button, Kind};
use std::sync::mpsc::Receiver;

enum State {
    Form,
    Working(Receiver<std::result::Result<(), String>>),
    Done,
}

struct Setup {
    choices: Choices,
    dir: String,
    launch: bool,
    state: State,
    error: String,
}

pub fn show(english: bool) -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../../assets/icon-256.png")).expect("Icon ist eingebettet").into_rgba8();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 440.0])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(egui::IconData { width: icon.width(), height: icon.height(), rgba: icon.into_raw() }),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("RustyVert Setup", options, Box::new(move |cc| {
        ui::setup(&cc.egui_ctx);
        ui::apply_look(&cc.egui_ctx, cc, &Settings { effect: Effect::Solid, ..Settings::load() });
        let choices = Choices { dir: default_dir(), english, desktop: true, start_menu: true, context_menu: true };
        let dir = choices.dir.display().to_string();
        Ok(Box::new(Setup { choices, dir, launch: true, state: State::Form, error: String::new() }))
    }))
}

impl Setup {
    fn start(&mut self, ctx: &egui::Context) {
        self.choices.dir = self.dir.trim().into();
        let (tx, rx) = std::sync::mpsc::channel();
        let (choices, ctx) = (self.choices.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result: Result<()> = install(&choices);
            let _ = tx.send(result.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        self.error.clear();
        self.state = State::Working(rx);
    }

    fn form(&mut self, ui: &mut egui::Ui) {
        let en = self.choices.english;
        ui.strong(tr(en, "Zielordner", "Destination folder"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.dir).desired_width(ui.available_width() - 130.0).margin(egui::vec2(8.0, 8.0)));
            let browse = tr(en, "Durchsuchen …", "Browse …");
            if button(ui, None, browse, browse, Kind::Normal, false).clicked() {
                if let Some(mut picked) = rfd::FileDialog::new().pick_folder() {
                    if !picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case("RustyVert")) {
                        picked.push("RustyVert");
                    }
                    self.dir = picked.display().to_string();
                }
            }
        });
        ui.add_space(14.0);
        ui.strong(tr(en, "Optionen", "Options"));
        let c = &mut self.choices;
        ui.checkbox(&mut c.desktop, tr(en, "Symbol auf dem Desktop", "Desktop icon"));
        ui.checkbox(&mut c.start_menu, tr(en, "Eintrag im Startmenü", "Start menu entry"));
        ui.checkbox(&mut c.context_menu, tr(en, "Rechtsklick-Menü und \"Öffnen mit\"", "Right-click menu and \"Open with\""));
        ui.checkbox(&mut self.launch, tr(en, "Danach RustyVert starten", "Start RustyVert afterwards"));
    }
}

impl eframe::App for Setup {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let State::Working(rx) = &self.state {
            match rx.try_recv() {
                Ok(Ok(())) => self.state = State::Done,
                Ok(Err(e)) => (self.error, self.state) = (e, State::Form),
                Err(_) => {}
            }
        }
        // Während des Entpackens nicht schließen, sonst bleibt eine halbe Installation.
        if matches!(self.state, State::Working(_)) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let en = self.choices.english;
        egui::TopBottomPanel::bottom("actions").show_separator_line(false).frame(egui::Frame::new().fill(ctx.style().visuals.panel_fill).inner_margin(20)).show(ctx, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.state {
                State::Form => {
                    let text = tr(en, "Installieren", "Install");
                    if button(ui, None, text, text, Kind::Primary, false).clicked() {
                        self.start(ctx);
                    }
                    let text = tr(en, "Abbrechen", "Cancel");
                    if button(ui, None, text, text, Kind::Ghost, false).clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                State::Working(_) => {
                    ui.label(tr(en, "Wird installiert, das dauert einen Moment …", "Installing, this takes a moment …"));
                    ui.spinner();
                }
                State::Done => {
                    let text = tr(en, "Fertig", "Finish");
                    if button(ui, None, text, text, Kind::Primary, false).clicked() {
                        if self.launch {
                            if let Err(e) = std::process::Command::new(self.choices.dir.join("rustyvert.exe")).spawn() {
                                self.error = e.to_string();
                                return;
                            }
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(ctx.style().visuals.panel_fill).inner_margin(20)).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| {
                ui.heading("RustyVert Setup");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(matches!(self.state, State::Form), |ui| {
                        ui.selectable_value(&mut self.choices.english, true, "English");
                        ui.selectable_value(&mut self.choices.english, false, "Deutsch");
                    });
                });
            });
            ui.add_space(8.0);
            match self.state {
                State::Done => {
                    ui.label(tr(en, "Fertig. RustyVert ist installiert.", "Done. RustyVert is installed."));
                }
                _ => {
                    ui.add_enabled_ui(matches!(self.state, State::Form), |ui| self.form(ui));
                }
            }
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.error);
            }
        });
    }
}