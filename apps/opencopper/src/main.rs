//! OpenCopper desktop app (Rune UI).
//!
//! - Notes/search/composer over the framework-free `opencopper` lib
//!   (model + Win32 native layer in the workspace-root crate).
//! - Composer: multiline TextEdit (auto_grow 1-8, Ctrl+Enter submits),
//!   File/Sketch/Save toolbar with animated reveal.
//! - Context menus (header + note) via `Tx::popup_menu`; delete & import
//!   confirmations via synchronous `MessageDialog`.
//! - Sketch: vector strokes persisted to `sketch-draft.json`, PNG only on
//!   Attach/Copy; detachable sketch window with fullscreen; right-drag pan,
//!   wheel pan, pinch/Ctrl-wheel zoom.
//! - Settings as a `shared_window` over the same State: live pin/gesture
//!   toggles, backup export/import, open data folder.
//! - Motion gated on `Native::animations_enabled()` (Windows client-area
//!   animations setting), 180ms ease-out curves.
//! - Liquid-glass lens on the floating search bar and composer. Notes scroll
//!   under that chrome so the lens has something to bend. Window buttons stay
//!   plain.
//!
//! Data dir: $OPENCOPPER_DATA_DIR if set, else the per-user local data dir
//! via `directories::ProjectDirs` (same location the GPUI app used).

#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use opencopper::{
    model::{Attachment, HOTKEY_ALT, HOTKEY_CTRL, HOTKEY_SHIFT, HOTKEY_WIN, Hotkey, Note, Store},
    native::{Native, NativeEvent, WindowAction},
    version::is_newer_version,
};
use rune::raw_window_handle::RawWindowHandle;
use rune::tok::{self, type_};
use rune::{
    App, AppHandle, AppSpec, CloseResponse, Color, Cursor, Curve, Cx, DragItem, DragOutcome,
    Easing, El, FileDialogOptions, GesturePhase, ImageCache, Key, KeyEvent, LineCap, MessageDialog,
    Mods, Phase, Pixels, PointerButton, PointerPress, PopupItem, PopupMenu, ScrollFade, ScrollSpec,
    Shadow, Shape, SharedWindowSpec, SurfaceFit, TextEdit, Titlebar, Transition, Tx, Waker,
    WindowHandle, WindowOptions, auto_grow, canvas, col, el, row, text, text_input,
};
use rune_kit::{Markdown, MarkdownStyle};

mod gfx;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use uuid::Uuid;

const BG: &str = "#e5e8ea";
const CARD: &str = "#f6f7f8";
const INK: &str = "#262b2e";
const MUTED: &str = "#858d93";
const LINE: &str = "#d4d9dd";
const WINDOW_BORDER: &str = "#b5bbc1";
const ACCENT: &str = "#007aff";
/// Secondary text over the light glass Settings pane; darker than MUTED so
/// descriptions stay readable on translucent gray.
const GLASS_MUTED: &str = "#4d555c";
/// Group headings and key labels on the light glass pane.
const GLASS_LABEL: &str = "#394148";

fn c(s: &str) -> Color {
    rune::color::hex(s).expect("static hex colour")
}

/// Liquid-glass fill for a floating chrome surface. `frost` 0 is clear lensing;
/// higher values frost the notes behind the glass so labels stay readable.
fn glass_fill(mark: u32, radius: f32, frost: f32, veil: f32) -> El {
    rune::effect(mark)
        .effect_data([veil, 0.0, 0.0, frost])
        .effect_backdrop(true)
        .effect_bleed(12.0)
        .effect_fallback(c(CARD))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(radius)
}

/// Shared corner radius for the floating glass search bar and composer card.
const GLASS_PILL_RADIUS: f32 = 15.0;

/// Inner 1 pt specular white highlight just inside a glass pill/card's dark
/// hairline outline. Works for both full pills (`h == 2 * radius`) and
/// variable-height rounded cards.
fn glass_inner_highlight(w: f32, h: f32, radius: f32) -> Shape {
    let inset = 1.5;
    if w < 8.0 || h < 8.0 {
        return Shape::new();
    }
    let iw = w - inset * 2.0;
    let ih = h - inset * 2.0;
    let r = (radius - inset).clamp(0.0, (iw * 0.5).min(ih * 0.5));
    let mut pts = Vec::new();
    let n_line = 20;
    let n_arc = 14;
    let push_line = |pts: &mut Vec<[f32; 2]>, a: [f32; 2], b: [f32; 2]| {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        if dx * dx + dy * dy < 0.25 {
            return;
        }
        let start = if pts.is_empty() { 0 } else { 1 };
        for i in start..=n_line {
            let t = i as f32 / n_line as f32;
            pts.push([a[0] + dx * t, a[1] + dy * t]);
        }
    };
    let push_arc = |pts: &mut Vec<[f32; 2]>, cx: f32, cy: f32, a0: f32, a1: f32| {
        let start = if pts.is_empty() { 0 } else { 1 };
        for i in start..=n_arc {
            let a = a0 + (a1 - a0) * (i as f32 / n_arc as f32);
            let (s, c) = a.sin_cos();
            pts.push([cx + c * r, cy + s * r]);
        }
    };
    push_line(&mut pts, [inset + r, inset], [w - inset - r, inset]);
    push_arc(
        &mut pts,
        w - inset - r,
        inset + r,
        -std::f32::consts::FRAC_PI_2,
        0.0,
    );
    push_line(&mut pts, [w - inset, inset + r], [w - inset, h - inset - r]);
    push_arc(
        &mut pts,
        w - inset - r,
        h - inset - r,
        0.0,
        std::f32::consts::FRAC_PI_2,
    );
    push_line(&mut pts, [w - inset - r, h - inset], [inset + r, h - inset]);
    push_arc(
        &mut pts,
        inset + r,
        h - inset - r,
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
    );
    push_line(&mut pts, [inset, h - inset - r], [inset, inset + r]);
    push_arc(
        &mut pts,
        inset + r,
        inset + r,
        std::f32::consts::PI,
        std::f32::consts::PI + std::f32::consts::FRAC_PI_2,
    );
    Shape::new().stroke_with(pts, true, 1.0, LineCap::Round, Color::WHITE.alpha(0.72))
}

