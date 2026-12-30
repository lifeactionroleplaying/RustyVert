//! Einstellungsseite in Karten und das Kachelfenster "Standard-App je Dateityp".

use crate::{hardware_ui, output_dir_ui, App};
use eframe::egui::{self, Align, Layout};
use rustyvert_cli::shell;
use rustyvert_core::{self as core, Effect, Kind, Language, Theme};
use rustyvert_viewer::ui::{self, button, paint_icon, Icon};

/// Je Typ: Name der aktuellen Standard-App und ob es RustyVert ist.
pub type Defaults = Vec<(&'static str, Option<String>, bool)>;

pub fn query_defaults() -> Defaults {
    core::input_exts()
        .map(|ext| {
            let (name, ours) = shell::default_app(ext);
            (ext, name, ours)
        })
        .collect()
}
fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(14.0);
    ui.strong(title);
    let v = ui.visuals();
    egui::Frame::new()
        .fill(v.widgets.inactive.weak_bg_fill)
        .stroke(v.widgets.noninteractive.bg_stroke)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// Beschriftung links, Bedienelemente rechts (also in umgekehrter Reihenfolge hinzufügen).
fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    let height = if hint.is_empty() { 40.0 } else { 48.0 };
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(height);
        add(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(if hint.is_empty() { 11.0 } else { 6.0 });
                ui.add(egui::Label::new(label).truncate());
                if !hint.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(hint).small().weak()).truncate());
                }
            });
        });
    });
}

fn choices<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    for &(option, name) in options.iter().rev() {
        ui.selectable_value(value, option, name);
    }
}

