//! Zeichnungen auf Fotos: Striche in Bildpixeln, Anzeige und Einbrennen.

use image::{Rgba, RgbaImage};
use resvg::tiny_skia;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Pen,
    Marker,
    Rect,
    Arrow,
    Eraser,
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub tool: Tool,
    pub color: [u8; 3],
    /// Breite in Bildpixeln.
    pub width: f32,
    pub points: Vec<[f32; 2]>,
}

impl Stroke {
    pub fn alpha(&self) -> u8 {
        if self.tool == Tool::Marker {
            110
        } else {
            255
        }
    }

    pub fn line_width(&self) -> f32 {
        if self.tool == Tool::Marker {
            self.width * 4.0
        } else {
            self.width
        }
    }

    /// Die zu zeichnenden Linienzüge.
    pub fn outline(&self) -> Vec<Vec<[f32; 2]>> {
        let (Some(&a), Some(&b)) = (self.points.first(), self.points.last()) else { return Vec::new() };
        match self.tool {
            Tool::Rect => vec![vec![a, [b[0], a[1]], b, [a[0], b[1]], a]],
            Tool::Arrow => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy);
                if len < 1.0 {
                    return Vec::new();
                }
                let head = (self.width * 5.0).min(len * 0.5);
                let angle = dy.atan2(dx);
                let tip = |d: f32| [b[0] - head * (angle + d).cos(), b[1] - head * (angle + d).sin()];
                vec![vec![a, b], vec![tip(0.5), b, tip(-0.5)]]
            }
            _ => vec![self.points.clone()],
        }
    }

    pub fn touches(&self, p: [f32; 2], radius: f32) -> bool {
        let reach = radius + self.line_width() / 2.0;
        self.outline().iter().any(|line| {
            line.iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) <= reach)
                || line.windows(2).any(|s| segment_distance(p, s[0], s[1]) <= reach)
        })
    }
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Striche in eine Kopie des Bildes einbrennen.
pub fn render(base: &RgbaImage, strokes: &[Stroke]) -> Option<RgbaImage> {
    let mut layer = tiny_skia::Pixmap::new(base.width(), base.height())?;
    for stroke in strokes {
        let mut paint = tiny_skia::Paint::default();
        let [r, g, b] = stroke.color;
        paint.set_color_rgba8(r, g, b, stroke.alpha());
        paint.anti_alias = true;
        let style = tiny_skia::Stroke {
            width: stroke.line_width(),
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        let mut path = tiny_skia::PathBuilder::new();
        for line in stroke.outline() {
            let mut points = line.iter();
            if let Some(p) = points.next() {
                path.move_to(p[0], p[1]);
                // Ein einzelner Klick wird ein Punkt.
                if line.len() == 1 {
                    path.line_to(p[0] + 0.01, p[1]);
                }
            }
            for p in points {
                path.line_to(p[0], p[1]);
            }
        }
        if let Some(path) = path.finish() {
            layer.stroke_path(&path, &paint, &style, tiny_skia::Transform::identity(), None);
        }
    }
    let mut out = base.clone();
    for (dst, src) in out.pixels_mut().zip(layer.pixels()) {
        if src.alpha() > 0 {
            let c = src.demultiply();
            image::Pixel::blend(dst, &Rgba([c.red(), c.green(), c.blue(), c.alpha()]));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_erases() {
        let base = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 255]));
        let pen = Stroke { tool: Tool::Pen, color: [255, 0, 0], width: 6.0, points: vec![[10.0, 50.0], [90.0, 50.0]] };
        let out = render(&base, std::slice::from_ref(&pen)).unwrap();
        assert_eq!(out.get_pixel(50, 50).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(50, 10).0, [0, 0, 0, 255]);
        assert!(pen.touches([50.0, 56.0], 4.0));
        assert!(!pen.touches([50.0, 80.0], 4.0));
        let arrow = Stroke { tool: Tool::Arrow, ..pen };
        assert_eq!(arrow.outline().len(), 2);
    }
}