/// Specular inner highlight + subtle gradient hairline outline shared by the
/// floating glass search bar and composer card.
fn glass_chrome_overlays(prefix: &'static str, radius: f32) -> (El, El) {
    let highlight = el()
        .key(format!("{prefix}-highlight"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .shape_with(move |[w, h], _| glass_inner_highlight(w, h, radius))
        .mask_linear(
            std::f32::consts::PI,
            [(0.0, 0.85), (0.45, 0.40), (1.0, 0.62)],
        )
        .inert();
    let outline = el()
        .key(format!("{prefix}-outline"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(radius)
        .border(1.0, c("#8b9298"))
        .mask_linear(
            std::f32::consts::FRAC_PI_2,
            [
                (0.0, 0.50),
                (0.25, 0.32),
                (0.50, 0.15),
                (0.75, 0.32),
                (1.0, 0.50),
            ],
        )
        .inert();
    (highlight, outline)
}

/// Titlebar band: 14 pt padding + 30 pt controls.
const HEADER_BAND: f32 = 58.0;
/// Extra band when the section editor is open.
const SECTION_BAND: f32 = 48.0;

fn chrome_insets(s: &State) -> (f32, f32) {
    let top = HEADER_BAND + if s.section_open { SECTION_BAND } else { 0.0 };
    let mut bottom = if s.composer_is_open() { 116.0 } else { 68.0 };
    if !s.pending.is_empty() {
        bottom += (s.pending.len().min(3) as f32) * 58.0;
    }
    if !s.status.is_empty() {
        bottom += 44.0;
    }
    (top, bottom)
}

/// Win11 default window corner radius; the window goes square when maximized.
const WINDOW_RADIUS: f32 = 8.0;
fn window_radius(maximized: bool) -> f32 {
    if maximized { 0.0 } else { WINDOW_RADIUS }
}

/// HWND of the Rune window, captured in `App::on_window`. The caption
/// buttons drive the real Win32 window through `Native::window_action`,
/// exactly as the GPUI app's `window_action` helper does.
static HWND: AtomicIsize = AtomicIsize::new(0);

fn window_action(action: WindowAction) {
    let hwnd = HWND.load(Ordering::Relaxed);
    if hwnd != 0
        && let Err(error) = Native::window_action(hwnd, action)
    {
        eprintln!("opencopper: window action {action:?} failed: {error:#}");
    }
}

// ---------------------------------------------------------------------------
// Sketch (ported from the GPUI app's src/sketch.rs; canvas rendering is
// Rune Shape strokes instead of GPUI PathBuilder, model/rasterizer same).
// ---------------------------------------------------------------------------

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Stroke {
    points: Vec<(f32, f32)>,
    color: u32,
    tool: Tool,
    #[serde(default)]
    text: String,
    #[serde(default)]
    font_size: f32,
}

impl Stroke {
    fn new(tool: Tool, points: Vec<(f32, f32)>, color: u32) -> Self {
        Self {
            points,
            color,
            tool,
            text: String::new(),
            font_size: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Tool {
    Pen,
    Box,
    Ellipse,
    Line,
    Arrow,
    Text,
    Eraser,
}

/// Default normalized text height (fraction of the 640px export height).
const DEFAULT_TEXT_SIZE: f32 = 0.055;
const SKETCH_W: f32 = 960.0;
const SKETCH_H: f32 = 640.0;

/// Vector sketch draft. Strokes live in normalized world coordinates
/// (0..1 = the 960x640 export frame; panning may take them outside);
/// PNG is rasterized only on Attach/Copy. Persisted as JSON in the
/// data dir so the draft survives restarts.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Sketch {
    strokes: Vec<Stroke>,
    tool: Tool,
    color: u32,
    /// View pan in world units (view-only; export ignores it).
    #[serde(default)]
    pan: (f32, f32),
    /// View zoom: visible world width = 1/zoom of the export frame.
    #[serde(default = "default_zoom")]
    zoom: f32,
    #[serde(skip)]
    pan_start: (f32, f32),
    /// Last measured canvas size in points (for wheel-delta conversion).
    #[serde(skip)]
    view_size: (f32, f32),
    #[serde(skip)]
    active: bool,
    /// In-progress text label being typed for the Text tool.
    #[serde(skip)]
    text_edit: TextEdit,
    /// World point where the in-progress text label was placed.
    #[serde(skip)]
    text_anchor: Option<(f32, f32)>,
}

fn default_zoom() -> f32 {
    1.0
}

impl Default for Sketch {
    fn default() -> Self {
        Self {
            strokes: vec![],
            tool: Tool::Pen,
            color: 0x30363b,
            pan: (0.0, 0.0),
            zoom: 1.0,
            pan_start: (0.0, 0.0),
            view_size: (0.0, 0.0),
            active: false,
            text_edit: TextEdit::default(),
            text_anchor: None,
        }
    }
}

impl Sketch {
    fn down(&mut self, p: (f32, f32)) {
        self.strokes
            .push(Stroke::new(self.tool, vec![p], self.color));
        self.active = true;
    }

    fn moved(&mut self, p: (f32, f32)) {
        if self.active
            && let Some(s) = self.strokes.last_mut()
            && s.points.len() < 10000
        {
            s.points.push(p);
        }
    }

    /// Multiply zoom by `factor`, keeping the view-center world point fixed.
    fn zoom_about_center(&mut self, factor: f32) {
        let old = self.zoom;
        let new = (old * factor).clamp(0.25, 8.0);
        let center = (self.pan.0 + 0.5 / old, self.pan.1 + 0.5 / old);
        self.zoom = new;
        self.pan = (center.0 - 0.5 / new, center.1 - 0.5 / new);
    }

    fn raster(&self) -> image::RgbaImage {
        let mut image = image::RgbaImage::from_pixel(960, 640, image::Rgba([255, 255, 255, 255]));
        let font = sketch_font();
        for &index in &effective_stroke_indices(&self.strokes) {
            let stroke = &self.strokes[index];
            let color = image::Rgba([
                ((stroke.color >> 16) & 255) as u8,
                ((stroke.color >> 8) & 255) as u8,
                (stroke.color & 255) as u8,
                255,
            ]);
            if stroke.tool == Tool::Text {
                if let Some(font) = font {
                    draw_text_into(&mut image, stroke, font);
                }
                continue;
            }
            for points in stroke_segments(stroke) {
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
        }
        image
    }

    fn png(&self) -> anyhow::Result<Vec<u8>> {
        let mut output = std::io::Cursor::new(Vec::new());
        self.raster()
            .write_to(&mut output, image::ImageFormat::Png)?;
        Ok(output.into_inner())
    }

    fn rgba(&self) -> (u32, u32, Vec<u8>) {
        let image = self.raster();
        (960, 640, image.into_raw())
    }

    fn shape(&self) -> Shape {
        let mut shape = Shape::new();
        for &index in &effective_stroke_indices(&self.strokes) {
            let stroke = &self.strokes[index];
            let color = rune::color::hex(&format!("#{:06x}", stroke.color)).unwrap_or(Color::BLACK);
            for points in stroke_segments(stroke) {
                if points.len() < 2 {
                    continue;
                }
                let scaled: Vec<[f32; 2]> = points
                    .iter()
                    .map(|(x, y)| {
                        [
                            (x - self.pan.0) * self.zoom * 960.0,
                            (y - self.pan.1) * self.zoom * 640.0,
                        ]
                    })
                    .collect();
                // ~2.5pt at canvas size, expressed in 960x640 view_box units.
                shape = shape.stroke(scaled, 7.0, color);
            }
        }
        shape.view_box(960.0, 640.0)
    }
}

fn sketch_path(dir: &std::path::Path) -> PathBuf {
    dir.join("sketch-draft.json")
}

fn load_sketch(dir: &std::path::Path) -> Sketch {
    std::fs::read_to_string(sketch_path(dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Polyline segments in normalized world coordinates for a stroke.
/// Pen -> its points; Box -> closed box; Ellipse -> closed 64-point ellipse;
/// Line -> [a, b]; Arrow -> shaft [a, b] plus two wing segments meeting at b;
/// Text and Eraser -> empty (text renders separately, erasers are operations).
fn stroke_segments(s: &Stroke) -> Vec<Vec<(f32, f32)>> {
    let Some(a) = s.points.first().copied() else {
        return vec![];
    };
    let b = s.points.last().copied().unwrap_or(a);
    match s.tool {
        Tool::Pen => {
            if s.points.len() == 1 {
                vec![vec![a, (a.0 + 0.001, a.1 + 0.001)]]
            } else {
                vec![s.points.clone()]
            }
        }
        Tool::Box => vec![vec![a, (b.0, a.1), b, (a.0, b.1), a]],
        Tool::Ellipse => {
            vec![
                (0..=64)
                    .map(|i| {
                        let angle = i as f32 / 64. * std::f32::consts::TAU;
                        (
                            0.5 * (a.0 + b.0) + 0.5 * (b.0 - a.0) * angle.cos(),
                            0.5 * (a.1 + b.1) + 0.5 * (b.1 - a.1) * angle.sin(),
                        )
                    })
                    .collect(),
            ]
        }
        Tool::Line => {
            if a == b {
                vec![vec![a, (a.0 + 0.001, a.1 + 0.001)]]
            } else {
                vec![vec![a, b]]
            }
        }
        Tool::Arrow => {
            // Arrowhead computed in pixel space so it is not skewed by aspect.
            let (ax, ay) = (a.0 * SKETCH_W, a.1 * SKETCH_H);
            let (bx, by) = (b.0 * SKETCH_W, b.1 * SKETCH_H);
            let (dx, dy) = (bx - ax, by - ay);
            let len = (dx * dx + dy * dy).sqrt();
            let shaft_end = if len < 0.01 {
                (a.0 + 0.001, a.1 + 0.001)
            } else {
                b
            };
            if len < 0.01 {
                return vec![vec![a, shaft_end]];
            }
            let (ux, uy) = (dx / len, dy / len);
            let head = (len * 0.42).clamp(14.0, 28.0);
            let wing = |sign: f32| {
                let angle = sign * 150f32.to_radians();
                let (sin, cos) = angle.sin_cos();
                let (rx, ry) = (ux * cos - uy * sin, ux * sin + uy * cos);
                ((bx + rx * head) / SKETCH_W, (by + ry * head) / SKETCH_H)
            };
            vec![vec![a, b], vec![wing(1.0), b, wing(-1.0)]]
        }
        Tool::Text | Tool::Eraser => vec![],
    }
}

/// Effective text height in export pixels for a text stroke.
fn text_font_px(s: &Stroke) -> f32 {
    let size = if s.font_size > 0.0 {
        s.font_size
    } else {
        DEFAULT_TEXT_SIZE
    };
    (size.max(0.02) * SKETCH_H).max(12.0)
}

/// Approximate text bounds in export pixel space: (x0, y0, x1, y1).
fn text_bounds_px(s: &Stroke) -> (f32, f32, f32, f32) {
    let (ax, ay) = match s.points.first() {
        Some(p) => (p.0 * SKETCH_W, p.1 * SKETCH_H),
        None => (0.0, 0.0),
    };
    let font_px = text_font_px(s);
    let width = s.text.chars().count() as f32 * font_px * 0.58;
    (ax, ay, ax + width, ay + font_px * 1.25)
}

/// Distance from point `p` to segment `a`-`b` (all in export pixel space).
fn point_segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + dx * t, a.1 + dy * t);
    ((p.0 - cx) * (p.0 - cx) + (p.1 - cy) * (p.1 - cy)).sqrt()
}

/// Sample an eraser stroke densely along each segment in export pixel space
/// so fast swipes cannot tunnel across thin lines or text labels.
fn eraser_samples_px(points: &[(f32, f32)], step: f32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let scaled: Vec<(f32, f32)> = points
        .iter()
        .map(|p| (p.0 * SKETCH_W, p.1 * SKETCH_H))
        .collect();
    if let Some(&first) = scaled.first() {
        out.push(first);
    }
    for pair in scaled.windows(2) {
        let (ax, ay) = pair[0];
        let (bx, by) = pair[1];
        let dist = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
        let steps = ((dist / step).ceil().max(1.0) as usize).min(2000);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            out.push((ax + (bx - ax) * t, ay + (by - ay) * t));
        }
    }
    out
}

/// Indices of strokes visible after applying eraser strokes in order. An
/// eraser removes earlier non-eraser strokes it hits (within about 14 export
/// pixels of its path); strokes drawn after it are unaffected. Undo pops the
/// last stroke, so popping an eraser restores what it erased.
fn effective_stroke_indices(strokes: &[Stroke]) -> Vec<usize> {
    const ERASER_RADIUS: f32 = 14.0;
    let erasers: Vec<(usize, Vec<(f32, f32)>)> = strokes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.tool == Tool::Eraser)
        .map(|(j, eraser)| (j, eraser_samples_px(&eraser.points, ERASER_RADIUS * 0.5)))
        .collect();
    let mut visible = Vec::new();
    for (index, stroke) in strokes.iter().enumerate() {
        if stroke.tool == Tool::Eraser {
            continue;
        }
        let erased = erasers
            .iter()
            .filter(|(j, _)| *j > index)
            .any(|(_, samples)| {
                if stroke.tool == Tool::Text {
                    let (x0, y0, x1, y1) = text_bounds_px(stroke);
                    return samples.iter().any(|p| {
                        p.0 >= x0 - ERASER_RADIUS
                            && p.0 <= x1 + ERASER_RADIUS
                            && p.1 >= y0 - ERASER_RADIUS
                            && p.1 <= y1 + ERASER_RADIUS
                    });
                }
                let segments: Vec<Vec<(f32, f32)>> = stroke_segments(stroke)
                    .into_iter()
                    .map(|line| {
                        line.into_iter()
                            .map(|p| (p.0 * SKETCH_W, p.1 * SKETCH_H))
                            .collect()
                    })
                    .collect();
                samples.iter().any(|sample| {
                    segments.iter().any(|line| {
                        line.windows(2)
                            .any(|w| point_segment_distance(*sample, w[0], w[1]) <= ERASER_RADIUS)
                    })
                })
            });
        if !erased {
            visible.push(index);
        }
    }
    visible
}

fn sketch_font() -> Option<&'static ab_glyph::FontVec> {
    static FONT: std::sync::OnceLock<Option<ab_glyph::FontVec>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        for path in [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(font) = ab_glyph::FontVec::try_from_vec(bytes)
            {
                return Some(font);
            }
        }
        None
    })
    .as_ref()
}

/// Rasterize one text stroke into the export image, alpha-blending glyph
/// coverage over existing pixels. Never panics on missing glyphs.
fn draw_text_into(image: &mut image::RgbaImage, stroke: &Stroke, font: &ab_glyph::FontVec) {
    use ab_glyph::{Font as _, ScaleFont as _};
    let Some(anchor) = stroke.points.first().copied() else {
        return;
    };
    let font_px = text_font_px(stroke);
    let scaled = font.as_scaled(ab_glyph::PxScale::from(font_px));
    let baseline_y = anchor.1 * SKETCH_H + scaled.ascent();
    let color = (
        (stroke.color >> 16) & 255,
        (stroke.color >> 8) & 255,
        stroke.color & 255,
    );
    let mut x_cursor = anchor.0 * SKETCH_W;
    for ch in stroke.text.chars().take(200) {
        let glyph_id = scaled.glyph_id(ch);
        let advance = scaled.h_advance(glyph_id);
        if glyph_id.0 != 0
            && let Some(outline) = scaled.outline_glyph(glyph_id.with_scale_and_position(
                ab_glyph::PxScale::from(font_px),
                ab_glyph::point(x_cursor, baseline_y),
            ))
        {
            let bounds = outline.px_bounds();
            outline.draw(|x, y, coverage| {
                // draw() coordinates are relative to px_bounds.min.
                let px = x as i32 + bounds.min.x as i32;
                let py = y as i32 + bounds.min.y as i32;
                if !(0..960).contains(&px) || !(0..640).contains(&py) || coverage <= 0.0 {
                    return;
                }
                let alpha = coverage.clamp(0.0, 1.0);
                let pixel = image.get_pixel_mut(px as u32, py as u32);
                let blend = |src: u32, dst: u8| {
                    (src as f32 * alpha + dst as f32 * (1.0 - alpha)).round() as u8
                };
                pixel[0] = blend(color.0, pixel[0]);
                pixel[1] = blend(color.1, pixel[1]);
                pixel[2] = blend(color.2, pixel[2]);
                pixel[3] = 255;
            });
        }
        x_cursor += advance;
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum SettingsTab {
    General,
    Shortcuts,
}

/// GitHub release update availability (checked on startup + on demand).
#[derive(Clone, PartialEq)]
enum UpdateState {
    Idle,
    Checking,
    Available { version: String, url: String },
    Downloading,
    Failed(String),
}

/// Which global chord the Settings recorder is capturing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChordTarget {
    Capture,
    Summon,
}
impl ChordTarget {
    fn id(self) -> i32 {
        match self {
            Self::Capture => 1,
            Self::Summon => 2,
        }
    }
}

struct State {
    store: Store,
    native: Option<Native>,
    cache: Option<ImageCache>,
    app_handle: Option<AppHandle<State>>,
    update: UpdateState,
    settings_window: Option<WindowHandle>,
    sketch_window: Option<WindowHandle>,
    sketch_window_open: bool,
    selected: HashSet<Uuid>,
    collapsed: HashSet<Uuid>,
    status: String,
    search: TextEdit,
    composer: TextEdit,
    section_name: TextEdit,
    composer_open: bool,
    section_open: bool,
    section_switch_open: bool,
    section_switch_query: TextEdit,
    recording_chord: Option<ChordTarget>,
    drawing_open: bool,
    editing: Option<Uuid>,
    pending: Vec<Attachment>,
    show_done: bool,
    all: bool,
    /// Windows client-area animations setting (GPUI Motion gate).
    animations: bool,
    /// Notes that have mounted once (entrance fade only on first mount).
    entered: HashSet<Uuid>,
    sketch: Sketch,
    settings_tab: SettingsTab,
    settings_notice: String,
    note_rects: HashMap<Uuid, [f32; 4]>,
    section_rects: HashMap<Uuid, [f32; 4]>,
    note_drag: Option<NoteDrag>,
    drop_hover: bool,
    attachment_previews: std::cell::RefCell<HashMap<String, Option<AttachmentPreview>>>,
}

/// Decoded image attachment cached for thumbnail rendering.
#[derive(Clone)]
struct AttachmentPreview {
    pixels: Pixels,
    width: u32,
    height: u32,
}

/// One in-progress note-card drag (primary button only).
struct NoteDrag {
    id: Uuid,
    start_pointer: (f32, f32),
    #[allow(dead_code)]
    pointer: (f32, f32),
    active: bool,
    target: Option<DropTarget>,
}

#[derive(Clone, Copy)]
struct DropTarget {
    section_id: Uuid,
    before: Option<Uuid>,
}

const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/mahammadismayilov/opencopper/releases/latest";

/// Returns Some((version, setup_asset_url)) when a newer release exists.
fn check_latest_release() -> Result<Option<(String, String)>, String> {
    let mut resp = ureq::get(RELEASES_LATEST_URL)
        .header("User-Agent", "OpenCopper-Updater")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches('v')
        .to_string();
    if tag.is_empty() || !is_newer_version(&tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let url = v["assets"]
        .as_array()
        .and_then(|assets| {
            assets.iter().find(|a| {
                a["name"]
                    .as_str()
                    .map(|n| n.starts_with("OpenCopper-Setup-") && n.ends_with(".exe"))
                    .unwrap_or(false)
            })
        })
        .and_then(|a| a["browser_download_url"].as_str())
        .ok_or_else(|| "no installer asset in the latest release".to_string())?;
    Ok(Some((tag, url.to_string())))
}

fn download_setup(url: &str, version: &str) -> Result<PathBuf, String> {
    let mut resp = ureq::get(url)
        .header("User-Agent", "OpenCopper-Updater")
        .call()
        .map_err(|e| e.to_string())?;
    // read_to_vec() caps at a few MB by default; stream to disk instead so the
    // ~80MB setup asset is not limited (or held in memory).
    let dest = std::env::temp_dir().join(format!("OpenCopper-Setup-{version}.exe"));
    let mut file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
    let mut reader = resp.body_mut().as_reader();
    std::io::copy(&mut reader, &mut file).map_err(|e| e.to_string())?;
    Ok(dest)
}

fn headless() -> bool {
    std::env::args().any(|a| {
        a.starts_with("--snap")
            || a.starts_with("--tree")
            || a.starts_with("--script")
            || a.starts_with("--video")
            || a.starts_with("--list-")
            || a.starts_with("--inspect")
            || a.starts_with("--playground")
    })
}

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENCOPPER_DATA_DIR") {
        return PathBuf::from(dir);
    }
    directories::ProjectDirs::from("io", "OpenCopper", "OpenCopper")
        .map(|p| p.data_local_dir().to_owned())
        .expect("No local data directory")
}

fn edit_with_caret_end(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    let end = edit.text.len();
    edit.anchor = end;
    edit.focus = end;
    edit
}

fn init() -> State {
    let store = Store::open(data_dir()).expect("opencopper: open store");
    let status = String::new();
    // Untouched by the framework: hotkey/tray/gesture thread from native.rs.
    // Skipped headlessly so `--snap` runs never register hotkeys or a tray icon.
    let native = if headless() {
        None
    } else {
        Native::configure_hotkeys(&store.data.settings);
        let native = Native::start();
        native.gestures(&store.data.settings);
        native.pin(store.data.settings.always_on_top);
        let _ = Native::set_autostart(store.data.settings.start_with_windows);
        Some(native)
    };
    let sketch = load_sketch(&store.directory);
    State {
        store,
        native,
        cache: None,
        app_handle: None,
        update: UpdateState::Idle,
        settings_window: None,
        sketch_window: None,
        sketch_window_open: false,
        selected: HashSet::new(),
        collapsed: HashSet::new(),
        status,
        search: TextEdit::default(),
        composer: TextEdit::default(),
        section_name: TextEdit::default(),
        composer_open: false,
        section_open: false,
        section_switch_open: false,
        section_switch_query: TextEdit::default(),
        recording_chord: None,
        drawing_open: false,
        editing: None,
        pending: vec![],
        show_done: false,
        all: true,
        animations: Native::animations_enabled(),
        entered: HashSet::new(),
        sketch,
        settings_tab: SettingsTab::General,
        settings_notice: String::new(),
        note_rects: HashMap::new(),
        section_rects: HashMap::new(),
        note_drag: None,
        drop_hover: false,
        attachment_previews: std::cell::RefCell::new(HashMap::new()),
    }
}

fn setup_cache(s: &mut State, waker: Waker) {
    s.cache = Some(ImageCache::new(waker));
}

const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Thumbnail preview for an attachment, memoized by attachment id. Only
/// image-extension attachments are decoded; any failure caches as None so
/// the caller renders the filename chip fallback.
fn preview_for_attachment(s: &State, attachment: &Attachment) -> Option<AttachmentPreview> {
    let ext = attachment
        .id
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return None;
    }
    let cache = s.cache.as_ref()?;
    attachment_preview(&s.store, cache, &s.attachment_previews, &attachment.id)
}

fn attachment_preview(
    store: &Store,
    cache: &ImageCache,
    memo: &std::cell::RefCell<HashMap<String, Option<AttachmentPreview>>>,
    id: &str,
) -> Option<AttachmentPreview> {
    if let Some(cached) = memo.borrow().get(id) {
        return cached.clone();
    }
    let preview = decode_attachment_preview(store, cache, id);
    memo.borrow_mut().insert(id.to_string(), preview.clone());
    preview
}

const THUMB_MAX_W: u32 = 360;
const THUMB_MAX_H: u32 = 240;

fn decode_attachment_preview(
    store: &Store,
    cache: &ImageCache,
    id: &str,
) -> Option<AttachmentPreview> {
    let path = store.attachment_path(id).ok()?;
    // Guard file size from metadata before reading bytes into RAM.
    let file_len = std::fs::metadata(&path).ok()?.len();
    if file_len == 0 || file_len > 50 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > 50 * 1024 * 1024 {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);

    let mut probe = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    probe.limits(limits.clone());
    let (probed_w, probed_h) = probe.into_dimensions().ok()?;
    if probed_w == 0 || probed_h == 0 || u64::from(probed_w) * u64::from(probed_h) > 64_000_000 {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    // Downscale to 2x thumbnail size before retaining RGBA pixels in memory,
    // and pass the decoded buffer's actual dimensions to ImageCache.
    let thumb = if decoded.width() > THUMB_MAX_W || decoded.height() > THUMB_MAX_H {
        decoded.thumbnail(THUMB_MAX_W, THUMB_MAX_H)
    } else {
        decoded
    };
    let rgba = thumb.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = Pixels::new();
    cache.rgba_into(&pixels, width, height, rgba.into_raw());
    Some(AttachmentPreview {
        pixels,
        width,
        height,
    })
}

/// Thumbnail element for a decoded image, sized inside `max_w x max_h` with
/// the image letterboxed inside (Fit) and a crisp rounded hairline overlay.
fn attachment_thumb_sized(
    preview: &AttachmentPreview,
    max_w: f32,
    max_h: f32,
    min_side: f32,
    radius: f32,
) -> El {
    let w = preview.width.max(1) as f32;
    let h = preview.height.max(1) as f32;
    let scale = (max_w / w).min(max_h / h);
    let tw = (w * scale).clamp(min_side, max_w);
    let th = (h * scale).clamp(min_side, max_h);
    el().size(tw, th)
        .radius(radius)
        .clip_rounded(radius)
        .fill(Color::WHITE)
        .child(
            el().w_full()
                .h_full()
                .pixels_fit(&preview.pixels, SurfaceFit::Fit),
        )
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(radius)
                .border(1.0, c(LINE))
                .inert(),
        )
}

fn attachment_thumb(preview: &AttachmentPreview) -> El {
    attachment_thumb_sized(preview, 180.0, 120.0, 44.0, 8.0)
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

impl State {
    /// Port of GPUI `Copper::visible`: section -> note indices, store order.
    fn visible(&self) -> HashMap<Uuid, Vec<usize>> {
        let query = self.search.text.to_lowercase();
        let mut grouped = HashMap::<Uuid, Vec<usize>>::new();
        for (index, n) in self.store.data.notes.iter().enumerate() {
            if (self.all
                || !query.is_empty()
                || n.section_id == self.store.data.settings.active_section)
                && (self.show_done || !n.done)
                && (query.is_empty()
                    || format!(
                        "{} {} {}",
                        n.text,
                        n.source,
                        n.attachments
                            .iter()
                            .map(|a| a.name.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                    .to_lowercase()
                    .contains(&query))
            {
                grouped.entry(n.section_id).or_default().push(index);
            }
        }
        grouped
    }

    /// Drop target for a drag pointer at window `pointer_y`: the section
    /// whose header band contains the pointer, and the first visible note in
    /// it whose midpoint is below the pointer (None appends to that section).
    fn drop_target_at(&self, pointer_y: f32) -> Option<DropTarget> {
        let mut section_id = None;
        for section in &self.store.data.sections {
            let Some(rect) = self.section_rects.get(&section.id) else {
                continue;
            };
            if pointer_y < rect[1] {
                if section_id.is_none() {
                    section_id = Some(section.id);
                }
                break;
            }
            section_id = Some(section.id);
        }
        let section_id = section_id?;
        let visible = self.visible();
        let before = visible.get(&section_id).and_then(|indices| {
            indices.iter().find_map(|&index| {
                let note = &self.store.data.notes[index];
                let rect = self.note_rects.get(&note.id)?;
                (rect[1] + rect[3] / 2.0 > pointer_y).then_some(note.id)
            })
        });
        Some(DropTarget { section_id, before })
    }

    fn report(&mut self, result: anyhow::Result<()>, success: &str) {
        self.status = match result {
            Ok(()) => success.into(),
            Err(e) => e.to_string(),
        };
    }

    /// Port of GPUI `save`: new note or edit-in-place, then reset draft.
    /// A single-line `# Name` draft (no attachments) switches section instead
    /// of saving a note; captures never reach this path.
    fn save_note(&mut self, tx: &mut Tx) {
        let text = self.composer.text.clone();
        let pending = self.pending.clone();
        let mut success = "Saved on this device.";
        let result = if let Some(id) = self.editing {
            self.store.change(|d| {
                let n = d
                    .notes
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Note not found"))?;
                anyhow::ensure!(
                    !text.trim().is_empty() || !n.attachments.is_empty() || !pending.is_empty(),
                    "A note cannot be empty"
                );
                n.text = text.trim().into();
                n.attachments.extend(pending);
                Ok(())
            })
        } else if pending.is_empty()
            && let Some(name) = section_command(&text)
        {
            success = "Section switched.";
            match self
                .store
                .data
                .sections
                .iter()
                .find(|section| section.name.eq_ignore_ascii_case(&name))
                .map(|section| section.id)
            {
                Some(id) => self.store.change(|d| {
                    d.settings.active_section = id;
                    Ok(())
                }),
                None => self.store.section(name),
            }
        } else {
            self.store
                .add(text, String::new(), self.pending.clone())
                .map(|_| ())
        };
        if result.is_ok() {
            self.pending.clear();
            self.editing = None;
            self.composer_open = false;
            self.composer = TextEdit::default();
            tx.focus("root", false);
        }
        self.report(result, success);
    }

    /// Port of GPUI `edit_note` (draft-dirty guard included).
    fn edit_note(&mut self, id: Uuid, text: String, tx: &mut Tx) {
        if self.editing != Some(id)
            && (!self.composer.text.trim().is_empty() || !self.pending.is_empty())
        {
            self.status = "Save or clear your draft before editing another note.".into();
            return;
        }
        self.editing = Some(id);
        self.composer_open = true;
        self.composer = edit_with_caret_end(text);
        tx.focus("composer", false);
    }

    fn prune_attachment_previews(&self) {
        let mut live: HashSet<&str> = self
            .store
            .data
            .notes
            .iter()
            .flat_map(|n| n.attachments.iter().map(|a| a.id.as_str()))
            .collect();
        for a in &self.pending {
            live.insert(a.id.as_str());
        }
        self.attachment_previews
            .borrow_mut()
            .retain(|id, _| live.contains(id.as_str()));
    }

    fn remove_pending(&mut self, id: &str) {
        self.pending.retain(|a| a.id != id);
        self.prune_attachment_previews();
    }

    fn clear_draft(&mut self, tx: &mut Tx) {
        self.editing = None;
        self.composer_open = false;
        self.pending.clear();
        self.prune_attachment_previews();
        self.composer = TextEdit::default();
        tx.focus("root", false);
    }

    fn copy_notes(&mut self, tx: &mut Tx) {
        if self.selected.is_empty() {
            return;
        }
        tx.copy(self.store.data.selected_text(&self.selected));
        self.status = if self.selected.len() > 1 {
            "Copied as a list."
        } else {
            "Copied."
        }
        .into();
    }

    fn copy_as_list(&mut self, tx: &mut Tx) {
        let text = self
            .store
            .data
            .notes
            .iter()
            .filter(|n| self.selected.contains(&n.id))
            .map(|n| format!("- {}", n.text))
            .collect::<Vec<_>>()
            .join("\n");
        tx.copy(text);
        self.status = "Copied as a list.".into();
    }

    fn send_notes(&mut self, tx: &mut Tx) {
        if self.selected.is_empty() {
            return;
        }
        self.copy_notes(tx);
        match &self.native {
            Some(native) => {
                native.hide();
                native.paste();
            }
            None => {
                self.status = "Copied. Switch to your app and paste.".into();
            }
        }
    }

    fn merge_notes(&mut self) {
        let result = self.store.merge(&self.selected);
        if result.is_ok() {
            self.selected.clear();
        }
        self.report(result, "Notes merged.");
    }

    fn mark_selected_done(&mut self, done: bool) {
        let ids = self.selected.clone();
        let result = self.store.change(|d| {
            for n in &mut d.notes {
                if ids.contains(&n.id) {
                    n.done = done;
                }
            }
            Ok(())
        });
        self.selected.clear();
        self.report(result, "");
    }

    fn move_selected(&mut self, section_id: Uuid) {
        let ids = self.selected.clone();
        let result = self.store.change(|d| {
            for n in &mut d.notes {
                if ids.contains(&n.id) {
                    n.section_id = section_id;
                }
            }
            Ok(())
        });
        self.report(result, "Notes moved.");
    }

    fn delete_selected(&mut self, confirmed: bool) {
        if !confirmed || self.selected.is_empty() {
            return;
        }
        let ids = self.selected.clone();
        let result = self.store.change(|d| {
            d.notes.retain(|n| !ids.contains(&n.id));
            Ok(())
        });
        if result.is_ok() {
            self.selected.clear();
            self.prune_attachment_previews();
        }
        self.report(result, "Notes deleted.");
    }

    fn capture_clipboard(&mut self, tx: &mut Tx) {
        tx.read_clipboard(|s: &mut State, content, _tx| {
            let text = content.text().to_string();
            let result = if text.is_empty() {
                Err(anyhow::anyhow!("Copy some text first"))
            } else {
                s.store.add(text, "Clipboard".into(), vec![]).map(|_| ())
            };
            s.report(result, "Captured from clipboard.");
        });
    }

    fn attach_files(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Attach context to your prompt".into(),
            ..Default::default()
        };
        tx.open_files(options, |s: &mut State, result, _tx| match result {
            Ok(Some(paths)) => {
                for path in paths {
                    match s.store.attach(&path) {
                        Ok(a) => s.pending.push(a),
                        Err(e) => s.status = e.to_string(),
                    }
                }
            }
            Ok(None) => {}
            Err(e) => s.status = format!("File dialog unavailable: {e}"),
        });
    }

    /// Attach dropped/pasted file paths to the draft. Returns how many were
    /// attached; the first error (if any) becomes the status.
    fn attach_paths(&mut self, paths: &[PathBuf]) -> usize {
        let mut count = 0;
        let mut first_error: Option<String> = None;
        for path in paths {
            match self.store.attach(path) {
                Ok(attachment) => {
                    self.pending.push(attachment);
                    count += 1;
                }
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e.to_string());
                    }
                }
            }
        }
        if count > 0 {
            self.composer_open = true;
        }
        if let Some(error) = first_error {
            self.status = error;
        } else if count == 1 {
            self.status = "Attached 1 file.".into();
        } else if count > 1 {
            self.status = format!("Attached {count} files.");
        }
        count
    }

    fn attach_image_bytes(&mut self, name: &str, png: &[u8]) -> Result<Attachment, String> {
        let attachment = self
            .store
            .attach_bytes(name, png)
            .map_err(|e| e.to_string())?;
        self.pending.push(attachment.clone());
        self.composer_open = true;
        self.status = "Image attached.".into();
        Ok(attachment)
    }

    fn persist_sketch(&self) {
        if let Ok(text) = serde_json::to_string_pretty(&self.sketch) {
            let _ = std::fs::write(sketch_path(&self.store.directory), text);
        }
    }

    /// Commit any in-progress sketch text label as a stroke.
    fn commit_sketch_text(&mut self) {
        let text: String = self
            .sketch
            .text_edit
            .text
            .trim()
            .chars()
            .take(200)
            .collect();
        self.sketch.text_edit = TextEdit::default();
        if let Some(anchor) = self.sketch.text_anchor.take()
            && !text.is_empty()
        {
            self.sketch.strokes.push(Stroke {
                points: vec![anchor],
                color: self.sketch.color,
                tool: Tool::Text,
                text,
                font_size: DEFAULT_TEXT_SIZE,
            });
            self.persist_sketch();
        }
    }

    fn cancel_sketch_text(&mut self) {
        self.sketch.text_anchor = None;
        self.sketch.text_edit = TextEdit::default();
    }

    fn attach_sketch(&mut self) {
        self.commit_sketch_text();
        let result = (|| -> anyhow::Result<()> {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let file = std::env::temp_dir().join(format!("opencopper-sketch-{nanos}.png"));
            std::fs::write(&file, self.sketch.png()?)?;
            let mut attachment = self.store.attach(&file)?;
            attachment.name = "Sketch.png".into();
            self.pending.push(attachment);
            self.drawing_open = false;
            Ok(())
        })();
        self.report(result, "Sketch attached to your draft.");
    }

    fn copy_sketch_image(&mut self, tx: &mut Tx) {
        self.commit_sketch_text();
        let (w, h, bytes) = self.sketch.rgba();
        match &self.cache {
            Some(cache) => {
                let image = cache.rgba(w, h, bytes);
                tx.copy_image(&image);
                self.status = "Sketch copied. Paste into your prompt composer.".into();
            }
            None => {
                self.status = "Image clipboard is available on Windows. Attach the sketch to save a PNG here.".into();
            }
        }
    }

    fn add_section(&mut self) {
        let name = self.section_name.text.clone();
        let result = self.store.section(name);
        if result.is_ok() {
            self.section_open = false;
            self.all = true;
            self.section_name = TextEdit::default();
        }
        self.report(result, "Section created.");
    }

    fn open_settings(&mut self) {
        match &self.settings_window {
            Some(handle) => {
                handle.open();
            }
            None => self.status = "Settings unavailable.".into(),
        }
    }

    /// Pop the sketch out into its own window; the panel closes here and
    /// the shared State keeps the strokes in sync across both surfaces.
    /// Closing/docking the window reopens the panel (see sketch_on_close).
    fn open_sketch_window(&mut self) {
        self.commit_sketch_text();
        match &self.sketch_window {
            Some(handle) => {
                self.sketch_window_open = true;
                handle.open();
                self.drawing_open = false;
            }
            None => self.status = "Sketch window unavailable.".into(),
        }
    }

    fn begin_update_check(&mut self) {
        if matches!(
            self.update,
            UpdateState::Checking | UpdateState::Downloading
        ) {
            return;
        }
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        self.update = UpdateState::Checking;
        let _ = rune::task::spawn("opencopper-update-check", move || {
            let result = check_latest_release();
            handle.update(move |s: &mut State, _tx: &mut Tx| {
                s.update = match result {
                    Ok(Some((version, url))) => UpdateState::Available { version, url },
                    Ok(None) => UpdateState::Idle,
                    Err(e) => UpdateState::Failed(e),
                };
            });
        });
    }

    fn begin_update_download(&mut self) {
        let UpdateState::Available { version, url } = &self.update else {
            return;
        };
        let (version, url) = (version.clone(), url.clone());
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        self.update = UpdateState::Downloading;
        let _ = rune::task::spawn("opencopper-update-download", move || {
            let result = download_setup(&url, &version);
            handle.update(move |s: &mut State, tx: &mut Tx| match result {
                Ok(path) => {
                    match std::process::Command::new(&path)
                        .args(["--auto", "--launch"])
                        .spawn()
                    {
                        Ok(_) => tx.quit(),
                        Err(e) => s.update = UpdateState::Failed(e.to_string()),
                    }
                }
                Err(e) => s.update = UpdateState::Failed(e),
            });
        });
    }

    fn toggle_pin(&mut self) {
        let enabled = !self.store.data.settings.always_on_top;
        let result = self.store.change(|data| {
            data.settings.always_on_top = enabled;
            Ok(())
        });
        if result.is_ok()
            && let Some(native) = &self.native
        {
            native.pin(enabled);
        }
        self.report(result, "Preference saved.");
        self.settings_notice = self.status.clone();
    }

    fn toggle_autostart(&mut self) {
        let enabled = !self.store.data.settings.start_with_windows;
        let result = self.store.change(|data| {
            data.settings.start_with_windows = enabled;
            Ok(())
        });
        if result.is_ok()
            && let Err(error) = Native::set_autostart(enabled)
        {
            let _ = self.store.change(|data| {
                data.settings.start_with_windows = !enabled;
                Ok(())
            });
            self.report(Err(error), "Preference saved.");
            self.settings_notice = self.status.clone();
            return;
        }
        self.report(result, "Preference saved.");
        self.settings_notice = self.status.clone();
    }

    fn toggle_double_shift(&mut self) {
        let result = self.store.change(|data| {
            data.settings.double_shift = !data.settings.double_shift;
            Ok(())
        });
        if result.is_ok()
            && let Some(native) = &self.native
        {
            native.gestures(&self.store.data.settings);
        }
        self.report(result, "Shortcut preference saved.");
        self.settings_notice = self.status.clone();
    }

    fn toggle_right_shift(&mut self) {
        let result = self.store.change(|data| {
            data.settings.right_shift_toggle = !data.settings.right_shift_toggle;
            Ok(())
        });
        if result.is_ok()
            && let Some(native) = &self.native
        {
            native.gestures(&self.store.data.settings);
        }
        self.report(result, "Shortcut preference saved.");
        self.settings_notice = self.status.clone();
    }

    fn apply_chord(&mut self, target: ChordTarget, new: Hotkey) {
        let settings = &self.store.data.settings;
        let old = Hotkey::parse(match target {
            ChordTarget::Capture => &settings.capture_hotkey,
            ChordTarget::Summon => &settings.summon_hotkey,
        })
        .unwrap_or(match target {
            ChordTarget::Capture => Hotkey::parse("Ctrl+Shift+Space").unwrap(),
            ChordTarget::Summon => Hotkey::parse("Ctrl+Alt+Space").unwrap(),
        });
        let other = Hotkey::parse(match target {
            ChordTarget::Capture => &settings.summon_hotkey,
            ChordTarget::Summon => &settings.capture_hotkey,
        })
        .unwrap_or(old);
        self.recording_chord = None;
        if new == other {
            self.status = "That shortcut already runs the other action.".into();
            self.settings_notice = self.status.clone();
            return;
        }
        // Register first; the native layer restores the old chord on conflict.
        if self.native.is_some()
            && let Err(error) = Native::set_hotkey(target.id(), new, old)
        {
            self.report(Err(error), "Shortcut saved.");
            self.settings_notice = self.status.clone();
            return;
        }
        let result = self.store.change(|data| {
            match target {
                ChordTarget::Capture => data.settings.capture_hotkey = new.label(),
                ChordTarget::Summon => data.settings.summon_hotkey = new.label(),
            }
            Ok(())
        });
        if result.is_err() && self.native.is_some() {
            let _ = Native::set_hotkey(target.id(), old, new);
        }
        self.report(result, "Shortcut saved.");
        self.settings_notice = self.status.clone();
    }

    fn reset_chords(&mut self) {
        self.recording_chord = None;
        for (target, label) in [
            (ChordTarget::Capture, "Ctrl+Shift+Space"),
            (ChordTarget::Summon, "Ctrl+Alt+Space"),
        ] {
            if let Ok(hotkey) = Hotkey::parse(label) {
                self.apply_chord(target, hotkey);
            }
        }
    }

    fn adjust_timing(&mut self, interval: bool, delta: i32) {
        let result = self.store.change(|data| {
            if interval {
                let value = data.settings.shift_tap_interval_ms as i32 + delta;
                data.settings.shift_tap_interval_ms = value.clamp(150, 1000) as u32;
            } else {
                let value = data.settings.shift_hold_limit_ms as i32 + delta;
                data.settings.shift_hold_limit_ms = value.clamp(100, 1000) as u32;
            }
            Ok(())
        });
        if result.is_ok()
            && let Some(native) = &self.native
        {
            native.gestures(&self.store.data.settings);
        }
        self.report(result, "Timing saved.");
        self.settings_notice = self.status.clone();
    }

    fn open_section_switcher(&mut self) {
        self.section_switch_open = true;
        self.section_switch_query = TextEdit::default();
    }

    fn section_switch_matches(&self) -> Vec<Uuid> {
        let query = self.section_switch_query.text.to_lowercase();
        self.store
            .data
            .sections
            .iter()
            .filter(|section| query.is_empty() || section.name.to_lowercase().contains(&query))
            .map(|section| section.id)
            .collect()
    }

    fn switch_section(&mut self, id: Uuid) {
        let name = self
            .store
            .data
            .sections
            .iter()
            .find(|section| section.id == id)
            .map(|section| section.name.clone())
            .unwrap_or_default();
        let result = self.store.change(|data| {
            data.settings.active_section = id;
            Ok(())
        });
        if result.is_ok() {
            self.section_switch_open = false;
            self.section_switch_query = TextEdit::default();
            self.all = true;
            self.status = format!("Active section: {name}.");
        } else {
            self.report(result, "");
        }
    }

    fn pick_first_switch_match(&mut self) {
        if let Some(id) = self.section_switch_matches().first().copied() {
            self.switch_section(id);
        }
    }

    /// Escape ladder (GPUI `escape`): panels first, then selection, then hide.
    fn escape_ladder(&mut self) -> bool {
        if self.drawing_open && self.sketch.text_anchor.is_some() {
            self.cancel_sketch_text();
        } else if self.section_switch_open {
            self.section_switch_open = false;
            self.section_switch_query = TextEdit::default();
        } else if self.section_open || self.drawing_open {
            self.section_open = false;
            self.drawing_open = false;
        } else if !self.selected.is_empty() {
            self.selected.clear();
        } else if let Some(native) = &self.native {
            native.hide();
        } else {
            return false;
        }
        true
    }

    fn composer_is_open(&self) -> bool {
        self.composer_open
            || self.editing.is_some()
            || !self.pending.is_empty()
            || !self.composer.text.is_empty()
    }

    fn draft_placeholder(&self) -> String {
        let section = self
            .store
            .data
            .sections
            .iter()
            .find(|s| s.id == self.store.data.settings.active_section)
            .map(|s| s.name.as_str())
            .unwrap_or("Inbox");
        format!("Add a note or a prompt ({section})")
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// Maps a key event to a global chord, or `None` when it cannot be one
/// (modifier alone, plain typing key, or Escape, which cancels recording).
fn chord_from_event(ev: &KeyEvent) -> Option<Hotkey> {
    let mut mods = 0;
    if ev.mods.ctrl || ev.mods.cmd {
        mods |= HOTKEY_CTRL;
    }
    if ev.mods.alt {
        mods |= HOTKEY_ALT;
    }
    if ev.mods.shift {
        mods |= HOTKEY_SHIFT;
    }
    if ev.mods.logo {
        mods |= HOTKEY_WIN;
    }
    if mods & (HOTKEY_CTRL | HOTKEY_ALT | HOTKEY_WIN) == 0 {
        return None;
    }
    let vk = match &ev.key {
        Key::Command(c) => {
            let c = c.to_ascii_uppercase();
            match c {
                'A'..='Z' | '0'..='9' => c as u16,
                ',' => 0xBC,
                '.' => 0xBE,
                ';' => 0xBA,
                '\'' => 0xDE,
                '[' => 0xDB,
                ']' => 0xDD,
                '\\' => 0xDC,
                '-' => 0xBD,
                '=' => 0xBB,
                '/' => 0xBF,
                '`' => 0xC0,
                _ => return None,
            }
        }
        Key::Text(t) if t == " " => 0x20,
        Key::Function(n) => 0x6F + u16::from(*n),
        Key::Enter => 0x0D,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Left => 0x25,
        Key::Up => 0x26,
        Key::Right => 0x27,
        Key::Down => 0x28,
        Key::Insert => 0x2D,
        _ => return None,
    };
    let hotkey = Hotkey { mods, vk };
    hotkey.validate().ok().map(|()| hotkey)
}

/// A single-line `# Name` / `## Name` composer draft: section command, not a note.
fn section_command(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.contains('\n') {
        return None;
    }
    let name = trimmed
        .strip_prefix("## ")
        .or_else(|| trimmed.strip_prefix("# "))?
        .trim();
    (!name.is_empty() && name.len() <= 160).then(|| name.to_string())
}

/// Window-wide capture (runs before focused routing, skipped during IME
/// composition): quit, Escape ladder, and focus jumps work from anywhere.
/// In the settings window only Ctrl+Q applies (its own capture closes on
/// Escape); everything else belongs to that window's spec handler.
fn on_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(tx.window_key(), Some("settings") | Some("sketch")) {
        if ev.is_command('q') {
            tx.quit();
            return true;
        }
        return false;
    }
    if ev.is_command('q') {
        tx.quit();
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        return s.escape_ladder();
    }
    if ev.is_command('k') {
        s.open_section_switcher();
        tx.focus("section-switch", false);
        return true;
    }
    if ev.is_command('f') {
        tx.focus("search", false);
        return true;
    }
    if ev.is_command('n') {
        s.composer_open = true;
        tx.focus("composer", false);
        return true;
    }
    false
}

fn settings_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(target) = s.recording_chord {
        if matches!(ev.key, Key::Escape) {
            s.recording_chord = None;
            s.settings_notice = "Shortcut unchanged.".into();
            return true;
        }
        match chord_from_event(ev) {
            Some(hotkey) => s.apply_chord(target, hotkey),
            None => {
                s.settings_notice = "Press Ctrl, Alt, or Win plus a key. Esc cancels.".into();
            }
        }
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        tx.close_window();
        return true;
    }
    if ev.is_command('q') {
        tx.quit();
        return true;
    }
    false
}

fn sketch_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Escape) {
        if s.sketch.text_anchor.is_some() {
            s.cancel_sketch_text();
        } else {
            s.commit_sketch_text();
            tx.close_window();
        }
        return true;
    }
    if ev.is_command('q') {
        tx.quit();
        return true;
    }
    false
}

