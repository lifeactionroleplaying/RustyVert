//! Gemeinsames Aussehen (Design D) und gezeichnete Icons für Programm und Viewer.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, Visuals, WidgetInfo, WidgetType,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rustyvert_core::{Effect, Settings, Theme};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};

pub fn setup(ctx: &egui::Context) {
    // Windows-Schrift, falls vorhanden; die egui-Schriften bleiben als Fallback.
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    if let Ok(bytes) = std::fs::read(format!(r"{windir}\Fonts\segoeui.ttf")) {
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), std::sync::Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
        ctx.set_fonts(fonts);
    }
    ctx.all_styles_mut(|s| {
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.interaction.selectable_labels = false;
    });
}

/// Hell/Dunkel und Fensterstil anwenden; sofort wirksam.
pub fn apply_look(ctx: &egui::Context, window: &impl HasWindowHandle, s: &Settings) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(Visuals::dark(), [18, 26, 46], Color32::WHITE, Color32::BLACK, s));
    ctx.set_visuals_of(egui::Theme::Light, visuals(Visuals::light(), [251, 242, 214], Color32::BLACK, Color32::WHITE, s));
    ctx.all_styles_mut(|style| style.visuals.slider_trailing_fill = true);
    ctx.set_theme(match s.theme {
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
        Theme::System => egui::ThemePreference::System,
    });
    set_backdrop(window, s.effect);
    ctx.request_repaint();
}

/// Mica/Acrylic zeichnet Windows selbst hinter dem durchsichtigen Fenster (ab Windows 11 22H2).
fn set_backdrop(window: &impl HasWindowHandle, effect: Effect) {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let backdrop = match effect {
        Effect::Mica => DWMSBT_MAINWINDOW,
        Effect::Acrylic => DWMSBT_TRANSIENTWINDOW,
        Effect::Solid | Effect::Translucent => DWMSBT_NONE,
    };
    // SAFETY: gültiges Fensterhandle, Zeiger und Größe passen zum Attribut.
    unsafe {
        // Ältere Windows-Versionen lehnen die Attribute ab; dann bleibt es bei einfacher Transparenz.
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const backdrop).cast(), size_of_val(&backdrop) as u32);
        let corners = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), size_of_val(&corners) as u32);
    }
}

/// Deckkraft der Fensterfläche.
fn alpha(s: &Settings) -> f32 {
    let opacity = s.opacity.clamp(0.2, 1.0);
    match s.effect {
        Effect::Solid => 1.0,
        Effect::Translucent => opacity,
        // Der Systemhintergrund ist selbst schon getönt.
        Effect::Mica | Effect::Acrylic => opacity * 0.8,
    }
}

fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

fn visuals(mut v: Visuals, [bg, surface, line]: [u8; 3], accent: Color32, on_accent: Color32, s: &Settings) -> Visuals {
    let gray = Color32::from_gray;
    let dark = bg < 128;
    let a = alpha(s);
    let radius = 4;
    v.panel_fill = with_alpha(gray(bg), a);
    // Menüs und Dialoge bleiben gut lesbar.
    v.window_fill = with_alpha(gray(surface), a.max(0.94));
    v.faint_bg_color = with_alpha(gray(surface), a * 0.6);
    v.extreme_bg_color = gray(if dark { 12 } else { 255 });
    v.window_corner_radius = CornerRadius::same(radius + 4);
    for (w, fill) in [
        (&mut v.widgets.noninteractive, bg),
        (&mut v.widgets.inactive, surface),
        (&mut v.widgets.hovered, if dark { 40 } else { 228 }),
        (&mut v.widgets.active, if dark { 52 } else { 214 }),
        (&mut v.widgets.open, surface),
    ] {
        w.corner_radius = CornerRadius::same(radius);
        // bg_fill färbt Regler-Schienen und Häkchen-Kästen, muss sich vom Panel abheben.
        w.bg_fill = gray(if dark { fill.max(56) } else { fill.min(205) });
        w.weak_bg_fill = gray(fill);
        w.bg_stroke = Stroke::new(1.0_f32, gray(line));
        w.fg_stroke.color = accent;
    }
    v.widgets.noninteractive.fg_stroke.color = if dark { gray(230) } else { gray(25) };
    v.selection.bg_fill = accent;
    v.selection.stroke = Stroke::new(1.0_f32, on_accent);
    v.hyperlink_color = accent;
    v
}

/// Fläche für Seitenspalten: hebt sich vom Hintergrund ab, ohne den Effekt zu verdecken.
pub fn side_fill(v: &Visuals) -> Color32 {
    let base = if v.dark_mode { 26 } else { 242 };
    with_alpha(Color32::from_gray(base), v.panel_fill.a() as f32 / 255.0)
}