impl App {
    pub fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let lang = self.settings.language;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(680.0);
            ui.heading(lang.tr("Einstellungen", "Settings"));
            let s = &mut self.settings;
            card(ui, lang.tr("Darstellung", "Appearance"), |ui| {
                row(ui, lang.tr("Design", "Theme"), "", |ui| {
                    choices(ui, &mut s.theme, &[(Theme::Dark, lang.tr("Dunkel", "Dark")), (Theme::Light, lang.tr("Hell", "Light")), (Theme::System, "System")]);
                });
                row(ui, lang.tr("Fensterstil", "Window style"), "", |ui| {
                    choices(ui, &mut s.effect, &[(Effect::Solid, lang.tr("Deckend", "Solid")), (Effect::Translucent, lang.tr("Transparent", "Translucent")), (Effect::Mica, "Mica"), (Effect::Acrylic, "Acrylic")]);
                });
                if s.effect != Effect::Solid {
                    row(ui, lang.tr("Deckkraft", "Opacity"), "", |ui| {
                        ui.add(egui::Slider::new(&mut s.opacity, 0.2..=1.0).show_value(false));
                    });
                }
                row(ui, lang.tr("Sprache", "Language"), "", |ui| {
                    choices(ui, &mut s.language, &[(Language::De, "Deutsch"), (Language::En, "English")]);
                });
            });
            card(ui, lang.tr("Konvertieren", "Converting"), |ui| {
                row(ui, lang.tr("Ausgabeordner", "Output folder"), "", |ui| output_dir_ui(ui, lang, &mut s.output_dir));
                row(ui, lang.tr("Gleichzeitige Dateien", "Files at once"), "", |ui| {
                    ui.add(egui::Slider::new(&mut s.jobs, 1..=16));
                });
                row(ui, lang.tr("Videos mit Grafikkarte", "Videos on graphics card"), lang.tr("schneller, Datei etwas größer", "faster, slightly larger files"), |ui| hardware_ui(ui, lang, &mut s.hardware));
            });
            card(ui, "Windows", |ui| {
                let hint = lang.tr("Rechtsklick-Menü und \"Öffnen mit\"", "Right-click menu and \"Open with\"");
                row(ui, lang.tr("Kontextmenü", "Context menu"), hint, |ui| {
                    let mut result = None;
                    if self.registered {
                        if ui.button(lang.tr("Entfernen", "Remove")).clicked() {
                            result = Some(shell::unregister());
                        }
                        if ui.button(lang.tr("Neu eintragen", "Reinstall")).clicked() {
                            result = Some(shell::register(lang));
                        }
                    } else if ui.button(lang.tr("Installieren", "Install")).clicked() {
                        result = Some(shell::register(lang));
                    }
                    if let Some(result) = result {
                        self.status = result.err().map(|e| format!("{e:#}")).unwrap_or_default();
                        self.registered = shell::is_registered();
                    }
                });
            });
            self.default_apps_ui(ui, lang);
        });
    }

    fn default_apps_ui(&mut self, ui: &mut egui::Ui, lang: Language) {
        card(ui, lang.tr("Standard-App", "Default app"), |ui| {
            let ours = self.defaults.iter().filter(|d| d.2).count();
            let count = format!("{ours} / {} {}", self.defaults.len(), lang.tr("Dateitypen öffnet RustyVert", "file types open with RustyVert"));
            row(ui, &count, lang.tr("Schon gewählte Apps schützt Windows, die stellst du einzeln um.", "Windows protects apps already chosen; switch those one by one."), |ui| {
                let single = lang.tr("Einzeln wählen …", "Choose one by one …");
                if button(ui, None, single, single, ui::Kind::Normal, false).clicked() {
                    self.defaults = query_defaults();
                    self.show_types = true;
                }
                let all = lang.tr("Alle festlegen", "Set all");
                if button(ui, None, all, all, ui::Kind::Primary, false).clicked() {
                    self.set_all_defaults(lang);
                }
            });
            if !self.note.is_empty() {
                ui.label(&self.note);
                ui.add_space(4.0);
            }
        });
    }

    fn set_all_defaults(&mut self, lang: Language) {
        let before = self.defaults.iter().filter(|d| d.2).count();
        let result = if self.registered { Ok(()) } else { shell::register(lang) };
        self.status = result.and_then(|()| shell::set_default_where_free()).err().map(|e| format!("{e:#}")).unwrap_or_default();
        self.registered = shell::is_registered();
        self.defaults = query_defaults();
        let ours = self.defaults.iter().filter(|d| d.2).count();
        let (new, rest) = (ours.saturating_sub(before), self.defaults.len() - ours);
        self.note = match lang {
            Language::De => format!("{new} Dateitypen neu festgelegt. {rest} schützt Windows, die stellst du unter \"Einzeln wählen\" um."),
            Language::En => format!("{new} file types newly set. Windows protects {rest}; switch those under \"Choose one by one\"."),
        };
    }

    pub fn help_ui(&mut self, ui: &mut egui::Ui) {
        let lang = self.settings.language;
        let entries = [
            (Icon::Convert, lang.tr("Konvertieren", "Convert"), lang.tr("Bilder, Videos und Audio in andere Formate umwandeln. Dateien hineinziehen, rechts das Format wählen und auf \"Konvertieren\" klicken. Originale werden nie überschrieben.", "Turn images, videos and audio into other formats. Drop files in, pick the format on the right and click \"Convert\". Originals are never overwritten.")),
            (Icon::Cutout, lang.tr("Hintergrund entfernen", "Remove background"), lang.tr("Stellt Motive auf Fotos frei, auch mehrere auf einmal. Vorher/Nachher vergleichen, Kante weichzeichnen oder eine Hintergrundfarbe wählen. Läuft ohne Internet.", "Cuts out the subject of photos, also in batches. Compare before and after, feather the edge or pick a background colour. Works offline.")),
            (Icon::Plus, lang.tr("Dateien hinzufügen (Strg+O)", "Add files (Ctrl+O)"), lang.tr("Einzelne Dateien zur Liste hinzufügen.", "Add single files to the list.")),
            (Icon::Folder, lang.tr("Ordner hinzufügen", "Add folder"), lang.tr("Alle passenden Dateien eines Ordners hinzufügen.", "Add all supported files of a folder.")),
            (Icon::Trash, lang.tr("Liste leeren", "Clear list"), lang.tr("Entfernt alle Einträge aus der Liste. Die Dateien selbst bleiben erhalten.", "Removes all entries from the list. The files themselves are kept.")),
            (Icon::Eye, lang.tr("Ansehen (in der Liste)", "View (in the list)"), lang.tr("Öffnet die Datei im Viewer: zoomen, drehen, auf Fotos zeichnen, Videos abspielen und schneiden.", "Opens the file in the viewer: zoom, rotate, draw on photos, play and trim videos.")),
            (Icon::Gear, lang.tr("Einstellungen", "Settings"), lang.tr("Aussehen, Sprache, Ausgabeordner, Kontextmenü und Standard-App.", "Appearance, language, output folder, context menu and default app.")),
        ];
        egui::ScrollArea::vertical().id_salt("help").auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(680.0);
            ui.heading(lang.tr("Hilfe", "Help"));
            for (icon, name, text) in entries {
                ui.add_space(12.0);
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(32.0, 24.0), egui::Sense::hover());
                    paint_icon(ui.painter(), rect.center(), 18.0, icon, ui.visuals().text_color());
                    ui.vertical(|ui| {
                        ui.strong(name);
                        ui.add(egui::Label::new(text).wrap());
                    });
                });
            }
        });
    }

    /// Eigenes Fenster mit einer Kachel je Dateityp.
    pub fn types_window(&mut self, ctx: &egui::Context) {
        if !self.show_types {
            return;
        }
        let lang = self.settings.language;
        let builder = egui::ViewportBuilder::default()
            .with_title(lang.tr("RustyVert – Standard-App", "RustyVert – Default app"))
            .with_inner_size([760.0, 580.0])
            .with_min_inner_size([420.0, 300.0]);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("types"), builder, |ctx, _| {
            let mut choose = None;
            // Zurück aus den Windows-Einstellungen: neu lesen.
            let focused = ctx.input(|i| i.focused);
            if focused && !self.types_focused {
                self.defaults = query_defaults();
            }
            self.types_focused = focused;
            let v = ctx.style().visuals.clone();
            let frame = egui::Frame::new().fill(v.window_fill.to_opaque()).inner_margin(16);
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                // Windows lässt Programme die Standard-App nicht selbst setzen; das geht nur auf seiner Seite.
                match &self.picked {
                    Some(ext) => ui.strong(format!("{} .{ext} {}", lang.tr("Jetzt in den Windows-Einstellungen: auf", "Now in Windows settings: click"), lang.tr("klicken und RustyVert wählen.", "and choose RustyVert."))),
                    None => ui.label(lang.tr("\"Festlegen\" öffnet die Windows-Einstellungen; dort den Typ anklicken und RustyVert wählen.", "\"Set\" opens Windows settings; click the type there and choose RustyVert.")),
                };
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for (kind, title) in [(Kind::Image, lang.tr("Bilder", "Images")), (Kind::Video, "Videos"), (Kind::Audio, "Audio")] {
                        ui.add_space(6.0);
                        ui.strong(title);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                            for (ext, name, ours) in &self.defaults {
                                if core::kind_of(std::path::Path::new(&format!("x.{ext}"))) == Some(kind) && tile(ui, lang, ext, name.as_deref(), *ours) {
                                    choose = Some(*ext);
                                }
                            }
                        });
                    }
                });
            });
            if let Some(ext) = choose {
                if !self.registered {
                    self.status = shell::register(lang).err().map(|e| format!("{e:#}")).unwrap_or_default();
                    self.registered = shell::is_registered();
                }
                self.picked = Some(ext);
                if let Err(e) = shell::open_default_apps() {
                    self.status = e.to_string();
                }
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                self.show_types = false;
            }
        });
    }
}