/// Fallback routing: keys a focused control passed up (or every key with no
/// focus). Composer Ctrl+Enter never reaches here — the editor submits via
/// `on_submit`. A focused editor likewise consumes its own Ctrl+C first.
fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Enter) && ev.mods.cmd {
        if s.selected.is_empty() {
            return false;
        }
        s.send_notes(tx);
        return true;
    }
    if ev.is_command('c') && !tx.text_focused() {
        if s.selected.is_empty() {
            return false;
        }
        s.copy_notes(tx);
        return true;
    }
    if ev.is_command('m') && !tx.text_focused() {
        s.merge_notes();
        return true;
    }
    false
}

/// Drains the same `NativeEvent` channel the GPUI app polls every 100 ms.
fn poll_events(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let Some(native) = &s.native else {
        return false;
    };
    let mut changed = false;
    while let Ok(event) = native.events.try_recv() {
        match event {
            NativeEvent::Captured(text, source) => match s.store.add(text, source, vec![]) {
                Ok(id) => {
                    s.selected = HashSet::from([id]);
                    s.status = "Captured to your active section.".into();
                }
                Err(e) => s.status = e.to_string(),
            },
            NativeEvent::CaptureRequest(source) => native.capture(source),
            NativeEvent::Show => {
                native.show();
                s.composer_open = true;
                tx.focus("composer", false);
            }
            NativeEvent::Quit => tx.quit(),
            NativeEvent::Toggle => {
                if native.is_focused() {
                    native.hide();
                } else {
                    native.show();
                    s.composer_open = true;
                    tx.focus("composer", false);
                }
            }
            NativeEvent::Status(message) | NativeEvent::Attention(message) => {
                s.status = message;
            }
        }
        changed = true;
    }
    changed
}

// ---------------------------------------------------------------------------
// Context menus
// ---------------------------------------------------------------------------

fn confirm_dialog(title: &str, detail: &str, ok: &str) -> bool {
    // Synchronous modal, same blocking shape as GPUI's rfd MessageDialog.
    MessageDialog::warning(title)
        .detail(detail)
        .ok_cancel(ok, "Cancel")
        .show()
        == Some(0)
}

fn open_note_menu(s: &mut State, id: Uuid, press: PointerPress, tx: &mut Tx) {
    let Some(note) = s.store.data.notes.iter().find(|n| n.id == id).cloned() else {
        return;
    };
    let done = note.done;
    let expanded = !s.collapsed.contains(&id);
    let selected_count = s.selected.len();
    let mut move_menu = PopupMenu::new();
    for section in &s.store.data.sections {
        move_menu = move_menu.item(PopupItem::new(
            format!("move-{}", section.id),
            section.name.clone(),
        ));
    }
    let menu = PopupMenu::new()
        .item(PopupItem::new("copy", "Copy"))
        .item(PopupItem::new("copy-list", "Copy as List"))
        .separator()
        .item(PopupItem::new(
            "toggle-done",
            if done {
                "Mark as Not Done"
            } else {
                "Mark as Done"
            },
        ))
        .item(PopupItem::new(
            "expand",
            if expanded { "Collapse" } else { "Expand" },
        ))
        .separator()
        .item(PopupItem::new("edit", "Edit"))
        .item(PopupItem::new("merge", "Merge Notes").enabled(selected_count >= 2))
        .item(PopupItem::new("send", "Send to Previous App"))
        .submenu("Move to", move_menu)
        .separator()
        .item(PopupItem::new("delete", "Delete"));
    tx.popup_menu(menu, press, move |s: &mut State, picked, tx: &mut Tx| match picked {
        Some("copy") => s.copy_notes(tx),
        Some("copy-list") => s.copy_as_list(tx),
        Some("toggle-done") => s.mark_selected_done(!done),
        Some("expand") => {
            if !s.collapsed.insert(id) {
                s.collapsed.remove(&id);
            }
        }
        Some("edit") => {
            let text = s
                .store
                .data
                .notes
                .iter()
                .find(|n| n.id == id)
                .map(|n| n.text.clone())
                .unwrap_or_default();
            s.edit_note(id, text, tx);
        }
        Some("merge") => s.merge_notes(),
        Some("send") => s.send_notes(tx),
        Some(picked) if picked.starts_with("move-") => {
            if let Ok(section_id) = picked["move-".len()..].parse::<Uuid>() {
                s.move_selected(section_id);
            }
        }
        Some("delete")
            if confirm_dialog(
                "Delete selected notes?",
                "Attached files remain in your data folder. Export a backup if you want to keep these notes.",
                "Delete",
            ) =>
        {
            s.delete_selected(true);
        }
        _ => {}
    });
}