/// Hintergrundfarbe des Fensters vor dem ersten Panel: durchsichtig, außer bei deckendem Stil.
pub fn clear_color(v: &Visuals) -> [f32; 4] {
    if v.panel_fill.a() == 255 {
        v.panel_fill.to_normalized_gamma_f32()
    } else {
        [0.0; 4]
    }
}

pub fn file_size(bytes: u64) -> String {
    match bytes {
        0..=1_048_575 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
/// Schachbrett als Zeichen für Durchsichtigkeit.
pub fn checkerboard(painter: &egui::Painter, area: Rect) {
    if !area.is_positive() {
        return;
    }
    const CELL: f32 = 10.0;
    painter.rect_filled(area, 0.0, Color32::from_gray(90));
    let (cols, rows) = ((area.width() / CELL).ceil() as i32, (area.height() / CELL).ceil() as i32);
    for y in 0..rows {
        for x in (y % 2..cols).step_by(2) {
            let min = area.min + Vec2::new(x as f32 * CELL, y as f32 * CELL);
            painter.rect_filled(Rect::from_min_size(min, Vec2::splat(CELL)).intersect(area), 0.0, Color32::from_gray(120));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Back,
    Forward,
    Volume,
    Mute,
    Loop,
    Scissors,
    Pen,
    Marker,
    Square,
    Arrow,
    Eraser,
    Undo,
    Trash,
    Convert,
    Save,
    Rotate,
    Flip,
    Info,
    Fit,
    Fullscreen,
    Minimize,
    Maximize,
    Close,
    Plus,
    Folder,
    Gear,
    Prev,
    Next,
    Eye,
    Music,
    Cutout,
    Help,
}

/// Linienzüge in einem 24×24-Raster.
fn paths(icon: Icon) -> &'static [&'static [(f32, f32)]] {
    use Icon::*;
    match icon {
        Play => &[&[(8., 5.), (19., 12.), (8., 19.), (8., 5.)]],
        Pause => &[&[(8., 5.), (8., 19.)], &[(16., 5.), (16., 19.)]],
        Back => &[&[(8., 4.), (4., 8.), (8., 12.)], &[(4., 8.), (14., 8.), (18., 10.), (20., 14.), (18., 18.), (14., 20.), (9., 20.)]],
        Forward => &[&[(16., 4.), (20., 8.), (16., 12.)], &[(20., 8.), (10., 8.), (6., 10.), (4., 14.), (6., 18.), (10., 20.), (15., 20.)]],
        Volume => &[&[(4., 9.), (8., 9.), (13., 5.), (13., 19.), (8., 15.), (4., 15.), (4., 9.)], &[(16., 9.), (18., 12.), (16., 15.)], &[(19., 6.), (22., 12.), (19., 18.)]],
        Mute => &[&[(4., 9.), (8., 9.), (13., 5.), (13., 19.), (8., 15.), (4., 15.), (4., 9.)], &[(16., 9.), (22., 15.)], &[(22., 9.), (16., 15.)]],
        Loop => &[&[(4., 12.), (4., 9.), (7., 6.), (19., 6.)], &[(16., 3.), (19., 6.), (16., 9.)], &[(20., 12.), (20., 15.), (17., 18.), (5., 18.)], &[(8., 15.), (5., 18.), (8., 21.)]],
        Scissors => &[&[(9.00, 6.00), (8.77, 7.15), (8.12, 8.12), (7.15, 8.77), (6.00, 9.00), (4.85, 8.77), (3.88, 8.12), (3.23, 7.15), (3.00, 6.00), (3.23, 4.85), (3.88, 3.88), (4.85, 3.23), (6.00, 3.00), (7.15, 3.23), (8.12, 3.88), (8.77, 4.85), (9.00, 6.00)], &[(9.00, 18.00), (8.77, 19.15), (8.12, 20.12), (7.15, 20.77), (6.00, 21.00), (4.85, 20.77), (3.88, 20.12), (3.23, 19.15), (3.00, 18.00), (3.23, 16.85), (3.88, 15.88), (4.85, 15.23), (6.00, 15.00), (7.15, 15.23), (8.12, 15.88), (8.77, 16.85), (9.00, 18.00)], &[(8.12, 8.12), (12., 12.)], &[(20., 4.), (8.12, 15.88)], &[(14.8, 14.8), (20., 20.)]],
        Pen => &[&[(4., 20.), (5., 15.), (16., 4.), (20., 8.), (9., 19.), (4., 20.)], &[(14., 6.), (18., 10.)]],
        Marker => &[&[(9., 13.), (17., 3.), (21., 7.), (11., 15.), (9., 13.)], &[(9., 13.), (6., 18.), (11., 15.)], &[(3., 21.), (21., 21.)]],
        Square => &[&[(5., 5.), (19., 5.), (19., 19.), (5., 19.), (5., 5.)]],
        Arrow => &[&[(5., 19.), (19., 5.)], &[(9., 5.), (19., 5.), (19., 15.)]],
        Eraser => &[&[(8., 20.), (3., 15.), (13., 4.), (21., 11.), (13., 20.), (8., 20.)], &[(8., 10.), (16., 16.)], &[(8., 20.), (21., 20.)]],
        Undo => &[&[(9., 6.), (4., 11.), (9., 16.)], &[(4., 11.), (15., 11.), (19., 13.), (20., 16.), (19., 19.), (15., 20.)]],
        Trash => &[&[(4., 7.), (20., 7.)], &[(9., 7.), (9., 4.), (15., 4.), (15., 7.)], &[(6., 7.), (7., 20.), (17., 20.), (18., 7.)]],
        Convert => &[&[(4., 10.), (6., 6.), (11., 4.), (16., 5.), (19., 8.)], &[(20., 3.), (19., 8.), (14., 8.)], &[(20., 14.), (18., 18.), (13., 20.), (8., 19.), (5., 16.)], &[(4., 21.), (5., 16.), (10., 16.)]],
        Save => &[&[(5., 4.), (16., 4.), (20., 8.), (20., 20.), (5., 20.), (5., 4.)], &[(8., 4.), (8., 9.), (15., 9.), (15., 4.)], &[(8., 20.), (8., 14.), (17., 14.), (17., 20.)]],
        Rotate => &[&[(19., 9.), (16., 5.), (11., 4.), (6., 7.), (4., 12.), (6., 17.), (11., 20.), (16., 19.), (19., 16.)], &[(20., 3.), (19., 9.), (13., 9.)]],
        Flip => &[&[(12., 3.), (12., 21.)], &[(9., 7.), (3., 17.), (9., 17.), (9., 7.)], &[(15., 7.), (21., 17.), (15., 17.), (15., 7.)]],
        Info => &[&[(8., 3.), (16., 3.), (21., 8.), (21., 16.), (16., 21.), (8., 21.), (3., 16.), (3., 8.), (8., 3.)], &[(12., 11.), (12., 17.)], &[(12., 7.), (12., 8.)]],
        Fit => &[&[(4., 9.), (4., 5.), (20., 5.), (20., 9.)], &[(4., 15.), (4., 19.), (20., 19.), (20., 15.)], &[(8., 9.), (16., 9.), (16., 15.), (8., 15.), (8., 9.)]],
        Fullscreen => &[&[(4., 9.), (4., 4.), (9., 4.)], &[(15., 4.), (20., 4.), (20., 9.)], &[(20., 15.), (20., 20.), (15., 20.)], &[(9., 20.), (4., 20.), (4., 15.)]],
        Minimize => &[&[(6., 12.), (18., 12.)]],
        Maximize => &[&[(7., 7.), (17., 7.), (17., 17.), (7., 17.), (7., 7.)]],
        Close => &[&[(6., 6.), (18., 18.)], &[(18., 6.), (6., 18.)]],
        Plus => &[&[(12., 5.), (12., 19.)], &[(5., 12.), (19., 12.)]],
        Folder => &[&[(3., 6.), (9., 6.), (11., 8.), (21., 8.), (21., 19.), (3., 19.), (3., 6.)]],
        Gear => &[&[(10., 3.), (14., 3.), (15., 6.), (18., 5.), (21., 9.), (19., 12.), (21., 15.), (18., 19.), (15., 18.), (14., 21.), (10., 21.), (9., 18.), (6., 19.), (3., 15.), (5., 12.), (3., 9.), (6., 5.), (9., 6.), (10., 3.)], &[(10., 10.), (14., 10.), (14., 14.), (10., 14.), (10., 10.)]],
        Prev => &[&[(15., 5.), (8., 12.), (15., 19.)]],
        Next => &[&[(9., 5.), (16., 12.), (9., 19.)]],
        Eye => &[&[(2., 12.), (6., 7.), (12., 5.), (18., 7.), (22., 12.), (18., 17.), (12., 19.), (6., 17.), (2., 12.)], &[(10., 10.), (14., 10.), (14., 14.), (10., 14.), (10., 10.)]],
        Help => &[&[(8.5, 8.5), (9.5, 6.), (12., 5.), (14.5, 6.), (15.5, 8.5), (14.5, 11.), (12., 13.), (12., 15.5)], &[(12., 18.5), (12., 19.5)]],
        Cutout => &[&[(12., 4.), (15., 6.), (15., 10.), (12., 12.), (9., 10.), (9., 6.), (12., 4.)], &[(5., 20.), (6., 16.), (9., 14.), (15., 14.), (18., 16.), (19., 20.)], &[(3., 7.), (3., 3.), (7., 3.)], &[(17., 3.), (21., 3.), (21., 7.)]],
        Music => &[&[(9., 18.), (9., 5.), (20., 3.), (20., 16.)], &[(9., 18.), (6., 21.), (3., 19.), (6., 16.), (9., 18.)], &[(20., 16.), (17., 19.), (14., 17.), (17., 14.), (20., 16.)]],
    }
}

pub fn paint_icon(painter: &egui::Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let scale = size / 24.0;
    let origin = center - Vec2::splat(size / 2.0);
    for line in paths(icon) {
        let points = line.iter().map(|&(x, y)| origin + egui::vec2(x, y) * scale).collect();
        painter.add(Shape::line(points, Stroke::new(1.4_f32, color)));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Ohne Rahmen, bis man drüberfährt.
    Ghost,
    Normal,
    Primary,
}

/// Knopf aus Icon und/oder Text. `name` ist Tooltip und Name für Bildschirmleser.
pub fn button(ui: &mut Ui, icon: Option<Icon>, text: &str, name: &str, kind: Kind, selected: bool) -> Response {
    let enabled = ui.is_enabled();
    let galley = (!text.is_empty())
        .then(|| ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.5), Color32::PLACEHOLDER));
    let text_width = galley.as_ref().map_or(0.0, |g| g.size().x);
    let width = match (icon, &galley) {
        (Some(_), Some(_)) => text_width + 44.0,
        (None, _) => text_width + 24.0,
        _ => 34.0,
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 34.0), Sense::click());
    let label = if text.is_empty() { name } else { text };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let filled = selected || kind == Kind::Primary;
        let (fill, mut color) = if filled {
            (v.selection.bg_fill, v.selection.stroke.color)
        } else if response.hovered() && enabled {
            (v.widgets.hovered.weak_bg_fill, v.widgets.inactive.fg_stroke.color)
        } else if kind == Kind::Ghost {
            (Color32::TRANSPARENT, v.widgets.inactive.fg_stroke.color)
        } else {
            (v.widgets.inactive.weak_bg_fill, v.widgets.inactive.fg_stroke.color)
        };
        let stroke = if kind == Kind::Normal && !filled { v.widgets.inactive.bg_stroke } else { Stroke::NONE };
        if !enabled {
            color = color.gamma_multiply(0.4);
        }
        ui.painter().rect(rect, v.widgets.inactive.corner_radius, fill, stroke, StrokeKind::Inside);
        let mut x = rect.center().x - (text_width + if icon.is_some() { 24.0 } else { 0.0 }) / 2.0;
        if let Some(icon) = icon {
            let center = if galley.is_some() { egui::pos2(x + 8.0, rect.center().y) } else { rect.center() };
            paint_icon(ui.painter(), center, 17.0, icon, color);
            x += 24.0;
        }
        if let Some(g) = galley {
            ui.painter().galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, color);
        }
    }
    if text.is_empty() {
        response.on_hover_text(name)
    } else {
        response
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, selected: bool) -> Response {
    button(ui, Some(icon), "", name, Kind::Ghost, selected)
}

/// Balken zum Spulen/Zoomen; liefert die Position 0–1, während gezogen oder geklickt wird.
pub fn track(ui: &mut Ui, width: f32, value: f32, name: &str) -> (Response, Option<f32>) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 20.0), Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::slider(true, value as f64, name));
    let v = ui.visuals();
    let y = rect.center().y;
    let x = egui::lerp(rect.left() + 6.0..=rect.right() - 6.0, value.clamp(0.0, 1.0));
    let line = |from: f32, to: f32| Rect::from_min_max(egui::pos2(from, y - 2.0), egui::pos2(to, y + 2.0));
    ui.painter().rect_filled(line(rect.left() + 6.0, rect.right() - 6.0), 2.0, v.widgets.active.bg_fill);
    ui.painter().rect_filled(line(rect.left() + 6.0, x), 2.0, v.selection.bg_fill);
    ui.painter().circle_filled(egui::pos2(x, y), 6.0, v.selection.bg_fill);
    let new = (response.dragged() || response.clicked() || response.drag_stopped())
        .then(|| response.interact_pointer_pos())
        .flatten()
        .map(|p| ((p.x - rect.left() - 6.0) / (rect.width() - 12.0)).clamp(0.0, 1.0));
    (response, new)
}