/// Eine Kachel; `true`, wenn "Festlegen" geklickt wurde.
fn tile(ui: &mut egui::Ui, lang: Language, ext: &str, app: Option<&str>, ours: bool) -> bool {
    let mut clicked = false;
    ui.allocate_ui_with_layout(egui::vec2(164.0, 112.0), Layout::top_down(Align::Center), |ui| {
        let v = ui.visuals();
        let stroke = if ours { egui::Stroke::new(1.5_f32, v.selection.bg_fill) } else { v.widgets.noninteractive.bg_stroke };
        egui::Frame::new().fill(v.widgets.inactive.weak_bg_fill).stroke(stroke).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.set_width(142.0);
            ui.set_height(90.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(ext.to_uppercase()).size(20.0).strong());
                ui.add(egui::Label::new(egui::RichText::new(if ours { "RustyVert" } else { app.unwrap_or("–") }).small().weak()).truncate());
                ui.add_space(4.0);
                if ours {
                    ui.label(lang.tr("✔ Standard", "✔ Default"));
                } else {
                    let text = lang.tr("Festlegen", "Set");
                    let name = format!("{} .{ext}", lang.tr("Als Standard festlegen", "Set as default"));
                    clicked = button(ui, None, text, &name, ui::Kind::Normal, false).on_hover_text(name.as_str()).clicked();
                }
            });
        });
    });
    clicked
}