fn open_header_menu(s: &mut State, press: PointerPress, tx: &mut Tx) {
    let pin = s.store.data.settings.always_on_top;
    let show_done = s.show_done;
    let menu = PopupMenu::new()
        .item(PopupItem::new("settings", "Settings"))
        .separator()
        .item(PopupItem::new("new-section", "New section"))
        .item(PopupItem::new("show-done", "Show completed notes").checked(show_done))
        .item(PopupItem::new("capture", "Capture clipboard"))
        .separator()
        .item(PopupItem::new("pin", "Always on Top").checked(pin))
        .item(PopupItem::new("hide", "Hide Window"))
        .item(PopupItem::new("quit", "Quit OpenCopper"));
    tx.popup_menu(
        menu,
        press,
        |s: &mut State, picked, tx: &mut Tx| match picked {
            Some("settings") => s.open_settings(),
            Some("new-section") => {
                s.section_open = true;
                tx.focus("section-name", false);
            }
            Some("show-done") => {
                s.show_done = !s.show_done;
                s.selected.clear();
            }
            Some("capture") => s.capture_clipboard(tx),
            Some("pin") => s.toggle_pin(),
            Some("hide") => {
                if let Some(native) = &s.native {
                    native.hide();
                }
            }
            Some("quit") => tx.quit(),
            _ => {}
        },
    );
}

// ---------------------------------------------------------------------------
// Chrome components
// ---------------------------------------------------------------------------

fn small() -> tok::TextStyle {
    tok::TextStyle::new(11.0, 400.0)
}

#[derive(Clone, Copy)]
enum ChromeIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
    Search,
    Plus,
}

/// Vector chrome icons matching the GPUI app's canvas-drawn icons:
/// 1.2pt strokes in a 14pt box, MUTED.
fn chrome_icon(icon: ChromeIcon) -> El {
    chrome_icon_colored(icon, c(MUTED))
}

fn chrome_icon_colored(icon: ChromeIcon, stroke: Color) -> El {
    let shape = match icon {
        ChromeIcon::Minimize => {
            Shape::new().line([3.0, 7.0], [11.0, 7.0], 1.2, LineCap::Butt, stroke)
        }
        ChromeIcon::Maximize => Shape::new().stroke(
            [
                [3.0, 3.0],
                [11.0, 3.0],
                [11.0, 11.0],
                [3.0, 11.0],
                [3.0, 3.0],
            ],
            1.2,
            stroke,
        ),
        ChromeIcon::Restore => Shape::new()
            .stroke(
                [[3.0, 4.5], [9.5, 4.5], [9.5, 11.0], [3.0, 11.0], [3.0, 4.5]],
                1.2,
                stroke,
            )
            .stroke([[5.0, 2.0], [12.0, 2.0], [12.0, 9.0]], 1.2, stroke),
        ChromeIcon::Close => Shape::new()
            .line([4.0, 4.0], [10.0, 10.0], 1.2, LineCap::Butt, stroke)
            .line([10.0, 4.0], [4.0, 10.0], 1.2, LineCap::Butt, stroke),
        ChromeIcon::Search => {
            let circle: Vec<[f32; 2]> = (0..=24)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 24.0;
                    [6.0 + 4.0 * a.cos(), 6.0 + 4.0 * a.sin()]
                })
                .collect();
            Shape::new().stroke(circle, 1.2, stroke).line(
                [9.0, 9.0],
                [13.0, 13.0],
                1.2,
                LineCap::Butt,
                stroke,
            )
        }
        ChromeIcon::Plus => Shape::new()
            .line([7.0, 3.0], [7.0, 11.0], 1.3, LineCap::Round, stroke)
            .line([3.0, 7.0], [11.0, 7.0], 1.3, LineCap::Round, stroke),
    };
    canvas(shape.view_box(14.0, 14.0)).size(14.0, 14.0)
}

fn caption_button(icon: ChromeIcon, label: &'static str, action: WindowAction) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        // Square hover slot; the pill's clip_rounded defines the outer curve,
        // mirroring the GPUI shared-pill hover.
        .hover_fill(c("#d5dade"))
        .on_press(move |_s: &mut State| window_action(action))
        .child(chrome_icon(icon))
}

fn caption_button_tx(
    icon: ChromeIcon,
    label: &'static str,
    handler: impl Fn(&mut Tx) + 'static,
) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        .hover_fill(c("#d5dade"))
        .on_press(move |_s: &mut State, tx: &mut Tx| handler(tx))
        .child(chrome_icon(icon))
}

fn glass_caption_button(
    icon: ChromeIcon,
    label: &'static str,
    handler: impl Fn(&mut Tx) + 'static,
) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        .radius(15.0)
        .hover_fill(c("#ffffff").alpha(0.42))
        .on_press(move |_s: &mut State, tx: &mut Tx| handler(tx))
        .child(chrome_icon_colored(icon, c("#3a4248")))
}

fn text_button(key: &'static str, label: &'static str, fg: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(6.0)
        .px(8.0)
        .py(4.0)
        .hover_fill(c("#dce1e5"))
        .child(text(label).font(type_::LABEL).color(c(fg)))
}

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

/// View-side flags for one note card (selection, drag state, thumbnails).
struct NoteCardView<'a> {
    selected: bool,
    collapsed: bool,
    animations: bool,
    entered: bool,
    dragging: bool,
    drop_highlight: bool,
    previews: &'a [Option<AttachmentPreview>],
}

fn note_card(note: &Note, view: &NoteCardView) -> El {
    let selected = view.selected;
    let collapsed = view.collapsed;
    let animations = view.animations;
    let entered = view.entered;
    let dragging = view.dragging;
    let drop_highlight = view.drop_highlight;
    let attachment_previews = view.previews;
    let id = note.id;
    let done = note.done;
    let check = el()
        .key("check")
        .role("button")
        .label("Toggle done")
        .size(16.0, 16.0)
        .radius(8.0)
        .border(1.0, c(if done { ACCENT } else { MUTED }))
        .fill(if done { c(ACCENT) } else { Color::TRANSPARENT })
        .center()
        .child(
            text(if done { "✓" } else { "" })
                .font(small())
                .color(Color::WHITE),
        )
        .on_press(move |s: &mut State| {
            let result = s.store.change(|d| {
                if let Some(n) = d.notes.iter_mut().find(|n| n.id == id) {
                    n.done = !n.done;
                }
                Ok(())
            });
            if result.is_ok() {
                s.selected.remove(&id);
            }
        });
    // Upstream's own tests render via MarkdownStyle (not build(&Kit)) with
    // min_w(0) on the markdown element inside a width-constrained box.
    let style = MarkdownStyle::neutral(false);
    let markdown = Markdown::new(note.text.clone())
        .render(&style)
        .key(format!("md/{id}"))
        .min_w(0.0);
    let body_text = if collapsed {
        el().key("body-text")
            .w_full()
            .min_w(0.0)
            .max_h(54.0)
            .clip_soft(0.0)
            .child(markdown)
    } else {
        el().key("body-text").w_full().min_w(0.0).child(markdown)
    };
    let mut body = col()
        .key("body")
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(body_text);
    for (attachment, preview) in note.attachments.iter().zip(attachment_previews.iter()) {
        let attachment_id = attachment.id.clone();
        let open = {
            let attachment_id = attachment_id.clone();
            move |s: &mut State, tx: &mut Tx| {
                if let Ok(path) = s.store.attachment_path(&attachment_id)
                    && let Err(e) = tx.open_path(path)
                {
                    s.status = e.to_string();
                }
            }
        };
        let drag_id = attachment_id.clone();
        let chip = match preview {
            Some(preview) => el()
                .key(format!("file/{}", attachment.id))
                .role("button")
                .label("Open attachment")
                .radius(8.0)
                .hover_fill(c("#ffffff").alpha(0.5))
                .drag_out(move |s: &State| {
                    s.store
                        .attachment_path(&drag_id)
                        .ok()
                        .filter(|p| p.is_file())
                        .map(|p| DragItem::new().file(&p))
                })
                .on_drag_end(|s: &mut State, outcome, _tx: &mut Tx| {
                    if matches!(
                        outcome,
                        DragOutcome::Copied | DragOutcome::Moved | DragOutcome::Linked
                    ) {
                        s.status = "Attachment dragged out.".into();
                    }
                })
                .on_press(open)
                .child(
                    col()
                        .gap(4.0)
                        .child(attachment_thumb(preview))
                        .child(text(attachment.name.clone()).font(small()).color(c(MUTED))),
                ),
            None => el()
                .key(format!("file/{}", attachment.id))
                .role("button")
                .label("Open attachment")
                .radius(6.0)
                .px(8.0)
                .py(4.0)
                .hover_fill(c("#dce1e5"))
                .drag_out(move |s: &State| {
                    s.store
                        .attachment_path(&drag_id)
                        .ok()
                        .filter(|p| p.is_file())
                        .map(|p| DragItem::new().file(&p))
                })
                .on_drag_end(|s: &mut State, outcome, _tx: &mut Tx| {
                    if matches!(
                        outcome,
                        DragOutcome::Copied | DragOutcome::Moved | DragOutcome::Linked
                    ) {
                        s.status = "Attachment dragged out.".into();
                    }
                })
                .on_press(open)
                .child(
                    text(format!("↗ {}", attachment.name))
                        .font(type_::LABEL)
                        .color(c(ACCENT)),
                ),
        };
        body = body.child(chip);
    }
    let mut card = el()
        .key(format!("note/{id}"))
        .role("button")
        .label("Select note")
        .w_full()
        .radius(WINDOW_RADIUS)
        .border(
            2.0,
            if selected || drop_highlight {
                c(ACCENT)
            } else {
                Color::TRANSPARENT
            },
        )
        .opacity(if dragging { 0.55 } else { 1.0 })
        .cursor(if dragging {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .fill(c(CARD))
        .px(12.0)
        .py(9.0)
        .child(row().w_full().gap(8.0).child(check).child(body))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let mods: Mods = tx.mods();
            if mods.ctrl || mods.cmd {
                if !s.selected.insert(id) {
                    s.selected.remove(&id);
                }
            } else {
                s.selected.clear();
                s.selected.insert(id);
            }
        })
        .on_secondary_press(move |s: &mut State, press, tx: &mut Tx| {
            if !s.selected.contains(&id) {
                s.selected.clear();
                s.selected.insert(id);
            }
            tx.focus("root", false);
            open_note_menu(s, id, press, tx);
        })
        .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
            s.note_rects.insert(id, rect);
            tx.live_only();
        })
        .on_drag(move |s: &mut State, d, tx: &mut Tx| {
            if tx.button() != PointerButton::Primary {
                return;
            }
            match d.phase {
                Phase::Down => {
                    if let Some(rect) = s.note_rects.get(&id).copied() {
                        let start = (rect[0] + d.start_x, rect[1] + d.start_y);
                        s.note_drag = Some(NoteDrag {
                            id,
                            start_pointer: start,
                            pointer: start,
                            active: false,
                            target: None,
                        });
                    }
                }
                Phase::Move => {
                    let Some(start) = s.note_drag.as_ref().map(|drag| drag.start_pointer) else {
                        return;
                    };
                    let pointer = (start.0 + d.dx, start.1 + d.dy);
                    let active = (d.dx * d.dx + d.dy * d.dy).sqrt() > 6.0;
                    let target = if active {
                        s.drop_target_at(pointer.1)
                    } else {
                        None
                    };
                    if let Some(drag) = s.note_drag.as_mut() {
                        drag.pointer = pointer;
                        drag.active = active;
                        drag.target = target;
                    }
                }
                Phase::Up => {
                    let drag = s.note_drag.take();
                    if d.cancelled() {
                        return;
                    }
                    if let Some(drag) = drag
                        && drag.active
                        && let Some(target) = drag.target
                    {
                        match s.store.move_note(drag.id, target.section_id, target.before) {
                            Ok(()) => s.status = "Note moved.".into(),
                            Err(e) => s.status = e.to_string(),
                        }
                    }
                }
            }
        });
    if animations {
        // Selection border fade + collapse layout springs (GPUI Motion).
        card = card.frame_motion(Curve::tween(0.18, Easing::EASE_OUT));
        if !entered {
            card = card
                .transition(Transition::offset(0.0, 4.0).combined(Transition::opacity()))
                .transition_motion(
                    Curve::tween(0.18, Easing::EASE_OUT),
                    Curve::tween(0.18, Easing::EASE_OUT),
                )
                .on_mount(move |s: &mut State, _tx: &mut Tx| {
                    s.entered.insert(id);
                });
        }
    }
    card
}

// ---------------------------------------------------------------------------
// Sketch panel
// ---------------------------------------------------------------------------

