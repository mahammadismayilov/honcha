use gpui::{prelude::*, *};
use std::sync::{Arc, Mutex};
#[derive(Clone)]
pub struct Stroke {
    pub points: Vec<(f32, f32)>,
    pub color: u32,
    pub tool: Tool,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Pen,
    Box,
    Ellipse,
}
pub struct Sketch {
    pub strokes: Vec<Stroke>,
    pub tool: Tool,
    pub color: u32,
    pub active: bool,
    pub bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
}
impl Default for Sketch {
    fn default() -> Self {
        Self {
            strokes: vec![],
            tool: Tool::Pen,
            color: 0x30363b,
            active: false,
            bounds: Arc::new(Mutex::new(None)),
        }
    }
}
impl Sketch {
    pub fn coordinates(&self, p: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = self.bounds.lock().ok()?.as_ref().copied()?;
        Some((
            ((p.x - bounds.left()) / bounds.size.width).clamp(0., 1.),
            ((p.y - bounds.top()) / bounds.size.height).clamp(0., 1.),
        ))
    }
    pub fn down(&mut self, p: Point<Pixels>) {
        if let Some(p) = self.coordinates(p) {
            self.strokes.push(Stroke {
                points: vec![p],
                color: self.color,
                tool: self.tool,
            });
            self.active = true;
        }
    }
    pub fn moved(&mut self, p: Point<Pixels>) {
        if self.active
            && let Some(p) = self.coordinates(p)
            && let Some(s) = self.strokes.last_mut()
            && s.points.len() < 10000
        {
            s.points.push(p);
        }
    }
    pub fn canvas(&self) -> impl IntoElement {
        let strokes = self.strokes.clone();
        let bounds_ref = self.bounds.clone();
        canvas(
            move |bounds, _, _| {
                if let Ok(mut b) = bounds_ref.lock() {
                    *b = Some(bounds);
                }
                bounds
            },
            move |bounds, _, window, _| {
                for stroke in &strokes {
                    let points = path_points(stroke);
                    if points.len() < 2 {
                        continue;
                    }
                    let mut path = PathBuilder::stroke(px(2.5));
                    for (i, (x, y)) in points.iter().enumerate() {
                        let p =
                            bounds.origin + point(bounds.size.width * *x, bounds.size.height * *y);
                        if i == 0 {
                            path.move_to(p);
                        } else {
                            path.line_to(p);
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(stroke.color));
                    }
                }
            },
        )
        .w_full()
        .h_full()
    }
    pub fn png(&self) -> anyhow::Result<Vec<u8>> {
        let mut image = image::RgbaImage::from_pixel(960, 640, image::Rgba([255, 255, 255, 255]));
        for stroke in &self.strokes {
            let points = path_points(stroke);
            let color = image::Rgba([
                ((stroke.color >> 16) & 255) as u8,
                ((stroke.color >> 8) & 255) as u8,
                (stroke.color & 255) as u8,
                255,
            ]);
            for pair in points.windows(2) {
                let (x0, y0) = (pair[0].0 * 959., pair[0].1 * 639.);
                let (x1, y1) = (pair[1].0 * 959., pair[1].1 * 639.);
                let count = ((x1 - x0).abs().max((y1 - y0).abs()) as usize).max(1);
                for i in 0..=count {
                    let t = i as f32 / count as f32;
                    let (x, y) = ((x0 + (x1 - x0) * t) as i32, (y0 + (y1 - y0) * t) as i32);
                    for dx in -2..=2 {
                        for dy in -2..=2 {
                            if dx * dx + dy * dy <= 4
                                && (0..960).contains(&(x + dx))
                                && (0..640).contains(&(y + dy))
                            {
                                image.put_pixel((x + dx) as u32, (y + dy) as u32, color);
                            }
                        }
                    }
                }
            }
        }
        let mut output = std::io::Cursor::new(Vec::new());
        image.write_to(&mut output, image::ImageFormat::Png)?;
        Ok(output.into_inner())
    }
}
fn path_points(s: &Stroke) -> Vec<(f32, f32)> {
    let Some(a) = s.points.first().copied() else {
        return vec![];
    };
    let b = s.points.last().copied().unwrap_or(a);
    match s.tool {
        Tool::Pen => {
            if s.points.len() == 1 {
                vec![a, (a.0 + 0.001, a.1 + 0.001)]
            } else {
                s.points.clone()
            }
        }
        Tool::Box => vec![a, (b.0, a.1), b, (a.0, b.1), a],
        Tool::Ellipse => (0..=64)
            .map(|i| {
                let angle = i as f32 / 64. * std::f32::consts::TAU;
                (
                    (a.0 + b.0) / 2. + (b.0 - a.0) / 2. * angle.cos(),
                    (a.1 + b.1) / 2. + (b.1 - a.1) / 2. * angle.sin(),
                )
            })
            .collect(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn png_contains_the_drawing() {
        let sketch = Sketch {
            strokes: vec![Stroke {
                points: vec![(0.1, 0.5), (0.9, 0.5)],
                color: 0xad653f,
                tool: Tool::Pen,
            }],
            ..Default::default()
        };
        let png = sketch.png().unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (960, 640));
        assert_ne!(
            image.get_pixel(480, 319),
            &image::Rgba([255, 255, 255, 255])
        );
    }
}