fn sketch_panel(s: &State, fullscreen: bool, in_window: bool, animations: bool) -> El {
    let tool_button = |key: &'static str, label: &'static str, tool: Tool| {
        el().key(key)
            .role("button")
            .label(label)
            .radius(6.0)
            .px(5.0)
            .py(4.0)
            .fill(if s.sketch.tool == tool {
                c("#dce1e5")
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(c("#dce1e5"))
            .child(text(label).font(type_::LABEL).color(c(INK)))
            .on_press(move |s: &mut State| {
                if s.sketch.tool == Tool::Text && tool != Tool::Text {
                    s.commit_sketch_text();
                }
                s.sketch.tool = tool;
            })
    };
    let mut colors = row().key("sketch-colors").gap(8.0);
    for (i, color) in [ACCENT, INK, "#64876d", "#557ab1", "#c05555"]
        .iter()
        .enumerate()
    {
        let hex = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x007aff);
        let active = s.sketch.color == hex;
        colors = colors.child(
            el().key(format!("color-{i}"))
                .role("button")
                .label("Sketch color")
                .size(18.0, 18.0)
                .radius(9.0)
                .fill(c(color))
                .border(
                    2.0,
                    if active {
                        c(ACCENT)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .on_press(move |s: &mut State| s.sketch.color = hex),
        );
    }
    let canvas_el = canvas(s.sketch.shape())
        .key("sketch-canvas")
        .w_full()
        .radius(WINDOW_RADIUS)
        .fill(Color::WHITE)
        .border(1.0, c(LINE))
        .clip_rounded(WINDOW_RADIUS)
        .cursor(Cursor::Crosshair)
        .pointer_buttons([PointerButton::Secondary])
        .on_drag(|s: &mut State, d, tx| match tx.button() {
            PointerButton::Secondary => match d.phase {
                Phase::Down => s.sketch.pan_start = s.sketch.pan,
                Phase::Move => {
                    s.sketch.pan = (
                        s.sketch.pan_start.0 - d.dx / d.w.max(1.0) / s.sketch.zoom,
                        s.sketch.pan_start.1 - d.dy / d.h.max(1.0) / s.sketch.zoom,
                    );
                }
                Phase::Up => {
                    if d.cancelled() {
                        s.sketch.pan = s.sketch.pan_start;
                    } else {
                        s.persist_sketch();
                    }
                }
            },
            _ => {
                let p = (
                    (s.sketch.pan.0 + d.x / d.w.max(1.0) / s.sketch.zoom).clamp(-2.0, 3.0),
                    (s.sketch.pan.1 + d.y / d.h.max(1.0) / s.sketch.zoom).clamp(-2.0, 3.0),
                );
                match d.phase {
                    Phase::Down => {
                        if s.sketch.tool == Tool::Text {
                            s.commit_sketch_text();
                            s.sketch.text_anchor = Some(p);
                            s.sketch.text_edit = TextEdit::default();
                            tx.focus("sketch-text-input", false);
                        } else {
                            s.sketch.down(p);
                        }
                    }
                    Phase::Up => {
                        if s.sketch.tool != Tool::Text {
                            s.sketch.moved(p);
                            s.persist_sketch();
                        }
                    }
                    _ => {
                        if s.sketch.tool != Tool::Text {
                            s.sketch.moved(p);
                        }
                    }
                }
            }
        })
        .on_layout(|s: &mut State, r: [f32; 4]| {
            s.sketch.view_size = (r[2], r[3]);
        })
        .on_wheel(|s: &mut State, ev, _tx| {
            // Two-finger touchpad scroll (and mouse wheel over the canvas):
            // content follows the fingers, so pan moves against the delta.
            let (w, h) = if s.sketch.view_size.0 > 0.0 {
                s.sketch.view_size
            } else {
                (384.0, 300.0)
            };
            s.sketch.pan.0 -= (ev.dx / w) / s.sketch.zoom;
            s.sketch.pan.1 -= (ev.dy / h) / s.sketch.zoom;
            if matches!(ev.phase, GesturePhase::Ended) {
                s.persist_sketch();
            }
            true
        })
        .on_magnify(|s: &mut State, ev, _tx| {
            // Trackpad pinch (and Ctrl+wheel): zoom about the view center.
            s.sketch.zoom_about_center(1.0 + ev.delta);
            if matches!(ev.phase, GesturePhase::Ended) {
                s.persist_sketch();
            }
            true
        });
    let canvas_el = canvas_el.w_full().h_full();
    // Text labels and the in-progress text field overlay the canvas. World
    // point (wx, wy) maps to canvas points (wx - pan) * zoom * (view_w,
    // view_h), matching the stretched Shape view_box and the drag mapping.
    let (view_w, view_h) = if s.sketch.view_size.0 > 0.0 && s.sketch.view_size.1 > 0.0 {
        s.sketch.view_size
    } else {
        (384.0, 300.0)
    };
    let to_canvas = |p: (f32, f32)| {
        (
            (p.0 - s.sketch.pan.0) * s.sketch.zoom * view_w,
            (p.1 - s.sketch.pan.1) * s.sketch.zoom * view_h,
        )
    };
    let mut canvas_wrap = el()
        .key("sketch-canvas-wrap")
        .w_full()
        .grow(1.0)
        .min_h(if in_window { 200.0 } else { 180.0 })
        .radius(WINDOW_RADIUS)
        .clip_rounded(WINDOW_RADIUS)
        .child(canvas_el);
    for &index in &effective_stroke_indices(&s.sketch.strokes) {
        let stroke = &s.sketch.strokes[index];
        if stroke.tool != Tool::Text {
            continue;
        }
        let Some(anchor) = stroke.points.first().copied() else {
            continue;
        };
        let (sx, sy) = to_canvas(anchor);
        let size_pt =
            (text_font_px(stroke) * s.sketch.zoom * (view_h / SKETCH_H)).clamp(8.0, 160.0);
        let color = rune::color::hex(&format!("#{:06x}", stroke.color)).unwrap_or(Color::BLACK);
        canvas_wrap = canvas_wrap.child(
            el().key(format!("sketch-text-{index}"))
                .absolute(sx, sy)
                .inert()
                .child(
                    text(stroke.text.clone())
                        .font(tok::TextStyle::new(size_pt, 400.0))
                        .color(color),
                ),
        );
    }
    if s.sketch.tool == Tool::Text
        && let Some(anchor) = s.sketch.text_anchor
    {
        let (sx, sy) = to_canvas(anchor);
        let input_w = 180.0f32.min((view_w - 8.0).max(60.0));
        let ix = sx.clamp(4.0, (view_w - input_w - 4.0).max(4.0));
        let iy = sy.clamp(4.0, (view_h - 32.0).max(4.0));
        let color = rune::color::hex(&format!("#{:06x}", s.sketch.color)).unwrap_or(Color::BLACK);
        canvas_wrap = canvas_wrap.child(
            el().key("sketch-text-input-wrap").absolute(ix, iy).child(
                text_input(&s.sketch.text_edit, type_::BODY)
                    .key("sketch-text-input")
                    .label("Sketch text")
                    .placeholder("Text", c(MUTED))
                    .color(color)
                    .single_line()
                    .w(input_w)
                    .h(28.0)
                    .on_edit(|s: &mut State| &mut s.sketch.text_edit)
                    .on_submit(|s: &mut State, _tx: &mut Tx| s.commit_sketch_text()),
            ),
        );
    }
    let canvas_el = canvas_wrap;
    let mut panel = col()
        .key("sketch-panel")
        .w_full()
        .gap(12.0)
        .px(14.0)
        .pb(14.0);
    panel = panel.h_full();
    if !in_window {
        panel = panel.child(
            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .child(text("A quick sketch").font(type_::BODY).color(c(INK)))
                .child(el().grow(1.0))
                .child(
                    text_button("sketch-popout", "Pop out", MUTED)
                        .on_press(|s: &mut State| s.open_sketch_window()),
                )
                .child(
                    text_button(
                        "sketch-fullscreen",
                        if fullscreen {
                            "Exit fullscreen"
                        } else {
                            "Fullscreen"
                        },
                        MUTED,
                    )
                    .on_press(move |_s: &mut State, tx: &mut Tx| tx.set_full_screen(!fullscreen)),
                )
                .child(
                    text_button("close-sketch", "×", MUTED).on_press(|s: &mut State| {
                        s.commit_sketch_text();
                        s.drawing_open = false;
                    }),
                ),
        );
    }
    let mut panel = panel
        .child(
            row()
                .key("sketch-tools")
                .gap(2.0)
                .child(tool_button("tool-pen", "Pen", Tool::Pen))
                .child(tool_button("tool-line", "Line", Tool::Line))
                .child(tool_button("tool-arrow", "Arrow", Tool::Arrow))
                .child(tool_button("tool-box", "Box", Tool::Box))
                .child(tool_button("tool-ellipse", "Circle", Tool::Ellipse))
                .child(tool_button("tool-text", "Text", Tool::Text))
                .child(tool_button("tool-eraser", "Eraser", Tool::Eraser)),
        )
        .child(
            row()
                .key("sketch-actions")
                .gap(4.0)
                .center_y()
                .child(colors)
                .child(el().grow(1.0))
                .child(
                    text_button("tool-undo", "Undo", MUTED).on_press(|s: &mut State| {
                        if s.sketch.text_anchor.is_some() {
                            s.cancel_sketch_text();
                        } else {
                            s.sketch.strokes.pop();
                            s.persist_sketch();
                        }
                    }),
                )
                .child(
                    text_button("tool-reset-view", "Reset view", MUTED).on_press(
                        |s: &mut State| {
                            s.sketch.pan = (0.0, 0.0);
                            s.sketch.zoom = 1.0;
                        },
                    ),
                ),
        )
        .child(canvas_el)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text_button("copy-sketch", "Copy image", MUTED)
                        .on_press(|s: &mut State, tx: &mut Tx| s.copy_sketch_image(tx)),
                )
                .child(el().grow(1.0))
                .child(
                    el().key("attach-sketch")
                        .role("button")
                        .label("Attach sketch")
                        .radius(6.0)
                        .px(8.0)
                        .py(4.0)
                        .fill(c(INK))
                        .hover_fill(c("#3a4147"))
                        .on_press(|s: &mut State| s.attach_sketch())
                        .child(text("Attach sketch").font(type_::LABEL).color(c(CARD))),
                ),
        );
    if animations {
        panel = panel
            .transition(Transition::offset(0.0, 6.0).combined(Transition::opacity()))
            .transition_motion(
                Curve::tween(0.18, Easing::EASE_OUT),
                Curve::tween(0.18, Easing::EASE_OUT),
            );
    }
    panel
}

// ---------------------------------------------------------------------------
// Sketch window (detached shared window over the same State)
// ---------------------------------------------------------------------------

fn sketch_on_close(s: &mut State, _tx: &mut Tx) {
    s.commit_sketch_text();
    // Closing or docking the sketch window returns to the in-app panel.
    s.drawing_open = true;
}

fn sketch_on_visibility(s: &mut State, visible: bool, _tx: &mut Tx) {
    if visible {
        s.sketch_window_open = true;
    } else if s.sketch_window_open {
        s.sketch_window_open = false;
        s.drawing_open = true;
    }
}

fn sketch_window_view(s: &State, cx: &mut Cx<State>) -> El {
    let maximized = cx.is_maximized();
    let fullscreen = cx.is_full_screen();
    let outer = if fullscreen {
        0.0
    } else {
        window_radius(maximized)
    };
    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
    col()
        .key("sketch-root")
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .border(0.5, c(WINDOW_BORDER))
        .fill(c(BG))
        .child(
            row()
                .key("sketch-window-header")
                .window_drag()
                .w_full()
                .px(14.0)
                .py(14.0)
                .gap(6.0)
                .center_y()
                .child(text("Sketch").font(type_::BODY).color(c(INK)))
                .child(el().grow(1.0))
                .child(
                    text_button(
                        "sketch-window-fullscreen",
                        if fullscreen {
                            "Exit fullscreen"
                        } else {
                            "Fullscreen"
                        },
                        MUTED,
                    )
                    .on_press(move |_s: &mut State, tx: &mut Tx| tx.set_full_screen(!fullscreen)),
                )
                .child(text_button("sketch-dock", "Dock", MUTED).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        s.commit_sketch_text();
                        s.drawing_open = true;
                        tx.close_window();
                    },
                ))
                .child(
                    row()
                        .key("sketch-caption-pill")
                        .radius(15.0)
                        .clip_rounded(15.0)
                        .fill(c(CARD))
                        .child(caption_button_tx(ChromeIcon::Minimize, "Minimize", |tx| {
                            tx.minimize()
                        }))
                        .child(caption_button_tx(maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(caption_button_tx(ChromeIcon::Close, "Close", |tx| {
                            tx.close_window()
                        })),
                ),
        )
        .child(
            el().key("sketch-window-body")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(sketch_panel(s, fullscreen, true, s.animations)),
        )
}

// ---------------------------------------------------------------------------
// Settings window (shared state with the primary window)
// ---------------------------------------------------------------------------

/// One row inside a glass group. Rows carry no fill of their own, so the
/// blurred desktop bleeds through the whole group.
fn glass_row() -> El {
    row().w_full().px(16.0).py(11.0)
}

/// Translucent keycap / button matching the glass group material.
fn glass_button(key: &'static str, label: &'static str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(8.0)
        .px(10.0)
        .py(5.0)
        .fill(c("#ffffff").alpha(0.34))
        .border(0.5, c("#ffffff").alpha(0.48))
        .hover_fill(c("#ffffff").alpha(0.55))
        .box_shadow(Shadow {
            y: 0.5,
            blur: 1.5,
            color: c("#000000").alpha(0.07),
            ..Shadow::default()
        })
        .child(text(label).font(type_::LABEL).color(c(INK)))
}

/// A small translucent keycap (shortcut and chord labels).
fn glass_keycap(label: &str, fg: Color) -> El {
    el().radius(7.0)
        .px(9.0)
        .py(4.0)
        .fill(c("#ffffff").alpha(0.32))
        .border(0.5, c("#ffffff").alpha(0.46))
        .child(text(label.to_string()).font(small()).color(fg))
}

/// macOS-style inset group: a soft translucent panel with hairline dividers.
fn settings_group(title: &str, rows: Vec<El>) -> El {
    let mut body = col()
        .w_full()
        .radius(18.0)
        .clip_rounded(18.0)
        .fill(c("#000000").alpha(0.045))
        .gradient(c("#ffffff").alpha(0.10), c("#000000").alpha(0.015))
        .border(0.5, c("#ffffff").alpha(0.42))
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: c("#000000").alpha(0.06),
            ..Shadow::default()
        });
    for (index, row_el) in rows.into_iter().enumerate() {
        if index > 0 {
            body = body.child(
                row()
                    .w_full()
                    .px(16.0)
                    .child(el().grow(1.0).h(0.5).fill(c("#000000").alpha(0.11))),
            );
        }
        body = body.child(row_el);
    }
    col()
        .key(format!("group-{title}"))
        .w_full()
        .gap(7.0)
        .child(
            text(title)
                .font(tok::TextStyle::new(12.0, 600.0))
                .color(c(GLASS_LABEL))
                .px(4.0),
        )
        .child(body)
}

fn toggle_row(
    key: &'static str,
    label: &'static str,
    description: &'static str,
    enabled: bool,
    handler: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let knob = el()
        .size(17.0, 17.0)
        .radius(8.5)
        .fill(Color::WHITE)
        .box_shadow(Shadow {
            y: 0.5,
            blur: 1.5,
            color: c("#000000").alpha(0.22),
            ..Shadow::default()
        });
    let track = row()
        .key("track")
        .w(38.0)
        .h(22.0)
        .radius(11.0)
        .fill(if enabled {
            c(ACCENT)
        } else {
            c("#787880").alpha(0.26)
        })
        .border(
            0.5,
            if enabled {
                c("#ffffff").alpha(0.18)
            } else {
                c("#ffffff").alpha(0.46)
            },
        )
        .box_shadow(Shadow {
            y: 0.5,
            blur: 1.5,
            inset: true,
            color: c("#000000").alpha(0.10),
            ..Shadow::default()
        })
        .px(2.5)
        .center_y()
        .child(if enabled {
            row().w_full().child(el().grow(1.0)).child(knob)
        } else {
            row().w_full().child(knob)
        });
    glass_row()
        .key(key)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label).font(type_::BODY).color(c(INK)))
                .child(text(description).font(small()).wrap().color(c(GLASS_MUTED))),
        )
        .child(
            el().key(format!("{key}-switch"))
                .role("button")
                .label(label)
                .hover_fill(c("#ffffff").alpha(0.22))
                .radius(12.0)
                .on_press(handler)
                .child(track),
        )
}

fn timing_row(
    key: &'static str,
    label: &'static str,
    description: &'static str,
    value: u32,
    interval: bool,
) -> El {
    let step_button = |suffix: &'static str, glyph: &'static str, delta: i32| {
        el().key(format!("{key}-{suffix}"))
            .role("button")
            .label(label)
            .size(30.0, 28.0)
            .center()
            .radius(8.0)
            .fill(c("#ffffff").alpha(0.32))
            .border(0.5, c("#ffffff").alpha(0.46))
            .hover_fill(c("#ffffff").alpha(0.55))
            .box_shadow(Shadow {
                y: 0.5,
                blur: 1.5,
                color: c("#000000").alpha(0.07),
                ..Shadow::default()
            })
            .on_press(move |s: &mut State, _tx: &mut Tx| s.adjust_timing(interval, delta))
            .child(text(glyph).font(type_::LABEL).color(c(INK)))
    };
    glass_row()
        .key(key)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label).font(type_::BODY).color(c(INK)))
                .child(text(description).font(small()).wrap().color(c(GLASS_MUTED))),
        )
        .child(step_button("minus", "-", -50))
        .child(
            el().key(format!("{key}-value")).min_w(60.0).center().child(
                text(format!("{value} ms"))
                    .font(small())
                    .color(c(GLASS_MUTED)),
            ),
        )
        .child(step_button("plus", "+", 50))
}

fn chord_row(
    key: &'static str,
    label: &'static str,
    description: &'static str,
    current: &str,
    recording: bool,
    target: ChordTarget,
) -> El {
    glass_row()
        .key(key)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label).font(type_::BODY).color(c(INK)))
                .child(text(description).font(small()).wrap().color(c(GLASS_MUTED))),
        )
        .child(
            el().key(format!("{key}-chord"))
                .role("button")
                .label(label)
                .radius(8.0)
                .fill(if recording {
                    c(ACCENT).alpha(0.20)
                } else {
                    c("#ffffff").alpha(0.34)
                })
                .border(
                    0.5,
                    if recording {
                        c(ACCENT).alpha(0.60)
                    } else {
                        c("#ffffff").alpha(0.48)
                    },
                )
                .px(10.0)
                .py(5.0)
                .hover_fill(c("#ffffff").alpha(0.55))
                .box_shadow(Shadow {
                    y: 0.5,
                    blur: 1.5,
                    color: c("#000000").alpha(0.07),
                    ..Shadow::default()
                })
                .on_press(move |s: &mut State, _tx: &mut Tx| {
                    s.recording_chord = if s.recording_chord == Some(target) {
                        None
                    } else {
                        Some(target)
                    };
                })
                .child(
                    text(if recording {
                        "Press keys… Esc cancels"
                    } else {
                        current
                    })
                    .font(small())
                    .color(c(INK)),
                ),
        )
}

fn settings_view(s: &State, cx: &mut Cx<State>) -> El {
    let maximized = cx.is_maximized();
    let outer = window_radius(maximized);
    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
    let settings = &s.store.data.settings;
    let glass_ink = c(INK);
    let glass_muted = c(GLASS_MUTED);

    let general = col()
        .key("settings-general")
        .w_full()
        .gap(20.0)
        .child(settings_group(
            "Window",
            vec![
                toggle_row(
                    "pin",
                    "Always on top",
                    "Keep your notes above other windows.",
                    settings.always_on_top,
                    |s: &mut State, _tx| s.toggle_pin(),
                ),
                toggle_row(
                    "autostart",
                    "Start with Windows",
                    "Open OpenCopper when you sign in.",
                    settings.start_with_windows,
                    |s: &mut State, _tx| s.toggle_autostart(),
                ),
            ],
        ))
        .child(settings_group(
            "Capture shortcuts",
            vec![
                toggle_row(
                    "double-shift",
                    "Double-tap Left Shift",
                    "Capture selected text from another app.",
                    settings.double_shift,
                    |s: &mut State, _tx| s.toggle_double_shift(),
                ),
                toggle_row(
                    "right-shift",
                    "Double-tap Right Shift",
                    "Show or hide your notes window.",
                    settings.right_shift_toggle,
                    |s: &mut State, _tx| s.toggle_right_shift(),
                ),
                timing_row(
                    "tap-interval",
                    "Double-tap interval",
                    "How close together the two taps must be.",
                    settings.shift_tap_interval_ms,
                    true,
                ),
                timing_row(
                    "hold-limit",
                    "Tap hold limit",
                    "A press held longer than this is not a tap.",
                    settings.shift_hold_limit_ms,
                    false,
                ),
            ],
        ))
        .child(settings_group(
            "Backups",
            vec![
                el()
                    .key("backup-note")
                    .w_full()
                    .px(16.0)
                    .pt(12.0)
                    .pb(4.0)
                    .child(
                        text("Notes stay on this device. Backups include attachments.")
                            .font(small())
                            .wrap()
                            .color(c(GLASS_MUTED)),
                    ),
                row()
                    .key("backup-actions")
                    .w_full()
                    .px(16.0)
                    .py(12.0)
                    .gap(6.0)
                    .child(
                        el()
                            .key("export")
                            .role("button")
                            .label("Export backup")
                            .radius(8.0)
                            .px(9.0)
                            .py(5.0)
                            .fill(c("#ffffff").alpha(0.32))
                            .border(0.5, c("#ffffff").alpha(0.46))
                            .hover_fill(c("#ffffff").alpha(0.55))
                            .on_press(|_s: &mut State, tx: &mut Tx| {
                                let options = FileDialogOptions {
                                    title: "Export OpenCopper backup".into(),
                                    file_name: Some("OpenCopper-backup.json".into()),
                                    ..Default::default()
                                };
                                tx.save_file(options, |s: &mut State, result, _tx| {
                                    let r = match result {
                                        Ok(Some(path)) => s.store.export(&path),
                                        Ok(None) => Ok(()),
                                        Err(e) => Err(anyhow::anyhow!(e.to_string())),
                                    };
                                    s.report(r, "Backup exported, including attachments.");
                                    s.settings_notice = s.status.clone();
                                });
                            })
                            .child(text("Export backup").font(type_::LABEL).color(c(INK))),
                    )
                    .child(
                        el()
                            .key("import")
                            .role("button")
                            .label("Restore backup")
                            .radius(8.0)
                            .px(9.0)
                            .py(5.0)
                            .fill(c("#ffffff").alpha(0.32))
                            .border(0.5, c("#ffffff").alpha(0.46))
                            .hover_fill(c("#ffffff").alpha(0.55))
                            .on_press(|_s: &mut State, tx: &mut Tx| {
                                let options = FileDialogOptions {
                                    title: "Restore OpenCopper backup".into(),
                                    filters: vec![("OpenCopper backup".into(), vec!["json".into()])],
                                    ..Default::default()
                                };
                                tx.open_files(options, |s: &mut State, result, _tx| match result {
                                    Ok(Some(paths)) => {
                                        if let Some(path) = paths.first() {
                                            let path = path.clone();
                                            if confirm_dialog(
                                                "Restore OpenCopper backup?",
                                                "Replace your current notes? Your previous notes file will remain as notes.json.bak. Export a full backup first to preserve attachments separately.",
                                                "Restore",
                                            ) {
                                                let r = s.store.import(&path);
                                                if r.is_ok() {
                                                    s.attachment_previews.borrow_mut().clear();
                                                    if let Some(native) = &s.native {
                                                        native.gestures(&s.store.data.settings);
                                                    }
                                                }
                                                s.report(r, "Backup restored.");
                                                s.settings_notice = s.status.clone();
                                            }
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(e) => {
                                        s.status = format!("File dialog unavailable: {e}");
                                        s.settings_notice = s.status.clone();
                                    }
                                });
                            })
                            .child(text("Restore backup").font(type_::LABEL).color(c(INK))),
                    )
                    .child(
                        el()
                            .key("data-folder")
                            .role("button")
                            .label("Open data folder")
                            .radius(8.0)
                            .px(9.0)
                            .py(5.0)
                            .fill(c("#ffffff").alpha(0.32))
                            .border(0.5, c("#ffffff").alpha(0.46))
                            .hover_fill(c("#ffffff").alpha(0.55))
                            .on_press(|s: &mut State, tx: &mut Tx| {
                                let dir = s.store.directory.clone();
                                if let Err(e) = tx.open_path(dir) {
                                    s.status = e.to_string();
                                    s.settings_notice = s.status.clone();
                                }
                            })
                            .child(text("Open data folder").font(type_::LABEL).color(c(INK))),
                    ),
            ],
        ))
        .child(settings_group(
            "Updates",
            vec![{
                let (desc, button) = match &s.update {
                    UpdateState::Available { version, .. } => (
                        format!("Version {version} is available."),
                        el()
                            .key("settings-update-install")
                            .role("button")
                            .label("Download and install")
                            .radius(8.0)
                            .px(10.0)
                            .py(5.0)
                            .fill(c(ACCENT))
                            .hover_fill(c("#0066d6"))
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_download())
                            .child(
                                text("Download and install")
                                    .font(type_::LABEL)
                                    .color(Color::WHITE),
                            ),
                    ),
                    UpdateState::Downloading => (
                        "Downloading the latest release…".to_string(),
                        el()
                            .key("settings-update-busy")
                            .px(10.0)
                            .py(5.0)
                            .child(text("Updating…").font(type_::LABEL).color(c(GLASS_MUTED))),
                    ),
                    UpdateState::Checking => (
                        "Checking GitHub…".to_string(),
                        el()
                            .key("settings-update-busy")
                            .px(10.0)
                            .py(5.0)
                            .child(text("Checking…").font(type_::LABEL).color(c(GLASS_MUTED))),
                    ),
                    UpdateState::Failed(e) => (
                        e.clone(),
                        el()
                            .key("settings-update-check")
                            .role("button")
                            .label("Check for updates")
                            .radius(8.0)
                            .px(10.0)
                            .py(5.0)
                            .fill(c("#ffffff").alpha(0.32))
                            .border(0.5, c("#ffffff").alpha(0.46))
                            .hover_fill(c("#ffffff").alpha(0.55))
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_check())
                            .child(text("Try again").font(type_::LABEL).color(c(INK))),
                    ),
                    UpdateState::Idle => (
                        format!("Current version {}", env!("CARGO_PKG_VERSION")),
                        el()
                            .key("settings-update-check")
                            .role("button")
                            .label("Check for updates")
                            .radius(8.0)
                            .px(10.0)
                            .py(5.0)
                            .fill(c("#ffffff").alpha(0.32))
                            .border(0.5, c("#ffffff").alpha(0.46))
                            .hover_fill(c("#ffffff").alpha(0.55))
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_check())
                            .child(
                                text("Check for updates")
                                    .font(type_::LABEL)
                                    .color(c(INK)),
                            ),
                    ),
                };
                row()
                    .key("update-row")
                    .w_full()
                    .px(16.0)
                    .py(11.0)
                    .gap(16.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text("Software updates").font(type_::BODY).color(c(INK)))
                            .child(text(desc).font(small()).wrap().color(c(GLASS_MUTED))),
                    )
                    .child(button)
            }],
        ))
        .child(
            text("Changes are saved automatically. No account or telemetry.")
                .font(small())
                .wrap()
                .color(glass_muted)
                .px(4.0),
        );

    let spaced = |label: &str| label.replace('+', " + ");
    let mut shortcut_rows: Vec<El> = vec![
        chord_row(
            "capture-chord-row",
            "Capture selected text",
            "Global shortcut, from any app. Click, then press the new keys.",
            &spaced(&settings.capture_hotkey),
            s.recording_chord == Some(ChordTarget::Capture),
            ChordTarget::Capture,
        ),
        chord_row(
            "summon-chord-row",
            "Show notes",
            "Global shortcut, from any app. Click, then press the new keys.",
            &spaced(&settings.summon_hotkey),
            s.recording_chord == Some(ChordTarget::Summon),
            ChordTarget::Summon,
        ),
    ];
    for (label, keys) in [
        ("Save draft / send selection", "Ctrl + Enter"),
        ("Copy selected notes", "Ctrl + C"),
        ("Merge selected notes", "Ctrl + M"),
        ("Search notes", "Ctrl + F"),
        ("Switch section", "Ctrl + K"),
        ("New note", "Ctrl + N"),
        ("Dismiss / hide notes", "Esc"),
    ] {
        shortcut_rows.push(
            glass_row()
                .key(format!("shortcut-{label}"))
                .gap(12.0)
                .center_y()
                .child(
                    el().grow(1.0)
                        .min_w(0.0)
                        .child(text(label).font(type_::BODY).color(c(INK))),
                )
                .child(glass_keycap(keys, c(GLASS_MUTED))),
        );
    }
    shortcut_rows.push(
        glass_row()
            .key("shortcut-reset-row")
            .gap(12.0)
            .center_y()
            .child(
                el().grow(1.0).min_w(0.0).child(
                    text("Reset global shortcuts")
                        .font(type_::BODY)
                        .color(c(INK)),
                ),
            )
            .child(
                glass_button("reset-shortcuts", "Reset")
                    .on_press(|s: &mut State, _tx: &mut Tx| s.reset_chords()),
            ),
    );
    let shortcuts = col()
        .key("settings-shortcuts")
        .w_full()
        .gap(20.0)
        .child(settings_group("Keyboard shortcuts", shortcut_rows))
        .child(
            text("Double-tap Shift gestures can be enabled in General. Left captures; right toggles the notes window.")
                .font(small())
                .wrap()
                .color(c(GLASS_MUTED))
                .px(4.0),
        );

    let tab_button = |key: &'static str, label: &'static str, tab: SettingsTab| {
        let active = s.settings_tab == tab;
        el().key(key)
            .role("button")
            .label(label)
            .radius(8.0)
            .px(14.0)
            .py(6.0)
            .fill(if active {
                c("#ffffff").alpha(0.58)
            } else {
                Color::TRANSPARENT
            })
            .border(
                0.5,
                if active {
                    c("#ffffff").alpha(0.66)
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(c("#ffffff").alpha(0.20))
            .box_shadow(Shadow {
                y: 0.5,
                blur: 1.5,
                color: c("#000000").alpha(if active { 0.10 } else { 0.0 }),
                ..Shadow::default()
            })
            .on_press(move |s: &mut State| s.settings_tab = tab)
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { c(INK) } else { glass_muted }),
            )
    };

    let content = match s.settings_tab {
        SettingsTab::General => general,
        SettingsTab::Shortcuts => shortcuts,
    };

    // Self-contained light-glass sheet: Rune's lens only bends pixels drawn
    // inside the frame, and DWM Acrylic depends on Windows Transparency
    // effects while reading muddy over dark windows. A warm-to-cool gradient
    // with a white rim keeps the same clean light glass on every desktop.
    let mut root = col()
        .key("settings-root")
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .gradient(c("#f7f6f5"), c("#e8ecef"))
        .border(0.55, c("#b5bbc1").alpha(0.85))
        .child(
            row()
                .key("settings-header")
                .window_drag()
                .w_full()
                .px(24.0)
                .pt(18.0)
                .pb(14.0)
                .gap(10.0)
                .center_y()
                .child(
                    text("⚙")
                        .font(tok::TextStyle::new(21.0, 400.0))
                        .color(c(GLASS_LABEL)),
                )
                .child(
                    text("Settings")
                        .font(tok::TextStyle::new(21.0, 600.0))
                        .color(glass_ink),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("settings-caption-pill")
                        .radius(15.0)
                        .clip_rounded(15.0)
                        .fill(c("#ffffff").alpha(0.28))
                        .border(0.5, c("#ffffff").alpha(0.50))
                        .box_shadow(Shadow {
                            y: 1.0,
                            blur: 2.0,
                            color: c("#000000").alpha(0.08),
                            ..Shadow::default()
                        })
                        .child(glass_caption_button(
                            ChromeIcon::Minimize,
                            "Minimize",
                            |tx| tx.minimize(),
                        ))
                        .child(glass_caption_button(maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(glass_caption_button(ChromeIcon::Close, "Close", |tx| {
                            tx.close_window()
                        })),
                ),
        )
        .child(
            row().key("settings-tabs").w_full().px(24.0).pb(16.0).child(
                row()
                    .key("settings-tab-segments")
                    .radius(10.0)
                    .fill(c("#000000").alpha(0.05))
                    .border(0.5, c("#ffffff").alpha(0.36))
                    .px(3.0)
                    .py(3.0)
                    .gap(2.0)
                    .child(tab_button("tab-general", "General", SettingsTab::General))
                    .child(tab_button(
                        "tab-shortcuts",
                        "Shortcuts",
                        SettingsTab::Shortcuts,
                    )),
            ),
        )
        .child(
            el().key("settings-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(
                    col()
                        .key("settings-content")
                        .w_full()
                        .px(24.0)
                        .pb(24.0)
                        .child(content)
                        .scroll(ScrollSpec::default())
                        .shrink()
                        .min_h(0.0),
                ),
        );
    if !s.settings_notice.is_empty() {
        root = root.child(
            el().key("settings-notice-wrap")
                .w_full()
                .px(24.0)
                .pb(14.0)
                .child(
                    text(s.settings_notice.clone())
                        .font(small())
                        .wrap()
                        .color(glass_muted),
                ),
        );
    }
    root
}

// ---------------------------------------------------------------------------
// Primary view
// ---------------------------------------------------------------------------

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let maximized = cx.is_maximized();
    let outer = window_radius(maximized);
    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };

    let search_field = text_input(&s.search, type_::BODY)
        .key("search")
        .label("Search notes")
        .placeholder("Search", c(MUTED))
        .color(c(INK))
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut State| &mut s.search)
        .on_input_change(|s: &mut State, _| {
            s.selected.clear();
        });

    // Header: one floating glass search bar, then plain window buttons. The
    // row is the titlebar band: `.window_drag()` moves the window (and
    // double-click maximizes) while interactive children keep their presses.
    let (search_highlight, search_outline) = glass_chrome_overlays("search", GLASS_PILL_RADIUS);
    let mut header = row()
        .key("header")
        .window_drag()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(8.0)
        .center_y()
        .on_secondary_press(|s: &mut State, press, tx: &mut Tx| {
            open_header_menu(s, press, tx);
        })
        .child(
            row()
                .key("search-pill")
                .grow(1.0)
                .h(30.0)
                .radius(GLASS_PILL_RADIUS)
                .clip_rounded(GLASS_PILL_RADIUS)
                .child(glass_fill(gfx::GLASS_SEARCH, GLASS_PILL_RADIUS, 0.02, 0.72))
                .child(
                    row()
                        .w_full()
                        .h_full()
                        .pl(10.0)
                        .pr(3.0)
                        .gap(7.0)
                        .center_y()
                        .child(chrome_icon(ChromeIcon::Search))
                        .child(search_field)
                        .child(
                            el().key("settings-button")
                                .role("button")
                                .label("Settings")
                                .size(24.0, 24.0)
                                .radius(12.0)
                                .center()
                                .hover_fill(c("#d5dade"))
                                .child(text("⚙").font(type_::BODY).color(c(MUTED)))
                                .on_press(|s: &mut State| s.open_settings()),
                        ),
                )
                .child(search_highlight)
                .child(search_outline),
        );
    match &s.update {
        UpdateState::Available { version, .. } => {
            let version = version.clone();
            header = header.child(
                el().key("update-available")
                    .role("button")
                    .label("Install update")
                    .h(30.0)
                    .radius(15.0)
                    .fill(c(ACCENT))
                    .hover_fill(c("#0066d6"))
                    .px(10.0)
                    .center()
                    .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_download())
                    .child(
                        text(format!("Update {version}"))
                            .font(type_::LABEL)
                            .color(Color::WHITE),
                    ),
            );
        }
        UpdateState::Downloading => {
            header = header.child(
                el().key("update-downloading")
                    .h(30.0)
                    .radius(15.0)
                    .fill(c(CARD))
                    .px(10.0)
                    .center()
                    .child(text("Updating…").font(type_::LABEL).color(c(MUTED))),
            );
        }
        _ => {}
    }
    header = header.child(
        row()
            .key("caption-pill")
            .child(caption_button(
                ChromeIcon::Minimize,
                "Minimize",
                WindowAction::Minimize,
            ))
            .child(caption_button(
                maximized_icon,
                "Maximize",
                WindowAction::ToggleMaximize,
            ))
            .child(caption_button(
                ChromeIcon::Close,
                "Close",
                WindowAction::Close,
            )),
    );

    let section_row = el()
        .key("section-row-wrap")
        .w_full()
        .px(12.0)
        .pb(12.0)
        .child(
            row()
                .key("section-row")
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text_input(&s.section_name, type_::BODY)
                        .key("section-name")
                        .label("Section name")
                        .placeholder("Section name", c(MUTED))
                        .color(c(INK))
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.section_name)
                        .on_submit(|s: &mut State, _tx| s.add_section()),
                )
                .child(
                    text_button("save-section", "Add", INK)
                        .on_press(|s: &mut State, _tx: &mut Tx| s.add_section()),
                ),
        );

    let visible = s.visible();
    let (top_inset, bottom_inset) = chrome_insets(s);
    let mut notes = col()
        .key("notes")
        .w_full()
        .gap(9.0)
        .px(14.0)
        .pt(top_inset)
        .pb(bottom_inset);
    for section in &s.store.data.sections {
        let section_id = section.id;
        let drag = s.note_drag.as_ref().filter(|d| d.active);
        let section_drop_highlight = drag.is_some_and(|d| {
            d.target.is_some_and(|t| {
                t.section_id == section.id
                    && t.before.is_none()
                    && visible.get(&section.id).is_none_or(|v| {
                        v.is_empty() || (v.len() == 1 && s.store.data.notes[v[0]].id == d.id)
                    })
            })
        });
        notes = notes.child(
            row()
                .key(format!("section/{}", section.id))
                .on_layout_tx(move |s: &mut State, rect: [f32; 4], tx: &mut Tx| {
                    s.section_rects.insert(section_id, rect);
                    tx.live_only();
                })
                .w_full()
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(
                    el().role("button")
                        .label("Set active section")
                        .on_press(move |s: &mut State| {
                            let _ = s.store.change(|d| {
                                d.settings.active_section = section_id;
                                Ok(())
                            });
                            s.all = true;
                        })
                        .child(
                            text(section.name.to_uppercase())
                                .font(type_::SECTION)
                                .color(c(if section_drop_highlight {
                                    ACCENT
                                } else {
                                    MUTED
                                })),
                        ),
                )
                .child(
                    el().grow(1.0)
                        .h(if section_drop_highlight { 2.0 } else { 1.0 })
                        .fill(c(if section_drop_highlight { ACCENT } else { LINE })),
                ),
        );
        if let Some(indices) = visible.get(&section.id) {
            let last_note_id = indices.last().map(|&i| s.store.data.notes[i].id);
            for &index in indices {
                let note = &s.store.data.notes[index];
                let dragging = drag.is_some_and(|d| d.id == note.id);
                let drop_highlight = drag.is_some_and(|d| match d.target {
                    Some(target) => {
                        note.id != d.id
                            && (target.before == Some(note.id)
                                || (target.before.is_none()
                                    && target.section_id == section.id
                                    && last_note_id == Some(note.id)))
                    }
                    None => false,
                });
                let previews: Vec<Option<AttachmentPreview>> = note
                    .attachments
                    .iter()
                    .map(|a| preview_for_attachment(s, a))
                    .collect();
                notes = notes.child(note_card(
                    note,
                    &NoteCardView {
                        selected: s.selected.contains(&note.id),
                        collapsed: s.collapsed.contains(&note.id),
                        animations: s.animations,
                        entered: s.entered.contains(&note.id),
                        dragging,
                        drop_highlight,
                        previews: &previews,
                    },
                ));
            }
        }
    }
    let notes_viewport = el()
        .key("notes-viewport")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .h_full()
        .clip_rounded(0.0)
        .child(if s.drawing_open {
            el().w_full()
                .h_full()
                .pt(top_inset)
                .pb(bottom_inset)
                .child(sketch_panel(s, cx.is_full_screen(), false, s.animations))
        } else {
            notes
                .scroll(ScrollSpec::default())
                .scroll_fade(
                    ScrollFade::strength(22.0)
                        .blur(2.0)
                        .with_end(ScrollFade::strength(26.0).blur(2.0)),
                )
                .shrink()
                .min_h(0.0)
                .h_full()
                .clip_rounded(0.0)
        });

    // Composer: compact glass pill when closed (matching the search bar's
    // vertical rhythm and leading icon), expanding cleanly into a structured
    // multiline draft card with compact attachment rows and an action footer.
    let composer_open = s.composer_is_open();
    let composer_dirty =
        s.editing.is_some() || !s.pending.is_empty() || !s.composer.text.is_empty();
    let placeholder = s.draft_placeholder();
    let composer_field = auto_grow(
        text_input(&s.composer, type_::BODY)
            .key("composer")
            .label("Note or prompt")
            .placeholder(placeholder, c(MUTED))
            .color(c(INK))
            .w_full()
            .return_inserts_newline(true)
            .on_edit(|s: &mut State| &mut s.composer)
            .on_submit(|s: &mut State, tx: &mut Tx| s.save_note(tx))
            .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| {
                if focused {
                    s.composer_open = true;
                }
            })
            // Image/file paste attaches to the draft; text-only paste falls
            // through to the editor. An image pasted with caption text still
            // lets the text in (returns false) while attaching the image.
            .on_input_paste(|s: &mut State, content, _tx| {
                if let Some(image) = content.image() {
                    let has_text = !content.text().is_empty();
                    if let Err(e) = s.attach_image_bytes("Pasted image.png", image.png()) {
                        s.status = e;
                    }
                    return !has_text;
                }
                if content.text().is_empty() && !content.files().is_empty() {
                    let files = content.files().to_vec();
                    s.attach_paths(&files);
                    return true;
                }
                false
            }),
        1,
        8,
    );
    let mut composer_col = col().key("composer-col").w_full();
    if s.editing.is_some() {
        composer_col = composer_col.child(
            row()
                .key("composer-editing-bar")
                .w_full()
                .pb(6.0)
                .center_y()
                .child(
                    el().radius(6.0)
                        .px(6.0)
                        .py(2.0)
                        .fill(c(ACCENT).alpha(0.12))
                        .child(text("Editing note").font(small()).color(c(ACCENT))),
                ),
        );
    }
    composer_col = composer_col.child(
        row()
            .key("composer-input-row")
            .w_full()
            .gap(7.0)
            .child(
                el().h(type_::BODY.line_px())
                    .center_y()
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        s.composer_open = true;
                        tx.focus("composer", false);
                    })
                    .child(chrome_icon(ChromeIcon::Plus)),
            )
            .child(el().grow(1.0).min_w(0.0).child(composer_field)),
    );
    if s.drop_hover && !s.drawing_open {
        composer_col = composer_col.child(
            el().pt(6.0)
                .child(text("Drop to attach").font(small()).color(c(ACCENT))),
        );
    }
    if !s.pending.is_empty() {
        let mut pending_list = col().key("pending-list").w_full().pt(8.0).gap(6.0);
        for attachment in &s.pending {
            let preview = preview_for_attachment(s, attachment);
            let remove_id = attachment.id.clone();
            let remove_btn = el()
                .key(format!("pending-remove/{}", attachment.id))
                .role("button")
                .label("Remove attachment")
                .size(22.0, 22.0)
                .radius(11.0)
                .center()
                .hover_fill(c("#dce1e5"))
                .on_press(move |s: &mut State| s.remove_pending(&remove_id))
                .child(text("×").font(type_::LABEL).color(c(MUTED)));
            let meta = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(attachment.name.clone())
                        .font(type_::LABEL)
                        .color(c(INK)),
                )
                .child(
                    text(format_bytes(attachment.size))
                        .font(small())
                        .color(c(MUTED)),
                );
            let row_el = match &preview {
                Some(preview) => row()
                    .key(format!("pending/{}", attachment.id))
                    .w_full()
                    .radius(10.0)
                    .fill(c("#ffffff").alpha(0.62))
                    .border(0.5, c(LINE))
                    .px(6.0)
                    .py(5.0)
                    .gap(8.0)
                    .center_y()
                    .child(attachment_thumb_sized(preview, 52.0, 38.0, 26.0, 6.0))
                    .child(meta)
                    .child(remove_btn),
                None => row()
                    .key(format!("pending/{}", attachment.id))
                    .w_full()
                    .radius(10.0)
                    .fill(c("#ffffff").alpha(0.62))
                    .border(0.5, c(LINE))
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .child(text("↗").font(type_::LABEL).color(c(ACCENT)))
                    .child(meta)
                    .child(remove_btn),
            };
            pending_list = pending_list.child(row_el);
        }
        composer_col = composer_col.child(pending_list);
    }
    // Always-mounted footer wrapper: animates height/opacity cleanly with
    // zero dead vertical space when closed.
    let mut toolbar_row = row()
        .key("composer-toolbar")
        .w_full()
        .h(26.0)
        .gap(2.0)
        .center_y()
        .child(
            text_button("attach", "+ File", MUTED)
                .radius(8.0)
                .on_press(|s: &mut State, tx: &mut Tx| s.attach_files(tx)),
        )
        .child(
            text_button("sketch", "Sketch", MUTED)
                .radius(8.0)
                .on_press(|s: &mut State| {
                    if s.sketch_window_open {
                        s.open_sketch_window();
                    } else {
                        s.drawing_open = true;
                    }
                }),
        )
        .child(el().grow(1.0));
    if composer_dirty {
        toolbar_row = toolbar_row.child(
            el().key("clear-draft-wrap").child(
                text_button("clear-draft", "Clear", MUTED)
                    .label("Clear draft")
                    .radius(8.0)
                    .on_press(|s: &mut State, tx: &mut Tx| s.clear_draft(tx)),
            ),
        );
    }
    toolbar_row = toolbar_row.child(
        el().key("save")
            .role("button")
            .label("Save note")
            .radius(9.0)
            .px(10.0)
            .py(4.0)
            .fill(c(ACCENT))
            .hover_fill(c("#0066d6"))
            .on_press(|s: &mut State, tx: &mut Tx| s.save_note(tx))
            .child(
                text(if s.editing.is_some() {
                    "Update ↵"
                } else {
                    "Save ↵"
                })
                .font(type_::LABEL)
                .color(Color::WHITE),
            ),
    );
    let mut toolbar_wrap = el()
        .key("composer-toolbar-wrap")
        .w_full()
        .h(if composer_open { 41.0 } else { 0.0 })
        .clip_soft(0.0)
        .child(
            col()
                .w_full()
                .pt(8.0)
                .gap(6.0)
                .child(el().w_full().h(1.0).fill(c("#000000").alpha(0.07)))
                .child(toolbar_row),
        );
    if s.animations {
        toolbar_wrap = toolbar_wrap
            .opacity(if composer_open { 1.0 } else { 0.0 })
            .frame_motion(Curve::tween(0.18, Easing::EASE_OUT));
    }
    composer_col = composer_col.child(toolbar_wrap);
    let (composer_highlight, composer_outline) =
        glass_chrome_overlays("composer", GLASS_PILL_RADIUS);
    let mut composer_card = el()
        .key("composer-card")
        .w_full()
        .radius(GLASS_PILL_RADIUS)
        .clip_rounded(GLASS_PILL_RADIUS)
        .child(glass_fill(
            gfx::GLASS_COMPOSER,
            GLASS_PILL_RADIUS,
            0.02,
            0.72,
        ))
        .child(el().w_full().px(10.0).py(9.0).child(composer_col))
        .child(composer_highlight)
        .child(composer_outline);
    if s.drop_hover && !s.drawing_open {
        composer_card = composer_card.child(
            el().key("composer-drop-ring")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .radius(GLASS_PILL_RADIUS)
                .border(2.0, c(ACCENT))
                .inert(),
        );
    }
    let composer = el()
        .key("composer-wrap")
        .w_full()
        .px(14.0)
        .pb(12.0)
        .child(composer_card);

    let mut root = col()
        .key("root")
        .focusable(true)
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .border(0.5, c(WINDOW_BORDER))
        .fill(c(BG))
        // Paste with no field focused: images/files attach to the draft when
        // not sketching; text-only pastes keep the existing ignored behavior.
        .on_paste_content(|s: &mut State, content, _tx: &mut Tx| {
            if s.drawing_open {
                return;
            }
            if let Some(image) = content.image() {
                if let Err(e) = s.attach_image_bytes("Pasted image.png", image.png()) {
                    s.status = e;
                }
            } else if !content.files().is_empty() {
                let files = content.files().to_vec();
                s.attach_paths(&files);
            }
        })
        .accepts_files(|path| path.is_file())
        .on_drop_files(|s: &mut State, files, _tx: &mut Tx| {
            if s.drawing_open {
                s.drop_hover = false;
                return;
            }
            s.attach_paths(files);
        })
        .on_drop_hover(|s: &mut State, over: bool, _tx: &mut Tx| {
            s.drop_hover = over && !s.drawing_open;
        })
        .child(notes_viewport);
    root = root.child(header.pin(Some(0.0), Some(0.0), Some(0.0), None));
    if s.section_open {
        root = root.child(section_row.pin(Some(0.0), Some(HEADER_BAND), Some(0.0), None));
    }
    if s.section_switch_open {
        let matches = s.section_switch_matches();
        let mut panel = col().key("section-switch-panel").w_full().gap(2.0).child(
            row()
                .key("section-switch-field-row")
                .w_full()
                .px(4.0)
                .py(4.0)
                .child(
                    text_input(&s.section_switch_query, type_::BODY)
                        .key("section-switch")
                        .label("Switch section")
                        .placeholder("Switch section", c(MUTED))
                        .color(c(INK))
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.section_switch_query)
                        .on_submit(|s: &mut State, _tx: &mut Tx| s.pick_first_switch_match()),
                ),
        );
        if matches.is_empty() {
            panel = panel.child(
                el().key("section-switch-empty")
                    .px(8.0)
                    .py(6.0)
                    .child(text("No matching section").font(small()).color(c(MUTED))),
            );
        }
        for &id in matches.iter().take(6) {
            let section = s.store.data.sections.iter().find(|x| x.id == id).unwrap();
            let active = section.id == s.store.data.settings.active_section;
            let name = section.name.clone();
            panel = panel.child(
                el().key(format!("switch-to-{id}"))
                    .role("button")
                    .label(name.clone())
                    .w_full()
                    .radius(8.0)
                    .fill(if active {
                        c("#dce9f7")
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(c("#dce1e5"))
                    .px(8.0)
                    .py(6.0)
                    .on_press(move |s: &mut State, _tx: &mut Tx| s.switch_section(id))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(text(name).font(type_::BODY).color(c(INK)))
                            .child(el().grow(1.0))
                            .child(
                                text(if active { "Active" } else { "" })
                                    .font(small())
                                    .color(c(MUTED)),
                            ),
                    ),
            );
        }
        let switch_top = HEADER_BAND + if s.section_open { SECTION_BAND } else { 0.0 };
        root = root.child(
            el().key("section-switch-wrap")
                .w_full()
                .px(12.0)
                .child(
                    el().w_full()
                        .radius(12.0)
                        .border(0.5, c(WINDOW_BORDER))
                        .fill(c(CARD))
                        .px(8.0)
                        .py(8.0)
                        .child(panel),
                )
                .pin(Some(0.0), Some(switch_top), Some(0.0), None),
        );
    }
    let mut bottom_dock = col().key("bottom-dock").w_full();
    if !s.status.is_empty() {
        bottom_dock = bottom_dock.child(
            el().key("status-wrap").w_full().px(12.0).pb(8.0).child(
                el().w_full()
                    .radius(8.0)
                    .fill(c("#dce2e6"))
                    .px(12.0)
                    .py(8.0)
                    .child(text(s.status.clone()).font(small()).color(c(INK))),
            ),
        );
    }
    bottom_dock = bottom_dock.child(composer);
    root.child(bottom_dock.pin(Some(0.0), None, Some(0.0), Some(0.0)))
}

fn main() {
    // Identical to the GPUI app: the capture-helper process must exit before
    // any window/store/framework initialization.
    if Native::run_capture_helper() {
        return;
    }
    // Single-instance guard (same lock file as the GPUI app used).
    let _instance_lock = {
        let directory = data_dir();
        let _ = std::fs::create_dir_all(&directory);
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("instance.lock"))
            .expect("opencopper: instance lock file");
        if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
            MessageDialog::error("OpenCopper is already running")
                .detail("Press Ctrl+Alt+Space or click the tray icon to open it.")
                .show();
            return;
        }
        lock
    };
    let spec = AppSpec {
        min_size: Some((320.0, 500.0)),
        families: ("Segoe UI", "Consolas"),
        poll: Some(poll_events),
        on_key: Some(on_key),
        setup: Some(setup_cache),
        scenes: &[
            ("selected-first", |s: &mut State| {
                if let Some(id) = s.store.data.notes.first().map(|n| n.id) {
                    s.selected.insert(id);
                }
            }),
            ("composer-open", |s: &mut State| {
                s.composer_open = true;
                s.composer = edit_with_caret_end("A draft prompt\nwith a second line".into());
            }),
            ("search-filtered", |s: &mut State| {
                s.search = TextEdit::new("collect".to_string());
            }),
            ("section-switcher", |s: &mut State| {
                let _ = s.store.section("Archive".into());
                let _ = s.store.add(
                    "Keep the receipt for the trip".into(),
                    String::new(),
                    vec![],
                );
                s.open_section_switcher();
            }),
            ("markdown-demo", |s: &mut State| {
                let _ = s.store.add(
                    "# Release notes\n\nSome **bold**, `code`, and [a link](https://opencode.ai).\n\n- item one\n- [ ] task item\n\n```rust\nfn main() {}\n```".into(),
                    String::new(),
                    vec![],
                );
            }),
            ("sketch-open", |s: &mut State| {
                s.drawing_open = true;
                s.sketch.strokes.push(Stroke::new(
                    Tool::Pen,
                    vec![(0.08, 0.62), (0.32, 0.30), (0.55, 0.55), (0.88, 0.38)],
                    0x262b2e,
                ));
                s.sketch.strokes.push(Stroke::new(
                    Tool::Box,
                    vec![(0.62, 0.18), (0.84, 0.72)],
                    0x007aff,
                ));
                s.sketch.strokes.push(Stroke::new(
                    Tool::Line,
                    vec![(0.10, 0.85), (0.42, 0.85)],
                    0x64876d,
                ));
                s.sketch.strokes.push(Stroke::new(
                    Tool::Arrow,
                    vec![(0.55, 0.88), (0.85, 0.62)],
                    0xc05555,
                ));
                s.sketch.strokes.push(Stroke {
                    points: vec![(0.14, 0.10)],
                    color: 0x262b2e,
                    tool: Tool::Text,
                    text: "Label".into(),
                    font_size: DEFAULT_TEXT_SIZE,
                });
                // A short pen stroke the eraser removes in the demo.
                s.sketch.strokes.push(Stroke::new(
                    Tool::Pen,
                    vec![(0.70, 0.90), (0.90, 0.90)],
                    0x557ab1,
                ));
                s.sketch.strokes.push(Stroke::new(
                    Tool::Eraser,
                    vec![(0.70, 0.90), (0.82, 0.90)],
                    0x30363b,
                ));
            }),
        ],
        ..AppSpec::new("OpenCopper", (360.0, 640.0), init, view)
    };
    let sec_spec = SharedWindowSpec::new(
        "settings",
        "OpenCopper Settings",
        (480.0, 620.0),
        settings_view,
    )
    .min_size((380.0, 420.0))
    .titlebar(Titlebar::new(66.0).controls(false))
    .options(
        WindowOptions::default()
            .transparent(true)
            .visible(false)
            .min_size((380.0, 420.0)),
    )
    .keep_running()
    .on_key_capture(settings_key_capture);
    let sketch_spec = SharedWindowSpec::new(
        "sketch",
        "OpenCopper Sketch",
        (720.0, 560.0),
        sketch_window_view,
    )
    .min_size((480.0, 360.0))
    .titlebar(Titlebar::new(58.0).controls(false))
    .options(
        WindowOptions::default()
            .transparent(true)
            .visible(false)
            .min_size((480.0, 360.0)),
    )
    .keep_running()
    .on_key_capture(sketch_key_capture)
    .on_close(sketch_on_close)
    .on_visibility(sketch_on_visibility);
    let mut app = App::new(spec);
    let settings_handle = app.shared_window(sec_spec);
    let sketch_handle = app.shared_window(sketch_spec);
    let app_handle = app.handle();
    let ready_handle = app_handle.clone();
    app.titlebar(Titlebar::new(58.0).controls(false))
        .compositor(gfx::Gfx::default())
        .window_options(
            WindowOptions::default()
                .transparent(true)
                .min_size((320.0, 500.0)),
        )
        // Close hides (the notes window is summoned again by hotkey/tray);
        // keep_running keeps the process — and its Native threads — alive.
        .keep_running()
        .on_close_request(|_s: &mut State, _tx: &mut Tx| {
            Native::hide_current();
            CloseResponse::Defer
        })
        .on_key_capture(on_key_capture)
        .on_window(|window| {
            let bound = window.with_raw_handle(|handle| {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    let hwnd = win32.hwnd.get();
                    HWND.store(hwnd, Ordering::Relaxed);
                    Native::bind_window(hwnd);
                    eprintln!("opencopper: bound HWND {hwnd:#x}");
                    true
                } else {
                    false
                }
            });
            if bound != Ok(true) {
                eprintln!("opencopper: no Win32 handle available (headless or non-Windows)");
            }
        })
        .on_ready(move |_| {
            ready_handle.update(|s: &mut State, _tx: &mut Tx| {
                s.begin_update_check();
            });
        })
        .init(move || {
            let mut s = init();
            s.settings_window = Some(settings_handle.clone());
            s.sketch_window = Some(sketch_handle.clone());
            s.app_handle = Some(app_handle.clone());
            s
        })
        .run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir() -> PathBuf {
        // Counter-unique: the clock alone ties when parallel tests start together.
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("opencopper-rune-test-{}-{n}", std::process::id()))
    }

    fn test_state() -> State {
        let mut store = Store::open(test_dir()).unwrap();
        let _a = store
            .add("Alpha note".into(), String::new(), vec![])
            .unwrap();
        let b = store
            .add("Beta collect this".into(), String::new(), vec![])
            .unwrap();
        store
            .change(|d| {
                d.notes.iter_mut().find(|n| n.id == b).unwrap().done = true;
                Ok(())
            })
            .unwrap();
        State {
            store,
            native: None,
            cache: None,
            app_handle: None,
            update: UpdateState::Idle,
            settings_window: None,
            sketch_window: None,
            sketch_window_open: false,
            selected: HashSet::new(),
            collapsed: HashSet::new(),
            status: String::new(),
            search: TextEdit::default(),
            composer: TextEdit::default(),
            section_name: TextEdit::default(),
            composer_open: false,
            section_open: false,
            section_switch_open: false,
            section_switch_query: TextEdit::default(),
            recording_chord: None,
            drawing_open: false,
            editing: None,
            pending: vec![],
            show_done: false,
            all: true,
            animations: true,
            entered: HashSet::new(),
            sketch: Sketch::default(),
            settings_tab: SettingsTab::General,
            settings_notice: String::new(),
            note_rects: HashMap::new(),
            section_rects: HashMap::new(),
            note_drag: None,
            drop_hover: false,
            attachment_previews: std::cell::RefCell::new(HashMap::new()),
        }
    }

    fn visible_ids(s: &State) -> Vec<Uuid> {
        let grouped = s.visible();
        let mut ids = Vec::new();
        for section in &s.store.data.sections {
            if let Some(indices) = grouped.get(&section.id) {
                ids.extend(indices.iter().map(|&i| s.store.data.notes[i].id));
            }
        }
        ids
    }

    #[test]
    fn done_notes_hidden_until_show_done() {
        let mut s = test_state();
        assert_eq!(visible_ids(&s).len(), 1);
        s.show_done = true;
        assert_eq!(visible_ids(&s).len(), 2);
    }

    #[test]
    fn search_matches_text_case_insensitively() {
        let mut s = test_state();
        s.show_done = true;
        s.search = TextEdit::new("COLLECT".to_string());
        let ids = visible_ids(&s);
        assert_eq!(ids.len(), 1);
        assert_eq!(
            s.store
                .data
                .notes
                .iter()
                .find(|n| n.id == ids[0])
                .unwrap()
                .text,
            "Beta collect this"
        );
    }

    #[test]
    fn save_new_note_clears_draft() {
        let mut s = test_state();
        let before = s.store.data.notes.len();
        s.composer = edit_with_caret_end("  A fresh prompt  ".into());
        s.composer_open = true;
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.notes.len(), before + 1);
        assert_eq!(s.store.data.notes.last().unwrap().text, "A fresh prompt");
        assert!(s.composer.text.is_empty());
        assert!(!s.composer_open);
        assert_eq!(s.status, "Saved on this device.");
    }

    #[test]
    fn save_empty_draft_reports_error() {
        let mut s = test_state();
        let before = s.store.data.notes.len();
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.notes.len(), before);
        assert_eq!(s.status, "Write a note or attach a file first");
    }

    #[test]
    fn edit_note_roundtrip_and_dirty_guard() {
        let mut s = test_state();
        let id = s.store.data.notes[0].id;
        let original = s.store.data.notes[0].text.clone();
        s.edit_note(id, original, &mut Tx::default());
        assert_eq!(s.editing, Some(id));
        assert_eq!(s.composer.text, "Alpha note");
        // Dirty draft blocks editing a different note.
        let other = s.store.data.notes[1].id;
        s.edit_note(other, "Beta collect this".into(), &mut Tx::default());
        assert_eq!(s.editing, Some(id));
        assert!(s.status.contains("Save or clear"));
        // Saving applies the edit.
        s.composer = edit_with_caret_end("Alpha edited".into());
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.notes[0].text, "Alpha edited");
        assert_eq!(s.editing, None);
    }

    #[test]
    fn escape_ladder_clears_then_unconsumed_headless() {
        let mut s = test_state();
        let id = s.store.data.notes[0].id;
        s.selected.insert(id);
        assert!(s.escape_ladder());
        assert!(s.selected.is_empty());
        // Nothing selected and no Native (headless): not consumed.
        assert!(!s.escape_ladder());
    }

    #[test]
    fn escape_ladder_closes_panels_first() {
        let mut s = test_state();
        let id = s.store.data.notes[0].id;
        s.selected.insert(id);
        s.drawing_open = true;
        assert!(s.escape_ladder());
        assert!(!s.drawing_open);
        assert!(s.selected.contains(&id), "selection survives panel close");
    }

    #[test]
    fn section_command_parses_single_line_hash_only() {
        assert_eq!(section_command("# Errands").as_deref(), Some("Errands"));
        assert_eq!(section_command("## Errands").as_deref(), Some("Errands"));
        assert_eq!(section_command("#Errands"), None);
        assert_eq!(section_command("# "), None);
        assert_eq!(section_command("# Errands\nbody text"), None);
        assert_eq!(section_command("plain note"), None);
    }

    #[test]
    fn hash_save_creates_then_switches_section_without_a_note() {
        let mut s = test_state();
        let notes = s.store.data.notes.len();
        let sections = s.store.data.sections.len();
        s.composer = edit_with_caret_end("# Errands".into());
        s.composer_open = true;
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.notes.len(), notes);
        assert_eq!(s.store.data.sections.len(), sections + 1);
        assert_eq!(s.store.data.sections.last().unwrap().name, "Errands");
        assert_eq!(
            s.store.data.settings.active_section,
            s.store.data.sections.last().unwrap().id
        );
        assert!(s.composer.text.is_empty());
        assert_eq!(s.status, "Section switched.");
        // Same name in different case switches instead of duplicating, and a
        // multiline draft starting with a heading stays a note.
        s.composer = edit_with_caret_end("# errands".into());
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.sections.len(), sections + 1);
        s.composer = edit_with_caret_end("# Heading\nbody".into());
        s.save_note(&mut Tx::default());
        assert_eq!(s.store.data.notes.len(), notes + 1);
    }

    #[test]
    fn section_switcher_filters_picks_and_escapes() {
        let mut s = test_state();
        s.store.section("Archive".into()).unwrap();
        s.open_section_switcher();
        assert!(s.section_switch_open);
        s.section_switch_query = TextEdit::new("inb".to_string());
        let matches = s.section_switch_matches();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0], s.store.data.sections[0].id);
        s.pick_first_switch_match();
        assert_eq!(s.store.data.settings.active_section, matches[0]);
        assert!(!s.section_switch_open);
        s.open_section_switcher();
        assert!(s.escape_ladder());
        assert!(!s.section_switch_open);
    }

    #[test]
    fn chord_from_event_maps_space_and_rejects_plain_keys() {
        let mods = Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        };
        let ev = KeyEvent {
            key: Key::Text(" ".into()),
            mods,
        };
        assert_eq!(chord_from_event(&ev).unwrap().label(), "Ctrl+Shift+Space");
        let plain = KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods::default(),
        };
        assert_eq!(chord_from_event(&plain), None);
        let letter = KeyEvent {
            key: Key::Command('k'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                ..Default::default()
            },
        };
        assert_eq!(chord_from_event(&letter).unwrap().label(), "Ctrl+K");
    }

    #[test]
    fn apply_chord_persists_and_rejects_conflicts() {
        let mut s = test_state();
        s.recording_chord = Some(ChordTarget::Capture);
        s.apply_chord(ChordTarget::Capture, Hotkey::parse("Ctrl+Alt+J").unwrap());
        assert_eq!(s.recording_chord, None);
        assert_eq!(s.store.data.settings.capture_hotkey, "Ctrl+Alt+J");
        // Reusing the capture chord for summon keeps both old chords.
        s.apply_chord(ChordTarget::Summon, Hotkey::parse("Ctrl+Alt+J").unwrap());
        assert_eq!(s.store.data.settings.summon_hotkey, "Ctrl+Alt+Space");
        assert_eq!(s.store.data.settings.capture_hotkey, "Ctrl+Alt+J");
        assert!(s.settings_notice.contains("already runs"));
        // Reset restores both defaults.
        s.reset_chords();
        assert_eq!(s.store.data.settings.capture_hotkey, "Ctrl+Shift+Space");
        assert_eq!(s.store.data.settings.summon_hotkey, "Ctrl+Alt+Space");
    }

    #[test]
    fn delete_requires_confirmation() {
        let mut s = test_state();
        let id = s.store.data.notes[0].id;
        s.selected.insert(id);
        s.delete_selected(false);
        assert_eq!(s.store.data.notes.len(), 2);
        s.delete_selected(true);
        assert_eq!(s.store.data.notes.len(), 1);
        assert!(s.selected.is_empty());
        assert_eq!(s.status, "Notes deleted.");
    }

    #[test]
    fn move_and_mark_done_selected() {
        let mut s = test_state();
        let id = s.store.data.notes[0].id;
        s.selected.insert(id);
        s.mark_selected_done(true);
        assert!(s.store.data.notes[0].done);
        assert!(s.selected.is_empty());
        s.selected.insert(id);
        s.store.section("Archive".into()).unwrap();
        let new_section = s.store.data.sections.last().unwrap().id;
        s.move_selected(new_section);
        assert_eq!(s.store.data.notes[0].section_id, new_section);
        assert_eq!(s.status, "Notes moved.");
    }

    #[test]
    #[ignore = "downloads the real ~80MB setup asset from GitHub; run with --ignored"]
    fn live_download_streams_past_body_limit() {
        let url = "https://github.com/mahammadismayilov/opencopper/releases/download/v0.3.1/OpenCopper-Setup-0.3.1.exe";
        let path = download_setup(url, "live-test").expect("download should stream to disk");
        let size = std::fs::metadata(&path).unwrap().len();
        let _ = std::fs::remove_file(&path);
        assert!(
            size > 50 * 1024 * 1024,
            "expected a >50MB asset, got {size} bytes"
        );
    }

    #[test]
    fn attachment_preview_decodes_downscales_memoizes_and_guards() {
        let mut s = test_state();
        s.cache = Some(ImageCache::new(std::sync::Arc::new(|| {})));
        // Small PNG keeps exact dimensions and memoizes.
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let attachment = s.store.attach_bytes("pixel.PNG", &png).unwrap();
        let preview = preview_for_attachment(&s, &attachment).expect("png preview");
        assert_eq!((preview.width, preview.height), (4, 3));
        let again = preview_for_attachment(&s, &attachment).expect("memoized preview");
        assert_eq!((again.width, again.height), (4, 3));
        assert_eq!(s.attachment_previews.borrow().len(), 1);

        // Large image downscales to fit within THUMB_MAX_W x THUMB_MAX_H.
        let mut big_jpg = Vec::new();
        image::RgbImage::from_pixel(800, 600, image::Rgb([30, 120, 220]))
            .write_to(
                &mut std::io::Cursor::new(&mut big_jpg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let jpg_attachment = s.store.attach_bytes("photo.jpg", &big_jpg).unwrap();
        let jpg_preview = preview_for_attachment(&s, &jpg_attachment).expect("jpeg preview");
        assert!(jpg_preview.width <= THUMB_MAX_W && jpg_preview.height <= THUMB_MAX_H);
        assert_eq!((jpg_preview.width, jpg_preview.height), (320, 240));

        // Corrupt bytes fall back cleanly.
        let broken = s.store.attach_bytes("bad.png", b"not a png").unwrap();
        assert!(preview_for_attachment(&s, &broken).is_none());

        // Oversized header (decompression bomb) is rejected before decode.
        let mut bomb = Vec::new();
        bomb.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bomb.extend_from_slice(&13u32.to_be_bytes());
        bomb.extend_from_slice(b"IHDR");
        bomb.extend_from_slice(&20_000u32.to_be_bytes());
        bomb.extend_from_slice(&20_000u32.to_be_bytes());
        bomb.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let bomb_attachment = s.store.attach_bytes("bomb.png", &bomb).unwrap();
        assert!(preview_for_attachment(&s, &bomb_attachment).is_none());

        // Deleting a note prunes its preview entry.
        s.pending.push(attachment.clone());
        let note_id = s
            .store
            .add("With img".into(), String::new(), vec![attachment.clone()])
            .unwrap();
        s.pending.clear();
        s.selected.insert(note_id);
        s.delete_selected(true);
        assert!(
            !s.attachment_previews.borrow().contains_key(&attachment.id),
            "deleted note preview should be pruned"
        );
    }

    #[test]
    fn drop_target_at_handles_sections_midpoints_and_filters() {
        let mut s = test_state();
        let sec1 = s.store.data.sections[0].id;
        s.store.section("Later".into()).unwrap();
        let sec2 = s.store.data.sections[1].id;
        let n1 = s.store.data.notes[0].id;
        let n3 = s
            .store
            .add("Gamma note".into(), String::new(), vec![])
            .unwrap();
        // Move Gamma back to sec1 so sec2 stays empty.
        s.store.move_note(n3, sec1, None).unwrap();
        s.section_rects.insert(sec1, [0.0, 60.0, 360.0, 24.0]);
        s.section_rects.insert(sec2, [0.0, 240.0, 360.0, 24.0]);
        s.note_rects.insert(n1, [14.0, 90.0, 332.0, 50.0]); // midpoint 115
        s.note_rects.insert(n3, [14.0, 150.0, 332.0, 50.0]); // midpoint 175

        // Above first section clamps into sec1 before n1.
        let top = s.drop_target_at(20.0).unwrap();
        assert_eq!((top.section_id, top.before), (sec1, Some(n1)));
        // Between midpoints lands before n3.
        let mid = s.drop_target_at(140.0).unwrap();
        assert_eq!((mid.section_id, mid.before), (sec1, Some(n3)));
        // Below last note in sec1 appends to sec1.
        let end = s.drop_target_at(210.0).unwrap();
        assert_eq!((end.section_id, end.before), (sec1, None));
        // Inside empty sec2 appends to sec2.
        let empty = s.drop_target_at(270.0).unwrap();
        assert_eq!((empty.section_id, empty.before), (sec2, None));
        // With search filter active, hidden notes are skipped.
        s.search = TextEdit::new("Gamma");
        let filtered = s.drop_target_at(100.0).unwrap();
        assert_eq!((filtered.section_id, filtered.before), (sec1, Some(n3)));
    }

    #[test]
    fn attach_paths_and_image_bytes_handle_mixed_inputs() {
        let mut s = test_state();
        let dir = test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let valid = dir.join("note.txt");
        std::fs::write(&valid, "hello").unwrap();
        let count = s.attach_paths(&[valid.clone(), dir.clone()]);
        assert_eq!(count, 1);
        assert_eq!(s.pending.len(), 1);
        assert!(s.composer_open);
        assert!(!s.status.is_empty(), "directory error reported in status");

        let img = s
            .attach_image_bytes("Pasted image.png", b"\x89PNG\r\n\x1a\n1234")
            .unwrap();
        assert_eq!(img.name, "Pasted image.png");
        assert_eq!(s.pending.len(), 2);
        assert_eq!(s.status, "Image attached.");

        // Removing a single pending attachment leaves the rest intact.
        s.remove_pending(&img.id);
        assert_eq!(s.pending.len(), 1);
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn sketch_text_commit_caps_length_and_escape_respects_surface() {
        let mut s = test_state();
        let draft = sketch_path(&s.store.directory);
        // No-op commit must not write sketch-draft.json.
        s.commit_sketch_text();
        assert!(!draft.exists());

        // Detached text anchor does not hijack main-window Escape ladder.
        s.drawing_open = false;
        s.section_switch_open = true;
        s.sketch.text_anchor = Some((0.2, 0.2));
        s.sketch.text_edit = TextEdit::new("Detached");
        assert!(s.escape_ladder());
        assert!(!s.section_switch_open);
        assert!(s.sketch.text_anchor.is_some());

        // Committing a >200-char label truncates to match PNG rasterization.
        s.sketch.text_edit = TextEdit::new("x".repeat(260));
        s.commit_sketch_text();
        assert_eq!(s.sketch.strokes.len(), 1);
        assert_eq!(s.sketch.strokes[0].text.chars().count(), 200);
        assert!(draft.exists());
    }

    #[test]
    fn sketch_zoom_about_center_keeps_center_fixed() {
        let mut sketch = Sketch::default();
        sketch.zoom_about_center(2.0);
        assert_eq!(sketch.zoom, 2.0);
        assert_eq!(sketch.pan, (0.25, 0.25));
        // World point at view center stays at view center after zooming.
        assert_eq!(sketch.pan.0 + 0.5 / sketch.zoom, 0.5);
        sketch.zoom_about_center(100.0);
        assert_eq!(sketch.zoom, 8.0, "zoom clamps");
    }

    #[test]
    fn sketch_draft_persists_as_vector_json() {
        let dir = test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let mut sketch = Sketch::default();
        sketch.down((0.1, 0.2));
        sketch.moved((0.9, 0.8));
        sketch.pan = (0.25, -0.1);
        std::fs::write(sketch_path(&dir), serde_json::to_string(&sketch).unwrap()).unwrap();
        let loaded = load_sketch(&dir);
        assert_eq!(loaded.strokes.len(), 1);
        assert_eq!(loaded.strokes[0].points.len(), 2);
        assert_eq!(loaded.strokes[0].points[0], (0.1, 0.2));
        assert_eq!(loaded.pan, (0.25, -0.1));
        assert!(!loaded.active);
    }

    #[test]
    fn sketch_png_contains_the_drawing() {
        let mut sketch = Sketch {
            color: 0xad653f,
            ..Sketch::default()
        };
        sketch.down((0.1, 0.5));
        sketch.moved((0.9, 0.5));
        let png = sketch.png().unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (960, 640));
        assert_ne!(
            image.get_pixel(480, 319),
            &image::Rgba([255, 255, 255, 255])
        );
        let (w, h, raw) = sketch.rgba();
        assert_eq!((w, h), (960, 640));
        assert_eq!(raw.len(), 960 * 640 * 4);
    }

    #[test]
    fn sketch_line_and_arrow_segments_render() {
        let line = Stroke::new(Tool::Line, vec![(0.1, 0.5), (0.9, 0.5)], 0xff0000);
        assert_eq!(stroke_segments(&line), vec![vec![(0.1, 0.5), (0.9, 0.5)]]);
        let arrow = Stroke::new(Tool::Arrow, vec![(0.1, 0.5), (0.9, 0.5)], 0xff0000);
        let segments = stroke_segments(&arrow);
        assert_eq!(segments.len(), 2, "shaft polyline plus wing polyline");
        assert_eq!(segments[0], vec![(0.1, 0.5), (0.9, 0.5)]);
        assert_eq!(segments[1][1], (0.9, 0.5));
        assert_ne!(segments[1][0], segments[1][2], "wings diverge");
        for segment in &segments {
            for point in segment {
                assert!(point.0.is_finite() && point.1.is_finite());
            }
        }
        // Zero-length arrow: no NaN, still a drawable segment.
        let dot = Stroke::new(Tool::Arrow, vec![(0.5, 0.5), (0.5, 0.5)], 0xff0000);
        for segment in stroke_segments(&dot) {
            for point in &segment {
                assert!(point.0.is_finite() && point.1.is_finite());
            }
        }
        // Raster: shaft midpoint and arrowhead area carry the stroke color.
        let mut sketch = Sketch::default();
        sketch.strokes.push(arrow);
        let image = sketch.raster();
        let near = |x: u32, y: u32| {
            (0..=4u32).any(|dx| {
                (0..=4u32).any(|dy| {
                    image.get_pixel(x + dx, y + dy).0[0] > 200
                        && image.get_pixel(x + dx, y + dy).0[1] < 80
                })
            })
        };
        assert!(near(470, 315), "shaft midpoint painted");
        assert!(near(844, 307), "arrowhead area painted");
    }

    #[test]
    fn sketch_text_rasterizes_into_png() {
        let font_present = [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ]
        .iter()
        .any(|p| std::path::Path::new(p).exists());
        let mut sketch = Sketch::default();
        sketch.strokes.push(Stroke {
            points: vec![(0.2, 0.3)],
            color: 0xad653f,
            tool: Tool::Text,
            text: "Hi".into(),
            font_size: DEFAULT_TEXT_SIZE,
        });
        let png = sketch.png().unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (960, 640));
        #[cfg(windows)]
        assert!(
            font_present,
            "Windows system font should exist for raster test"
        );
        if font_present {
            let target: [i32; 3] = [0xad, 0x65, 0x3f];
            let found = (180..420).any(|x| {
                (180..300).any(|y| {
                    let p = image.get_pixel(x, y).0;
                    (0..3).all(|i| (i32::from(p[i]) - target[i]).abs() <= 40)
                })
            });
            assert!(found, "text pixels in the stroke color inside label bounds");
        }
    }

    #[test]
    fn sketch_eraser_fast_swipe_hits_line_between_samples() {
        let mut sketch = Sketch::default();
        sketch.strokes.push(Stroke::new(
            Tool::Line,
            vec![(0.1, 0.5), (0.9, 0.5)],
            0x111111,
        ));
        // Only two widely separated eraser samples on opposite sides of y=0.5.
        sketch.strokes.push(Stroke::new(
            Tool::Eraser,
            vec![(0.5, 0.1), (0.5, 0.9)],
            0x30363b,
        ));
        assert!(
            effective_stroke_indices(&sketch.strokes).is_empty(),
            "fast eraser swipe should subdivide and hit the crossed line"
        );
    }

    #[test]
    fn sketch_eraser_removes_only_prior_strokes_and_undo_restores() {
        let mut sketch = Sketch::default();
        // A: horizontal pen stroke through y=0.5.
        sketch.strokes.push(Stroke::new(
            Tool::Pen,
            vec![(0.1, 0.5), (0.3, 0.5)],
            0x111111,
        ));
        // B: untouched pen stroke at y=0.85.
        sketch.strokes.push(Stroke::new(
            Tool::Pen,
            vec![(0.1, 0.85), (0.3, 0.85)],
            0x222222,
        ));
        // Eraser sampling right along A.
        sketch.strokes.push(Stroke::new(
            Tool::Eraser,
            vec![(0.12, 0.5), (0.25, 0.5)],
            0x30363b,
        ));
        // C: drawn after the eraser, must survive.
        sketch.strokes.push(Stroke::new(
            Tool::Pen,
            vec![(0.1, 0.2), (0.3, 0.2)],
            0x333333,
        ));
        let visible = effective_stroke_indices(&sketch.strokes);
        assert_eq!(visible, vec![1, 3], "A erased, B and C kept, eraser hidden");
        // Raster: A midpoint white again, C midpoint painted.
        let image = sketch.raster();
        assert_eq!(image.get_pixel(192, 320).0, [255, 255, 255, 255]);
        assert_ne!(image.get_pixel(192, 128).0, [255, 255, 255, 255]);
        // Undo pops the last stroke (C here); popping the eraser restores A.
        sketch.strokes.pop();
        sketch.strokes.pop();
        assert_eq!(effective_stroke_indices(&sketch.strokes), vec![0, 1]);
        // Eraser also removes text it touches.
        let mut with_text = Sketch::default();
        with_text.strokes.push(Stroke {
            points: vec![(0.2, 0.3)],
            color: 0x111111,
            tool: Tool::Text,
            text: "Gone".into(),
            font_size: DEFAULT_TEXT_SIZE,
        });
        with_text
            .strokes
            .push(Stroke::new(Tool::Eraser, vec![(0.21, 0.32)], 0x30363b));
        assert!(
            effective_stroke_indices(&with_text.strokes).is_empty(),
            "text erased by touching eraser sample"
        );
    }

    #[test]
    fn sketch_draft_json_backwards_compatible() {
        let old = r#"{"strokes":[
            {"points":[[0.1,0.2],[0.3,0.4]],"color":123,"tool":"Pen"},
            {"points":[[0.1,0.1],[0.5,0.5]],"color":456,"tool":"Ellipse"}
        ],"tool":"Box","color":789}"#;
        let sketch: Sketch = serde_json::from_str(old).unwrap();
        assert_eq!(sketch.strokes.len(), 2);
        assert_eq!(sketch.strokes[0].tool, Tool::Pen);
        assert_eq!(sketch.strokes[1].tool, Tool::Ellipse);
        assert!(sketch.strokes[0].text.is_empty());
        assert_eq!(sketch.strokes[0].font_size, 0.0);
        assert_eq!(sketch.tool, Tool::Box);
        // New tools round-trip.
        let mut sketch = Sketch::default();
        sketch.strokes.push(Stroke::new(
            Tool::Line,
            vec![(0.1, 0.1), (0.9, 0.1)],
            0x111111,
        ));
        sketch.strokes.push(Stroke::new(
            Tool::Arrow,
            vec![(0.1, 0.3), (0.9, 0.3)],
            0x222222,
        ));
        sketch.strokes.push(Stroke {
            points: vec![(0.15, 0.5)],
            color: 0x333333,
            tool: Tool::Text,
            text: "Label".into(),
            font_size: DEFAULT_TEXT_SIZE,
        });
        sketch
            .strokes
            .push(Stroke::new(Tool::Eraser, vec![(0.2, 0.5)], 0x444444));
        let json = serde_json::to_string(&sketch).unwrap();
        let loaded: Sketch = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.strokes.len(), 4);
        assert_eq!(loaded.strokes[0].tool, Tool::Line);
        assert_eq!(loaded.strokes[1].tool, Tool::Arrow);
        assert_eq!(loaded.strokes[2].tool, Tool::Text);
        assert_eq!(loaded.strokes[2].text, "Label");
        assert_eq!(loaded.strokes[2].font_size, DEFAULT_TEXT_SIZE);
        assert_eq!(loaded.strokes[3].tool, Tool::Eraser);
    }
}
