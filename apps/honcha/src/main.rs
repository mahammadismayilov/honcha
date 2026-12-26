//! Honcha desktop app (Rune UI).
//!
//! - Notes/search/composer over the framework-free `honcha` lib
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
//! Data dir: $HONCHA_DATA_DIR if set, else the per-user local data dir
//! via `directories::ProjectDirs` (same location the GPUI app used).

#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use honcha::{
    glass_tuning::{GlassTuning, LensTuning, SurfaceModes, SurfaceTuning, hex_rgb_bytes, rgb_hex},
    model::{
        Attachment, HOTKEY_ALT, HOTKEY_CTRL, HOTKEY_SHIFT, HOTKEY_WIN, Hotkey, Note, Store,
        default_data_dir,
    },
    native::{Native, NativeEvent, SnipImage, WindowAction},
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
use rune_kit::{ControlSize, Kit, Markdown, MarkdownStyle, Slider};

mod gfx;
mod theme;
mod tuner;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use theme::{Palette, ThemeChoice};
use uuid::Uuid;

const ACCENT: &str = "#007aff";

fn c(s: &str) -> Color {
    rune::color::hex(s).expect("static hex colour")
}

/// Liquid-glass fill for a floating chrome surface. `frost` 0 is clear lensing;
/// higher values frost the notes behind the glass so labels stay readable.
fn glass_fill(p: &Palette, mark: u32, radius: f32, frost: f32, veil: f32) -> El {
    rune::effect(mark)
        .effect_data([veil, 0.0, 0.0, frost])
        .effect_backdrop(true)
        .effect_bleed(12.0)
        .effect_fallback(p.card)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(radius)
}

/// Shared corner radius for the floating glass search bar and composer card.
const GLASS_PILL_RADIUS: f32 = 15.0;

#[derive(Clone, Copy)]
enum GlassSurface {
    SectionSwitch,
    Toast,
    Lightbox,
}

/// Applies live glass tuning tokens (veil, frost, outline, highlight) to a
/// palette copy. Only called while `--glass-tuner` is active.
fn apply_glass_tuning(p: &mut Palette, tuning: &GlassTuning) {
    let mode = if p.is_dark {
        &tuning.dark
    } else {
        &tuning.light
    };
    p.glass_veil = mode.veil;
    p.glass_frost = mode.frost;
    if let Some(color) = rune::color::hex(&mode.outline) {
        p.glass_outline = color.alpha(mode.outline_alpha);
    }
    if let Some(color) = rune::color::hex(&mode.highlight) {
        p.glass_highlight = color.alpha(mode.highlight_alpha);
    }
}

/// Frost/veil pair for a glass surface, honoring live tuning overrides.
fn surface_glass(p: &Palette, surface: GlassSurface) -> (f32, f32) {
    if let Some(tuning) = tuner::current() {
        let modes = match surface {
            GlassSurface::SectionSwitch => &tuning.section_switch,
            GlassSurface::Toast => &tuning.toast,
            GlassSurface::Lightbox => &tuning.lightbox,
        };
        let mode = if p.is_dark { &modes.dark } else { &modes.light };
        return (mode.frost, mode.veil);
    }
    match (surface, p.is_dark) {
        (GlassSurface::SectionSwitch, true) => (0.34, 0.54),
        (GlassSurface::SectionSwitch, false) => (p.glass_frost.max(0.08), 0.82),
        (GlassSurface::Toast, true) => (0.26, 0.58),
        (GlassSurface::Toast, false) => (p.glass_frost.max(0.06), 0.78),
        (GlassSurface::Lightbox, true) => (0.55, 0.88),
        (GlassSurface::Lightbox, false) => (0.14, 0.88),
    }
}

/// Inner 1 pt specular highlight just inside a glass pill/card's outline.
/// Works for both full pills (`h == 2 * radius`) and variable-height rounded cards.
fn glass_inner_highlight(w: f32, h: f32, radius: f32, color: Color) -> Shape {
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
    Shape::new().stroke_with(pts, true, 1.0, LineCap::Round, color)
}

/// Specular inner highlight + subtle gradient hairline outline shared by the
/// floating glass search bar, section bar, popovers, and composer card.
fn glass_chrome_overlays(p: &Palette, prefix: &'static str, radius: f32) -> (El, El) {
    let highlight_color = p.glass_highlight;
    // Light mode lights the top edge straight down. Dark mode follows the
    // lens's top-left specular arc (light_angle ~ -2.09 rad) diagonally so the
    // outline never draws a bright wireframe on the unlit right/bottom edges.
    let highlight_angle = if p.is_dark {
        3.0 * std::f32::consts::FRAC_PI_4
    } else {
        std::f32::consts::PI
    };
    let highlight_stops: &[(f32, f32)] = if p.is_dark {
        &[(0.0, 0.90), (0.45, 0.38), (1.0, 0.50)]
    } else {
        &[(0.0, 0.85), (0.45, 0.40), (1.0, 0.62)]
    };
    let highlight = el()
        .key(format!("{prefix}-highlight"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .shape_with(move |[w, h], _| glass_inner_highlight(w, h, radius, highlight_color))
        .mask_linear(highlight_angle, highlight_stops)
        .inert();
    let outline_angle = if p.is_dark {
        3.0 * std::f32::consts::FRAC_PI_4
    } else {
        std::f32::consts::FRAC_PI_2
    };
    let outline_stops: &[(f32, f32)] = if p.is_dark {
        &[
            (0.0, 0.86),
            (0.25, 0.58),
            (0.50, 0.36),
            (0.75, 0.28),
            (1.0, 0.20),
        ]
    } else {
        &[
            (0.0, 0.50),
            (0.25, 0.32),
            (0.50, 0.15),
            (0.75, 0.32),
            (1.0, 0.50),
        ]
    };
    let outline = el()
        .key(format!("{prefix}-outline"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(radius)
        .border(1.0, p.glass_outline)
        .mask_linear(outline_angle, outline_stops)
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
        eprintln!("honcha: window action {action:?} failed: {error:#}");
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
    #[serde(default)]
    width: f32,
}

impl Stroke {
    fn new(tool: Tool, points: Vec<(f32, f32)>, color: u32) -> Self {
        Self {
            points,
            color,
            tool,
            text: String::new(),
            font_size: 0.0,
            width: 0.0,
        }
    }

    fn with_width(tool: Tool, points: Vec<(f32, f32)>, color: u32, width: f32) -> Self {
        Self {
            points,
            color,
            tool,
            text: String::new(),
            font_size: 0.0,
            width,
        }
    }

    fn effective_width(&self) -> f32 {
        if self.width > 0.0 {
            self.width
        } else {
            DEFAULT_STROKE_WIDTH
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
const DEFAULT_STROKE_WIDTH: f32 = 7.0;
const STROKE_WIDTH_S: f32 = 4.0;
const STROKE_WIDTH_M: f32 = 7.0;
const STROKE_WIDTH_L: f32 = 11.5;
const SKETCH_W: f32 = 960.0;
const SKETCH_H: f32 = 640.0;

fn default_stroke_width() -> f32 {
    DEFAULT_STROKE_WIDTH
}

fn default_true() -> bool {
    true
}

/// Vector sketch draft. Strokes live in normalized world coordinates
/// (0..1 = the 960x640 export frame; panning may take them outside);
/// PNG is rasterized only on Attach/Copy. Persisted as JSON in the
/// data dir so the draft survives restarts.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Sketch {
    strokes: Vec<Stroke>,
    tool: Tool,
    color: u32,
    #[serde(default = "default_stroke_width")]
    stroke_width: f32,
    #[serde(default = "default_true")]
    show_grid: bool,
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
    /// Ephemeral background image bytes (never persisted in sketch-draft.json).
    #[serde(skip)]
    background_png: Option<Vec<u8>>,
    /// Pre-letterboxed 960x640 white-backed RGBA image for zero-drift export.
    #[serde(skip)]
    background_image: Option<image::RgbaImage>,
    /// Cached GPU texture for the pre-letterboxed background image.
    #[serde(skip)]
    background_pixels: Option<Pixels>,
    /// Source dimensions of the background image before letterboxing.
    #[serde(skip)]
    background_size: Option<(u32, u32)>,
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
            stroke_width: DEFAULT_STROKE_WIDTH,
            show_grid: true,
            pan: (0.0, 0.0),
            zoom: 1.0,
            pan_start: (0.0, 0.0),
            view_size: (0.0, 0.0),
            active: false,
            text_edit: TextEdit::default(),
            text_anchor: None,
            background_png: None,
            background_image: None,
            background_pixels: None,
            background_size: None,
        }
    }
}

impl Sketch {
    fn down(&mut self, p: (f32, f32)) {
        self.strokes.push(Stroke::with_width(
            self.tool,
            vec![p],
            self.color,
            self.stroke_width,
        ));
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

    fn has_background(&self) -> bool {
        self.background_image.is_some()
    }

    fn raster(&self) -> image::RgbaImage {
        let mut image = self.background_image.clone().unwrap_or_else(|| {
            image::RgbaImage::from_pixel(960, 640, image::Rgba([255, 255, 255, 255]))
        });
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
            let w = stroke.effective_width();
            let radius = ((w / 7.0) * 2.5).round().clamp(1.0, 6.0) as i32;
            let r2 = radius * radius;
            for points in stroke_segments(stroke) {
                for pair in points.windows(2) {
                    let (x0, y0) = (pair[0].0 * 959., pair[0].1 * 639.);
                    let (x1, y1) = (pair[1].0 * 959., pair[1].1 * 639.);
                    let count = ((x1 - x0).abs().max((y1 - y0).abs()) as usize).max(1);
                    for i in 0..=count {
                        let t = i as f32 / count as f32;
                        let (x, y) = ((x0 + (x1 - x0) * t) as i32, (y0 + (y1 - y0) * t) as i32);
                        for dx in -radius..=radius {
                            for dy in -radius..=radius {
                                if dx * dx + dy * dy <= r2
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

    /// Subtle dot grid drawn as a visual aid behind strokes when no background
    /// image is loaded. Not baked into exported PNGs.
    fn dot_grid_shape(&self, dot_color: Color) -> Shape {
        let mut shape = Shape::new();
        let cols = 24;
        let rows = 16;
        for row in 1..rows {
            for col in 1..cols {
                let wx = col as f32 / cols as f32;
                let wy = row as f32 / rows as f32;
                let x = (wx - self.pan.0) * self.zoom * SKETCH_W;
                let y = (wy - self.pan.1) * self.zoom * SKETCH_H;
                if (-4.0..=SKETCH_W + 4.0).contains(&x) && (-4.0..=SKETCH_H + 4.0).contains(&y) {
                    shape = shape.line([x, y], [x + 0.01, y], 3.0, LineCap::Round, dot_color);
                }
            }
        }
        shape.view_box(SKETCH_W, SKETCH_H)
    }

    fn shape(&self) -> Shape {
        let mut shape = Shape::new();
        for &index in &effective_stroke_indices(&self.strokes) {
            let stroke = &self.strokes[index];
            let color = rune::color::hex(&format!("#{:06x}", stroke.color)).unwrap_or(Color::BLACK);
            let width = stroke.effective_width();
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
                shape = shape.stroke(scaled, width, color);
            }
        }
        shape.view_box(960.0, 640.0)
    }
}

/// Decode a PNG/image byte slice with limits and letterbox it onto a white
/// 960x640 RGBA frame so on-screen canvas coordinates and exported PNG align 1:1.
fn decode_letterboxed_background(png: &[u8]) -> anyhow::Result<((u32, u32), image::RgbaImage)> {
    anyhow::ensure!(
        !png.is_empty() && png.len() as u64 <= 50 * 1024 * 1024,
        "Background image is empty or too large"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(256 * 1024 * 1024);

    let mut dim_reader =
        image::ImageReader::new(std::io::Cursor::new(png)).with_guessed_format()?;
    dim_reader.limits(limits.clone());
    let (src_w, src_h) = dim_reader
        .into_dimensions()
        .map_err(|e| anyhow::anyhow!("Invalid image header: {e}"))?;
    anyhow::ensure!(
        src_w > 0 && src_h > 0 && u64::from(src_w) * u64::from(src_h) <= 64_000_000,
        "Background image dimensions are unsupported"
    );
    let mut reader = image::ImageReader::new(std::io::Cursor::new(png)).with_guessed_format()?;
    reader.limits(limits);
    let decoded = reader.decode()?;
    let fitted = if decoded.width() > 960 || decoded.height() > 640 {
        decoded.thumbnail(960, 640)
    } else {
        let scale = (960.0 / decoded.width() as f32).min(640.0 / decoded.height() as f32);
        let nw = (decoded.width() as f32 * scale).round().clamp(1.0, 960.0) as u32;
        let nh = (decoded.height() as f32 * scale).round().clamp(1.0, 640.0) as u32;
        decoded.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
    };
    let fg = fitted.to_rgba8();
    let mut frame = image::RgbaImage::from_pixel(960, 640, image::Rgba([255, 255, 255, 255]));
    let ox = ((960 - fg.width()) / 2) as i64;
    let oy = ((640 - fg.height()) / 2) as i64;
    image::imageops::overlay(&mut frame, &fg, ox, oy);
    Ok(((src_w, src_h), frame))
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
    tuner_window: Option<WindowHandle>,
    sketch_window_open: bool,
    theme_choice: ThemeChoice,
    system_dark: bool,
    tuner_mode_dark: bool,
    last_reload_check: Instant,
    last_theme_check: Instant,
    glass_tuner: Option<tuner::Tuner>,
    selected: HashSet<Uuid>,
    collapsed: HashSet<Uuid>,
    status: String,
    status_expires: Option<Instant>,
    search: TextEdit,
    composer: TextEdit,
    section_name: TextEdit,
    composer_open: bool,
    section_open: bool,
    section_switch_open: bool,
    section_switch_query: TextEdit,
    section_switch_index: usize,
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
    lightbox: Option<Attachment>,
    lightbox_preview: std::cell::RefCell<Option<(String, AttachmentPreview)>>,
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
    "https://api.github.com/repos/mahammadismayilov/honcha/releases/latest";

#[cfg(target_os = "windows")]
mod winhttp {
    use std::{ffi::c_void, fs::File, io::Write, path::Path};
    use windows::{
        Win32::Networking::WinHttp::{
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
            WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DEFAULT,
            WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle,
            WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
            WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
        },
        core::PCWSTR,
    };

    struct HttpUrl {
        host: String,
        path: String,
        port: u16,
        secure: bool,
    }

    struct Handle(*mut c_void);

    impl Handle {
        fn new(ptr: *mut c_void, what: &str) -> Result<Self, String> {
            if ptr.is_null() {
                return Err(format!(
                    "{what} failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Self(ptr))
        }

        fn raw(&self) -> *mut c_void {
            self.0
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn parse_url(url: &str) -> Result<HttpUrl, String> {
        let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            (false, rest)
        } else {
            return Err(format!("Unsupported URL: {url}"));
        };
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        if authority.is_empty() {
            return Err("URL is missing a host".into());
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (
                host,
                port.parse::<u16>()
                    .map_err(|_| "Invalid URL port".to_string())?,
            ),
            None => (authority, if secure { 443 } else { 80 }),
        };
        if host.is_empty() {
            return Err("URL is missing a host".into());
        }
        Ok(HttpUrl {
            host: host.to_string(),
            path: path.to_string(),
            port,
            secure,
        })
    }

    fn open_request(url: &str, accept: Option<&str>) -> Result<(Handle, Handle, Handle), String> {
        let parsed = parse_url(url)?;
        let agent = wide("Honcha-Updater");
        let session = Handle::new(
            unsafe {
                WinHttpOpen(
                    PCWSTR(agent.as_ptr()),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                )
            },
            "WinHttpOpen",
        )?;
        unsafe {
            let _ = WinHttpSetTimeouts(session.raw(), 15_000, 15_000, 30_000, 120_000);
        }
        let host = wide(&parsed.host);
        let connect = Handle::new(
            unsafe { WinHttpConnect(session.raw(), PCWSTR(host.as_ptr()), parsed.port, 0) },
            "WinHttpConnect",
        )?;
        let verb = wide("GET");
        let path = wide(&parsed.path);
        let flags = if parsed.secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = Handle::new(
            unsafe {
                WinHttpOpenRequest(
                    connect.raw(),
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(path.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    std::ptr::null(),
                    flags,
                )
            },
            "WinHttpOpenRequest",
        )?;
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_DEFAULT.to_ne_bytes();
        unsafe {
            let _ = WinHttpSetOption(
                Some(request.raw() as *const c_void),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(policy.as_slice()),
            );
        }
        // WinHttpOpen already sets the session User-Agent; send only Accept.
        let headers: Vec<u16> = accept
            .map(|accept| format!("Accept: {accept}\r\n"))
            .unwrap_or_default()
            .encode_utf16()
            .collect();
        let headers = if headers.is_empty() {
            None
        } else {
            Some(headers.as_slice())
        };
        unsafe {
            WinHttpSendRequest(request.raw(), headers, None, 0, 0, 0)
                .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
            WinHttpReceiveResponse(request.raw(), std::ptr::null_mut())
                .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;
        }
        let mut status = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        let queried = unsafe {
            WinHttpQueryHeaders(
                request.raw(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status as *mut u32).cast()),
                &mut len,
                std::ptr::null_mut(),
            )
        };
        if queried.is_err() || !(200..300).contains(&status) {
            return Err(format!("Request failed (HTTP {status})"));
        }
        Ok((session, connect, request))
    }

    pub fn get(url: &str, accept: Option<&str>) -> Result<Vec<u8>, String> {
        let (_session, _connect, request) = open_request(url, accept)?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            unsafe {
                WinHttpReadData(
                    request.raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > 8 * 1024 * 1024 {
                return Err("Updater response is too large".into());
            }
        }
        Ok(out)
    }

    pub fn download(url: &str, dest: &Path) -> Result<(), String> {
        let (_session, _connect, request) = open_request(url, None)?;
        let mut file =
            File::create(dest).map_err(|e| format!("Could not create {}: {e}", dest.display()))?;
        let mut buf = vec![0u8; 64 * 1024];
        let result = (|| -> Result<(), String> {
            loop {
                let mut read = 0u32;
                unsafe {
                    WinHttpReadData(
                        request.raw(),
                        buf.as_mut_ptr().cast(),
                        buf.len() as u32,
                        &mut read,
                    )
                    .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
                }
                if read == 0 {
                    break;
                }
                file.write_all(&buf[..read as usize])
                    .map_err(|e| format!("Could not write updater download: {e}"))?;
            }
            file.flush()
                .map_err(|e| format!("Could not flush updater download: {e}"))?;
            Ok(())
        })();
        if result.is_err() {
            drop(file);
            let _ = std::fs::remove_file(dest);
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_https_urls_with_ports_and_queries() {
            let url = parse_url("https://api.github.com/repos/x/y/releases/latest?page=1").unwrap();
            assert_eq!(url.host, "api.github.com");
            assert_eq!(url.path, "/repos/x/y/releases/latest?page=1");
            assert_eq!(url.port, 443);
            assert!(url.secure);
            let local = parse_url("http://localhost:8080/a/b").unwrap();
            assert_eq!(local.host, "localhost");
            assert_eq!(local.path, "/a/b");
            assert_eq!(local.port, 8080);
            assert!(!local.secure);
            assert!(parse_url("ftp://example.com").is_err());
            assert!(parse_url("https:///missing-host").is_err());
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod winhttp {
    use std::path::Path;

    pub fn get(_url: &str, _accept: Option<&str>) -> Result<Vec<u8>, String> {
        Err("The updater requires Windows WinHTTP".into())
    }

    pub fn download(_url: &str, _dest: &Path) -> Result<(), String> {
        Err("The updater requires Windows WinHTTP".into())
    }
}

/// Returns Some((version, setup_asset_url)) when a newer release exists.
fn check_latest_release() -> Result<Option<(String, String)>, String> {
    let body = winhttp::get(RELEASES_LATEST_URL, Some("application/vnd.github+json"))?;
    let text = String::from_utf8(body).map_err(|e| e.to_string())?;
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
                    .map(|n| n.starts_with("Honcha-Setup-") && n.ends_with(".exe"))
                    .unwrap_or(false)
            })
        })
        .and_then(|a| a["browser_download_url"].as_str())
        .ok_or_else(|| "no installer asset in the latest release".to_string())?;
    Ok(Some((tag, url.to_string())))
}

fn download_setup(url: &str, version: &str) -> Result<PathBuf, String> {
    let dest = std::env::temp_dir().join(format!("Honcha-Setup-{version}.exe"));
    winhttp::download(url, &dest)?;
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
    default_data_dir()
}

fn edit_with_caret_end(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    let end = edit.text.len();
    edit.anchor = end;
    edit.focus = end;
    edit
}

fn init() -> State {
    let store = Store::open(data_dir()).expect("honcha: open store");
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
    let theme_choice = store.data.settings.theme;
    let system_dark = if headless() {
        false
    } else {
        Native::system_dark_mode()
    };
    let (glass_tuner, glass_tuner_error) = match tuner::Tuner::start(&store.directory) {
        Some((watcher, error)) => (Some(watcher), error),
        None => (None, None),
    };
    tuner::activate(glass_tuner.as_ref());
    let tuner_mode_dark = theme::is_dark(theme_choice, system_dark);
    let now = Instant::now();
    let mut state = State {
        store,
        native,
        cache: None,
        app_handle: None,
        update: UpdateState::Idle,
        settings_window: None,
        sketch_window: None,
        tuner_window: None,
        sketch_window_open: false,
        theme_choice,
        system_dark,
        tuner_mode_dark,
        last_reload_check: now,
        last_theme_check: now,
        glass_tuner,
        selected: HashSet::new(),
        collapsed: HashSet::new(),
        status,
        status_expires: None,
        search: TextEdit::default(),
        composer: TextEdit::default(),
        section_name: TextEdit::default(),
        composer_open: false,
        section_open: false,
        section_switch_open: false,
        section_switch_query: TextEdit::default(),
        section_switch_index: 0,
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
        lightbox: None,
        lightbox_preview: std::cell::RefCell::new(None),
        attachment_previews: std::cell::RefCell::new(HashMap::new()),
    };
    if let Some(error) = glass_tuner_error {
        let message = format!("Glass tuning: {error}");
        state.status = message;
        state.status_expires = Some(now + Duration::from_millis(5000));
    }
    state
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
const LIGHTBOX_MAX_W: u32 = 1200;
const LIGHTBOX_MAX_H: u32 = 900;

fn decode_bounded_image(path: &std::path::Path) -> Option<image::DynamicImage> {
    // Guard file size from metadata before reading bytes into RAM.
    let file_len = std::fs::metadata(path).ok()?.len();
    if file_len == 0 || file_len > 50 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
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
    reader.decode().ok()
}

fn decode_attachment_preview_sized(
    store: &Store,
    cache: &ImageCache,
    id: &str,
    max_w: u32,
    max_h: u32,
) -> Option<AttachmentPreview> {
    let path = store.attachment_path(id).ok()?;
    let decoded = decode_bounded_image(&path)?;
    let thumb = if decoded.width() > max_w || decoded.height() > max_h {
        decoded.thumbnail(max_w, max_h)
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

fn decode_attachment_preview(
    store: &Store,
    cache: &ImageCache,
    id: &str,
) -> Option<AttachmentPreview> {
    decode_attachment_preview_sized(store, cache, id, THUMB_MAX_W, THUMB_MAX_H)
}

fn lightbox_preview_for(s: &State, attachment: &Attachment) -> Option<AttachmentPreview> {
    if let Some((cached_id, preview)) = s.lightbox_preview.borrow().as_ref()
        && cached_id == &attachment.id
    {
        return Some(preview.clone());
    }
    let cache = s.cache.as_ref()?;
    let preview = decode_attachment_preview_sized(
        &s.store,
        cache,
        &attachment.id,
        LIGHTBOX_MAX_W,
        LIGHTBOX_MAX_H,
    )?;
    *s.lightbox_preview.borrow_mut() = Some((attachment.id.clone(), preview.clone()));
    Some(preview)
}

/// Thumbnail element for a decoded image, sized inside `max_w x max_h` with
/// the image letterboxed inside (Fit) and a crisp rounded hairline overlay.
fn attachment_thumb_sized(
    preview: &AttachmentPreview,
    max_w: f32,
    max_h: f32,
    min_side: f32,
    radius: f32,
    border: Color,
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
                .border(1.0, border)
                .inert(),
        )
}

fn attachment_thumb(preview: &AttachmentPreview, border: Color) -> El {
    attachment_thumb_sized(preview, 180.0, 120.0, 44.0, 8.0, border)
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

    fn palette(&self) -> Palette {
        let mut palette = Palette::for_theme(self.theme_choice, self.system_dark);
        if let Some(tuning) = tuner::current() {
            apply_glass_tuning(&mut palette, &tuning);
        }
        palette
    }

    /// Applies a live glass edit from the tuner window. `save` writes the
    /// tuning file on drag release and discrete actions.
    fn edit_glass(&mut self, edit: impl FnOnce(&mut GlassTuning), save: bool) {
        let mut save_error = None;
        if let Some(watcher) = &mut self.glass_tuner {
            if let Some(tuning) = watcher.update(edit) {
                tuner::publish(Some(tuning));
            }
            if save && let Err(err) = watcher.save() {
                save_error = Some(err);
            }
        }
        if let Some(err) = save_error {
            self.set_status(format!("Glass tuning save: {err}"));
        }
    }

    fn set_status(&mut self, message: impl Into<String>) {
        let msg = message.into();
        self.status_expires =
            (!msg.is_empty()).then(|| Instant::now() + Duration::from_millis(3500));
        self.status = msg;
    }

    /// Reload external `notes.json` updates (for example from `honcha-cli`
    /// or its local MCP server) and reconcile UI state without disrupting an
    /// active drag gesture.
    fn reload_if_changed(&mut self) -> bool {
        if self.note_drag.is_some() {
            return false;
        }
        match self.store.reload_if_changed() {
            Ok(true) => {
                self.theme_choice = self.store.data.settings.theme;
                let live_notes: HashSet<Uuid> =
                    self.store.data.notes.iter().map(|n| n.id).collect();
                self.selected.retain(|id| live_notes.contains(id));
                self.collapsed.retain(|id| live_notes.contains(id));
                self.entered.retain(|id| live_notes.contains(id));
                if let Some(edit_id) = self.editing
                    && !live_notes.contains(&edit_id)
                {
                    self.editing = None;
                }
                if let Some(lb) = &self.lightbox {
                    let exists = self
                        .store
                        .data
                        .notes
                        .iter()
                        .flat_map(|n| n.attachments.iter())
                        .chain(self.pending.iter())
                        .any(|a| a.id == lb.id);
                    if !exists {
                        self.lightbox = None;
                    }
                }
                self.prune_attachment_previews();
                true
            }
            _ => false,
        }
    }

    /// Launch the Win32 frozen-screen region snip overlay on a worker thread,
    /// silently hiding Honcha (and any detached sketch/settings windows)
    /// without triggering focus-return to another app, then restore windows
    /// and load the snipped PNG onto the Sketch canvas background.
    fn trigger_screen_snip(&mut self) {
        static SNIP_ACTIVE: AtomicBool = AtomicBool::new(false);
        let Some(handle) = self.app_handle.clone() else {
            self.set_status("Screen snip requires a desktop session.");
            return;
        };
        if SNIP_ACTIVE.swap(true, Ordering::SeqCst) {
            return;
        }
        let was_sketch_window = self.sketch_window_open;
        let sketch_win = self.sketch_window.clone();
        if was_sketch_window && let Some(win) = &sketch_win {
            win.set_concealed(true);
        }
        let had_native = self.native.is_some();
        if let Some(native) = &self.native {
            native.hide_silent();
        }
        struct SnipGuard {
            restored: bool,
            had_native: bool,
            was_sketch_window: bool,
            sketch_win: Option<WindowHandle>,
        }
        impl Drop for SnipGuard {
            fn drop(&mut self) {
                if !self.restored {
                    if self.was_sketch_window
                        && let Some(win) = &self.sketch_win
                    {
                        win.set_concealed(false);
                        win.raise();
                    } else if self.had_native {
                        Native::show_current();
                    }
                }
                SNIP_ACTIVE.store(false, Ordering::SeqCst);
            }
        }
        let sketch_win_worker = sketch_win.clone();
        let spawned = rune::task::spawn("honcha-snip", move || {
            let mut guard = SnipGuard {
                restored: false,
                had_native,
                was_sketch_window,
                sketch_win: sketch_win_worker,
            };
            // Let the hide transition finish so Honcha is not in the capture.
            std::thread::sleep(Duration::from_millis(140));
            let outcome: Result<Option<Vec<u8>>, String> = match Native::snip_region() {
                Ok(Some(snip)) => encode_snip_png(&snip).map(Some).map_err(|e| e.to_string()),
                Ok(None) => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            let restore_sketch = guard.sketch_win.clone();
            handle.update(move |s: &mut State, _tx: &mut Tx| {
                if was_sketch_window {
                    if let Some(win) = &restore_sketch {
                        win.set_concealed(false);
                        win.raise();
                    }
                } else if let Some(native) = &s.native {
                    native.show();
                }
                match outcome {
                    Ok(Some(png)) => {
                        if let Err(e) = s.set_sketch_background_png(png) {
                            s.set_status(e.to_string());
                        }
                    }
                    Ok(None) => s.set_status("Snip cancelled."),
                    Err(e) => s.set_status(e),
                }
            });
            guard.restored = true;
        });
        if spawned.is_err() {
            SNIP_ACTIVE.store(false, Ordering::SeqCst);
            if was_sketch_window {
                if let Some(win) = &sketch_win {
                    win.set_concealed(false);
                    win.raise();
                }
            } else if let Some(native) = &self.native {
                native.show();
            }
            self.set_status("Could not start screen snip.");
        }
    }

    /// Load a PNG image onto the sketch canvas background (letterboxed to 960x640).
    fn set_sketch_background_png(&mut self, png: Vec<u8>) -> anyhow::Result<()> {
        let (src_size, frame) = decode_letterboxed_background(&png)?;
        let pixels = self.cache.as_ref().map(|cache| {
            let p = Pixels::new();
            cache.rgba_into(&p, frame.width(), frame.height(), frame.as_raw().clone());
            p
        });
        self.sketch.background_png = Some(png);
        self.sketch.background_image = Some(frame);
        self.sketch.background_pixels = pixels;
        self.sketch.background_size = Some(src_size);
        if !self.sketch_window_open {
            self.drawing_open = true;
        }
        self.set_status("Image loaded onto sketch canvas.");
        Ok(())
    }

    fn clear_sketch_background(&mut self) {
        self.sketch.background_png = None;
        self.sketch.background_image = None;
        self.sketch.background_pixels = None;
        self.sketch.background_size = None;
        self.set_status("Background image cleared.");
    }

    fn report(&mut self, result: anyhow::Result<()>, success: &str) {
        let msg = match result {
            Ok(()) => success.to_string(),
            Err(e) => e.to_string(),
        };
        self.set_status(msg);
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
            self.set_status("Save or clear your draft before editing another note.");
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
        self.set_status(if self.selected.len() > 1 {
            "Copied as a list."
        } else {
            "Copied."
        });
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
        self.set_status("Copied as a list.");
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
                self.set_status("Copied. Switch to your app and paste.");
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
                        Err(e) => s.set_status(e.to_string()),
                    }
                }
            }
            Ok(None) => {}
            Err(e) => s.set_status(format!("File dialog unavailable: {e}")),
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
            self.set_status(error);
        } else if count == 1 {
            self.set_status("Attached 1 file.");
        } else if count > 1 {
            self.set_status(format!("Attached {count} files."));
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
        self.set_status("Image attached.");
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
                width: 0.0,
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
            let file = std::env::temp_dir().join(format!("honcha-sketch-{nanos}.png"));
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
                self.set_status("Sketch copied. Paste into your prompt composer.");
            }
            None => {
                self.set_status(
                    "Image clipboard is available on Windows. Attach the sketch to save a PNG here.",
                );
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
            None => self.set_status("Settings unavailable."),
        }
    }

    fn open_glass_tuner(&mut self) {
        match &self.tuner_window {
            Some(handle) => handle.open(),
            None => self.set_status("Glass tuner unavailable."),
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
            None => self.set_status("Sketch window unavailable."),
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
        let _ = rune::task::spawn("honcha-update-check", move || {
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
        let _ = rune::task::spawn("honcha-update-download", move || {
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
            self.set_status("That shortcut already runs the other action.");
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
        self.section_switch_index = 0;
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

    fn step_section_switch(&mut self, delta: isize) {
        let count = self.section_switch_matches().len().min(6);
        if count == 0 {
            self.section_switch_index = 0;
            return;
        }
        let cur = self.section_switch_index.min(count - 1) as isize;
        self.section_switch_index = (cur + delta).rem_euclid(count as isize) as usize;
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
            self.section_switch_index = 0;
            self.all = true;
            self.set_status(format!("Active section: {name}."));
        } else {
            self.report(result, "");
        }
    }

    fn pick_selected_switch_match(&mut self) {
        let matches = self.section_switch_matches();
        if matches.is_empty() {
            return;
        }
        let idx = self
            .section_switch_index
            .min(matches.len().saturating_sub(1));
        self.switch_section(matches[idx]);
    }

    fn jump_to_section_index(&mut self, one_based: usize) -> bool {
        let Some(id) = self
            .store
            .data
            .sections
            .get(one_based.saturating_sub(1))
            .map(|s| s.id)
        else {
            return false;
        };
        self.switch_section(id);
        true
    }

    fn visible_note_order(&self) -> Vec<Uuid> {
        let grouped = self.visible();
        let mut ids = Vec::new();
        for section in &self.store.data.sections {
            if let Some(indices) = grouped.get(&section.id) {
                ids.extend(indices.iter().map(|&i| self.store.data.notes[i].id));
            }
        }
        ids
    }

    fn step_selection(&mut self, delta: isize) -> bool {
        let order = self.visible_note_order();
        if order.is_empty() {
            return false;
        }
        let next_idx = if let Some(current) = order.iter().position(|id| self.selected.contains(id))
        {
            if delta >= 0 {
                (current + delta as usize).min(order.len() - 1)
            } else {
                current.saturating_sub(delta.unsigned_abs())
            }
        } else if delta >= 0 {
            0
        } else {
            order.len() - 1
        };
        self.selected.clear();
        self.selected.insert(order[next_idx]);
        true
    }

    fn toggle_selected_done(&mut self) -> bool {
        if self.selected.is_empty() {
            return false;
        }
        let any_undone = self
            .store
            .data
            .notes
            .iter()
            .any(|n| self.selected.contains(&n.id) && !n.done);
        self.mark_selected_done(any_undone);
        true
    }

    fn selected_attachment_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for note in &self.store.data.notes {
            if !self.selected.contains(&note.id) {
                continue;
            }
            for a in &note.attachments {
                if let Ok(path) = self.store.attachment_path(&a.id) {
                    paths.push(path);
                }
            }
        }
        paths
    }

    fn copy_selected_file_paths(&mut self, tx: &mut Tx) {
        let paths = self.selected_attachment_paths();
        if paths.is_empty() {
            return;
        }
        let lines: Vec<String> = paths.iter().map(|p| format!("@{}", p.display())).collect();
        tx.copy(lines.join("\n"));
        self.set_status(if paths.len() == 1 {
            "File path copied."
        } else {
            "File paths copied."
        });
    }

    /// Escape ladder (GPUI `escape`): lightbox first, panels next, then selection, then hide.
    fn escape_ladder(&mut self) -> bool {
        if self.lightbox.is_some() {
            self.lightbox = None;
        } else if self.drawing_open && self.sketch.text_anchor.is_some() {
            self.cancel_sketch_text();
        } else if self.section_switch_open {
            self.section_switch_open = false;
            self.section_switch_query = TextEdit::default();
            self.section_switch_index = 0;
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
    if s.lightbox.is_some() {
        return true;
    }
    if ev.is_command('k') {
        s.open_section_switcher();
        tx.focus("section-switch", false);
        return true;
    }
    if s.section_switch_open {
        if matches!(ev.key, Key::Down) {
            s.step_section_switch(1);
            return true;
        }
        if matches!(ev.key, Key::Up) {
            s.step_section_switch(-1);
            return true;
        }
        if matches!(ev.key, Key::Enter) {
            s.pick_selected_switch_match();
            return true;
        }
    }
    for n in 1..=9usize {
        if let Some(ch) = char::from_digit(n as u32, 10)
            && ev.is_command(ch)
        {
            return s.jump_to_section_index(n);
        }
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
/// focus). Composer Ctrl+Enter never reaches here - the editor submits via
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
    if !tx.text_focused()
        && !s.drawing_open
        && !s.section_switch_open
        && !s.section_open
        && s.lightbox.is_none()
    {
        if matches!(ev.key, Key::Down) {
            return s.step_selection(1);
        }
        if matches!(ev.key, Key::Up) {
            return s.step_selection(-1);
        }
        if matches!(&ev.key, Key::Text(t) if t == " ") {
            return s.toggle_selected_done();
        }
        if matches!(&ev.key, Key::Text(t) if t.eq_ignore_ascii_case("e")) && s.selected.len() == 1 {
            let id = *s.selected.iter().next().unwrap();
            if let Some(text) = s
                .store
                .data
                .notes
                .iter()
                .find(|n| n.id == id)
                .map(|n| n.text.clone())
            {
                s.edit_note(id, text, tx);
                return true;
            }
        }
        if matches!(ev.key, Key::Delete | Key::Backspace)
            && !s.selected.is_empty()
            && confirm_dialog(
                "Delete selected notes?",
                "Attached files remain in your data folder. Export a backup if you want to keep these notes.",
                "Delete",
            )
        {
            s.delete_selected(true);
            return true;
        }
    }
    false
}

/// Canvas placement `(left, top, width, height)` for the 960x640 background
/// image so it stays 1:1 aligned with `Sketch::shape()` and `to_canvas()`
/// across arbitrary pan and zoom.
fn sketch_bg_rect(pan: (f32, f32), zoom: f32, view_size: (f32, f32)) -> (f32, f32, f32, f32) {
    (
        -pan.0 * zoom * view_size.0,
        -pan.1 * zoom * view_size.1,
        view_size.0 * zoom,
        view_size.1 * zoom,
    )
}

/// Encode a raw RGBA `SnipImage` from `Native::snip_region()` into PNG bytes.
fn encode_snip_png(snip: &SnipImage) -> anyhow::Result<Vec<u8>> {
    let img = image::RgbaImage::from_raw(snip.width, snip.height, snip.rgba.clone())
        .ok_or_else(|| anyhow::anyhow!("Invalid snip image buffer"))?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

/// Drains the same `NativeEvent` channel the GPUI app polls every 100 ms,
/// auto-dismisses expired transient status toasts, picks up external CLI/MCP
/// note changes, and tracks live Windows Light/Dark mode switches.
fn poll_events(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let now = Instant::now();
    if let Some(expires) = s.status_expires
        && now >= expires
    {
        s.status.clear();
        s.status_expires = None;
        changed = true;
    }
    if now.duration_since(s.last_reload_check) >= Duration::from_millis(500) {
        s.last_reload_check = now;
        if s.reload_if_changed() {
            changed = true;
        }
    }
    let glass_poll = match &mut s.glass_tuner {
        Some(watcher) => watcher.poll_due(now),
        None => None,
    };
    if let Some(poll) = glass_poll
        && tuner::apply_poll(s, poll)
    {
        changed = true;
    }
    let Some(native) = &s.native else {
        return changed;
    };
    if now.duration_since(s.last_theme_check) >= Duration::from_secs(2) {
        s.last_theme_check = now;
        let dark = Native::system_dark_mode();
        if dark != s.system_dark {
            s.system_dark = dark;
            changed = true;
        }
    }
    let mut pending_status: Option<String> = None;
    let mut pending_error: Option<String> = None;
    while let Ok(event) = native.events.try_recv() {
        match event {
            NativeEvent::Captured(text, source) => match s.store.add(text, source, vec![]) {
                Ok(id) => {
                    s.selected = HashSet::from([id]);
                    pending_status = Some("Captured to your active section.".into());
                }
                Err(e) => pending_error = Some(e.to_string()),
            },
            NativeEvent::CaptureRequest(source) => native.capture(source),
            NativeEvent::Show => {
                native.show();
                if let Some(handle) = &s.app_handle {
                    handle.open();
                }
                s.composer_open = true;
                tx.focus("composer", false);
            }
            NativeEvent::Quit => tx.quit(),
            NativeEvent::Toggle => {
                if native.is_focused() {
                    native.hide();
                } else {
                    native.show();
                    if let Some(handle) = &s.app_handle {
                        handle.open();
                    }
                    s.composer_open = true;
                    tx.focus("composer", false);
                }
            }
            NativeEvent::Status(message) | NativeEvent::Attention(message) => {
                pending_status = Some(message);
            }
        }
        changed = true;
    }
    if let Some(err) = pending_error {
        s.set_status(err);
    } else if let Some(msg) = pending_status {
        s.set_status(msg);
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
    let attachment_count = s.selected_attachment_paths().len();
    let mut move_menu = PopupMenu::new();
    for section in &s.store.data.sections {
        move_menu = move_menu.item(PopupItem::new(
            format!("move-{}", section.id),
            section.name.clone(),
        ));
    }
    let mut menu = PopupMenu::new()
        .item(PopupItem::new("copy", "Copy"))
        .item(PopupItem::new("copy-list", "Copy as List"));
    if attachment_count > 0 {
        menu = menu.item(PopupItem::new(
            "copy-paths",
            if attachment_count == 1 {
                "Copy file path"
            } else {
                "Copy file paths"
            },
        ));
    }
    let menu = menu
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
        Some("copy-paths") => s.copy_selected_file_paths(tx),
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
    let mut menu = PopupMenu::new().item(PopupItem::new("settings", "Settings"));
    if s.glass_tuner.is_some() {
        menu = menu.item(PopupItem::new("glass-tuner", "Glass Tuner"));
    }
    menu = menu
        .separator()
        .item(PopupItem::new("new-section", "New section"))
        .item(PopupItem::new("show-done", "Show completed notes").checked(show_done))
        .item(PopupItem::new("capture", "Capture clipboard"))
        .separator()
        .item(PopupItem::new("pin", "Always on Top").checked(pin))
        .item(PopupItem::new("hide", "Hide Window"))
        .item(PopupItem::new("quit", "Quit Honcha"));
    tx.popup_menu(
        menu,
        press,
        |s: &mut State, picked, tx: &mut Tx| match picked {
            Some("settings") => s.open_settings(),
            Some("glass-tuner") => s.open_glass_tuner(),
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
    ToolPen,
    ToolLine,
    ToolArrow,
    ToolBox,
    ToolCircle,
    ToolText,
    ToolEraser,
    Undo,
    ResetView,
    Grid,
}

/// Vector chrome icons matching the GPUI app's canvas-drawn icons:
/// 1.2pt strokes in a 14pt box.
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
        ChromeIcon::ToolPen => Shape::new()
            .stroke_with(
                [
                    [3.0, 11.0],
                    [3.6, 8.4],
                    [9.5, 2.5],
                    [11.5, 4.5],
                    [5.6, 10.4],
                    [3.0, 11.0],
                ],
                true,
                1.2,
                LineCap::Round,
                stroke,
            )
            .line([8.0, 4.0], [10.0, 6.0], 1.1, LineCap::Round, stroke),
        ChromeIcon::ToolLine => {
            Shape::new().line([3.0, 11.0], [11.0, 3.0], 1.35, LineCap::Round, stroke)
        }
        ChromeIcon::ToolArrow => Shape::new()
            .line([3.0, 11.0], [11.0, 3.0], 1.25, LineCap::Round, stroke)
            .stroke_with(
                [[6.2, 3.0], [11.0, 3.0], [11.0, 7.8]],
                false,
                1.25,
                LineCap::Round,
                stroke,
            ),
        ChromeIcon::ToolBox => Shape::new().stroke_with(
            [
                [2.5, 3.0],
                [11.5, 3.0],
                [11.5, 11.0],
                [2.5, 11.0],
                [2.5, 3.0],
            ],
            true,
            1.2,
            LineCap::Round,
            stroke,
        ),
        ChromeIcon::ToolCircle => {
            let circle: Vec<[f32; 2]> = (0..=28)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 28.0;
                    [7.0 + 4.5 * a.cos(), 7.0 + 4.5 * a.sin()]
                })
                .collect();
            Shape::new().stroke(circle, 1.2, stroke)
        }
        ChromeIcon::ToolText => Shape::new()
            .line([3.0, 3.5], [11.0, 3.5], 1.3, LineCap::Round, stroke)
            .line([7.0, 3.5], [7.0, 11.0], 1.3, LineCap::Round, stroke)
            .line([5.2, 11.0], [8.8, 11.0], 1.2, LineCap::Round, stroke),
        ChromeIcon::ToolEraser => Shape::new()
            .stroke_with(
                [
                    [2.8, 9.2],
                    [7.8, 3.0],
                    [11.8, 6.2],
                    [8.0, 11.0],
                    [4.2, 11.0],
                    [2.8, 9.2],
                ],
                true,
                1.2,
                LineCap::Round,
                stroke,
            )
            .line([5.4, 6.0], [9.4, 9.2], 1.1, LineCap::Round, stroke),
        ChromeIcon::Undo => Shape::new()
            .stroke_with(
                [[5.5, 4.0], [2.5, 6.5], [5.5, 9.0]],
                false,
                1.2,
                LineCap::Round,
                stroke,
            )
            .stroke_with(
                [
                    [2.8, 6.5],
                    [8.8, 6.5],
                    [11.0, 8.2],
                    [11.0, 10.5],
                    [8.5, 11.2],
                ],
                false,
                1.2,
                LineCap::Round,
                stroke,
            ),
        ChromeIcon::ResetView => {
            let arc: Vec<[f32; 2]> = (0..=20)
                .map(|i| {
                    let a = -0.3 + i as f32 * (std::f32::consts::PI * 1.55) / 20.0;
                    [7.0 + 4.3 * a.cos(), 7.0 + 4.3 * a.sin()]
                })
                .collect();
            Shape::new().stroke(arc, 1.2, stroke).stroke_with(
                [[9.2, 2.2], [11.4, 5.2], [8.0, 5.4]],
                false,
                1.2,
                LineCap::Round,
                stroke,
            )
        }
        ChromeIcon::Grid => {
            let mut s = Shape::new();
            for y in [3.5, 7.0, 10.5] {
                for x in [3.5, 7.0, 10.5] {
                    s = s.line([x, y], [x + 0.01, y], 1.8, LineCap::Round, stroke);
                }
            }
            s
        }
    };
    canvas(shape.view_box(14.0, 14.0)).size(14.0, 14.0)
}

fn caption_button(p: &Palette, icon: ChromeIcon, label: &'static str, action: WindowAction) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        .hover_fill(p.hover)
        .on_press(move |_s: &mut State| window_action(action))
        .child(chrome_icon_colored(icon, p.muted))
}

fn caption_button_tx(
    p: &Palette,
    icon: ChromeIcon,
    label: &'static str,
    handler: impl Fn(&mut Tx) + 'static,
) -> El {
    el().key(label)
        .role("button")
        .label(label)
        .size(30.0, 30.0)
        .center()
        .hover_fill(p.hover)
        .on_press(move |_s: &mut State, tx: &mut Tx| handler(tx))
        .child(chrome_icon_colored(icon, p.muted))
}

fn glass_caption_button(
    p: &Palette,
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
        .hover_fill(p.glass_caption_hover)
        .on_press(move |_s: &mut State, tx: &mut Tx| handler(tx))
        .child(chrome_icon_colored(icon, p.glass_caption_icon))
}

fn text_button(p: &Palette, key: &'static str, label: &'static str, fg: Color) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(6.0)
        .px(8.0)
        .py(4.0)
        .hover_fill(p.button_hover)
        .child(text(label).font(type_::LABEL).color(fg))
}

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

/// Insertion bar edge shown on a note card while another note is dragged over it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DropBar {
    Top,
    Bottom,
}

/// View-side flags for one note card (selection, drag state, thumbnails).
struct NoteCardView<'a> {
    selected: bool,
    collapsed: bool,
    animations: bool,
    entered: bool,
    dragging: bool,
    drop_bar: Option<DropBar>,
    previews: &'a [Option<AttachmentPreview>],
    palette: Palette,
}

fn note_card(note: &Note, view: &NoteCardView) -> El {
    let p = view.palette;
    let selected = view.selected;
    let collapsed = view.collapsed;
    let animations = view.animations;
    let entered = view.entered;
    let dragging = view.dragging;
    let drop_bar = view.drop_bar;
    let attachment_previews = view.previews;
    let id = note.id;
    let done = note.done;
    let check = el()
        .key("check")
        .role("button")
        .label("Toggle done")
        .size(16.0, 16.0)
        .radius(8.0)
        .border(1.0, if done { p.accent } else { p.muted })
        .fill(if done { p.accent } else { Color::TRANSPARENT })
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
    let style = MarkdownStyle::neutral(p.is_dark);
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

    // Split image previews from file chips so multi-image notes render in a
    // compact 2-column thumbnail grid.
    let mut images: Vec<(&Attachment, &AttachmentPreview)> = Vec::new();
    let mut files: Vec<&Attachment> = Vec::new();
    for (attachment, preview) in note.attachments.iter().zip(attachment_previews.iter()) {
        match preview {
            Some(prev) => images.push((attachment, prev)),
            None => files.push(attachment),
        }
    }
    let image_card = |attachment: &Attachment, preview: &AttachmentPreview, compact: bool| {
        let attachment_clone = attachment.clone();
        let drag_id = attachment.id.clone();
        let thumb = if compact {
            attachment_thumb_sized(preview, 140.0, 96.0, 44.0, 8.0, p.line)
        } else {
            attachment_thumb(preview, p.line)
        };
        el().key(format!("file/{}", attachment.id))
            .role("button")
            .label("Preview image")
            .radius(8.0)
            .hover_fill(p.glass_caption_hover)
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
                    s.set_status("Attachment dragged out.");
                }
            })
            .on_press(move |s: &mut State, _tx: &mut Tx| {
                s.lightbox = Some(attachment_clone.clone());
            })
            .child(
                col()
                    .gap(4.0)
                    .child(thumb)
                    .child(text(attachment.name.clone()).font(small()).color(p.muted)),
            )
    };
    if images.len() == 1 {
        body = body.child(image_card(images[0].0, images[0].1, false));
    } else if images.len() >= 2 {
        let mut grid = col().key(format!("img-grid/{id}")).w_full().gap(6.0);
        for chunk in images.chunks(2) {
            let mut pair = row().w_full().gap(6.0);
            for (attachment, preview) in chunk {
                pair = pair.child(image_card(attachment, preview, true));
            }
            grid = grid.child(pair);
        }
        body = body.child(grid);
    }
    for attachment in files {
        let attachment_id = attachment.id.clone();
        let drag_id = attachment_id.clone();
        let chip = el()
            .key(format!("file/{}", attachment.id))
            .role("button")
            .label("Open attachment")
            .radius(6.0)
            .px(8.0)
            .py(4.0)
            .hover_fill(p.button_hover)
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
                    s.set_status("Attachment dragged out.");
                }
            })
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if let Ok(path) = s.store.attachment_path(&attachment_id)
                    && let Err(e) = tx.open_path(path)
                {
                    s.set_status(e.to_string());
                }
            })
            .child(
                text(format!("↗ {}", attachment.name))
                    .font(type_::LABEL)
                    .color(p.accent),
            );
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
            if selected {
                p.accent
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
        .fill(p.card)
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
                            Ok(()) => s.set_status("Note moved."),
                            Err(e) => s.set_status(e.to_string()),
                        }
                    }
                }
            }
        });
    if let Some(edge) = drop_bar {
        let bar = row()
            .key(format!("drop-bar/{id}"))
            .center_y()
            .h(6.0)
            .child(el().size(6.0, 6.0).radius(3.0).fill(p.accent))
            .child(el().grow(1.0).h(2.0).fill(p.accent))
            .inert();
        card = card.child(match edge {
            DropBar::Top => bar.pin(Some(6.0), Some(0.0), Some(6.0), None),
            DropBar::Bottom => bar.pin(Some(6.0), None, Some(6.0), Some(0.0)),
        });
    }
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

fn sketch_panel(s: &State, p: &Palette, fullscreen: bool, in_window: bool, animations: bool) -> El {
    let tool_button = |key: &'static str, label: &'static str, icon: ChromeIcon, tool: Tool| {
        let active = s.sketch.tool == tool;
        el().key(key)
            .role("button")
            .label(label)
            .size(26.0, 26.0)
            .center()
            .radius(7.0)
            .fill(if active {
                p.accent.alpha(0.14)
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if active {
                p.accent.alpha(0.20)
            } else {
                p.button_hover
            })
            .child(chrome_icon_colored(
                icon,
                if active { p.accent } else { p.ink },
            ))
            .on_press(move |s: &mut State| {
                if s.sketch.tool == Tool::Text && tool != Tool::Text {
                    s.commit_sketch_text();
                }
                s.sketch.tool = tool;
            })
    };
    let size_button = |key: &'static str, label: &'static str, width: f32, dot_px: f32| {
        let active = (s.sketch.stroke_width - width).abs() < 0.25;
        el().key(key)
            .role("button")
            .label(label)
            .size(22.0, 22.0)
            .center()
            .radius(7.0)
            .fill(if active {
                p.accent.alpha(0.14)
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(p.button_hover)
            .on_press(move |s: &mut State| {
                s.sketch.stroke_width = width;
                s.persist_sketch();
            })
            .child(
                el().size(dot_px, dot_px)
                    .radius(dot_px * 0.5)
                    .fill(if active { p.accent } else { p.muted }),
            )
    };
    let mut colors = row().key("sketch-colors").gap(7.0).center_y();
    for (i, color) in [ACCENT, "#262b2e", "#64876d", "#557ab1", "#c05555"]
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
                    if active { 2.0 } else { 1.0 },
                    if active {
                        p.accent
                    } else if p.is_dark {
                        p.window_border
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
        .h_full()
        .radius(WINDOW_RADIUS)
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
            s.sketch.zoom_about_center(1.0 + ev.delta);
            if matches!(ev.phase, GesturePhase::Ended) {
                s.persist_sketch();
            }
            true
        });
    let (view_w, view_h) = if s.sketch.view_size.0 > 0.0 && s.sketch.view_size.1 > 0.0 {
        s.sketch.view_size
    } else {
        (384.0, 300.0)
    };
    let to_canvas = |pt: (f32, f32)| {
        (
            (pt.0 - s.sketch.pan.0) * s.sketch.zoom * view_w,
            (pt.1 - s.sketch.pan.1) * s.sketch.zoom * view_h,
        )
    };
    let mut canvas_wrap = el()
        .key("sketch-canvas-wrap")
        .w_full()
        .grow(1.0)
        .min_h(if in_window { 200.0 } else { 180.0 })
        .radius(WINDOW_RADIUS)
        .clip_rounded(WINDOW_RADIUS)
        .fill(p.sketch_canvas_bg);
    if let Some(bg) = &s.sketch.background_pixels {
        let (bx, by, bw, bh) = sketch_bg_rect(s.sketch.pan, s.sketch.zoom, (view_w, view_h));
        canvas_wrap = canvas_wrap.child(
            el().key("sketch-bg-layer")
                .absolute(bx, by)
                .size(bw, bh)
                .pixels_fit(bg, SurfaceFit::Fill)
                .inert(),
        );
    } else if s.sketch.show_grid {
        canvas_wrap = canvas_wrap.child(
            canvas(s.sketch.dot_grid_shape(p.sketch_grid_dot))
                .key("sketch-grid-layer")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .inert(),
        );
    }
    canvas_wrap = canvas_wrap.child(canvas_el).child(
        el().key("sketch-canvas-border")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .radius(WINDOW_RADIUS)
            .border(1.0, p.line)
            .inert(),
    );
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
                    .placeholder("Text", p.muted)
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
        .gap(10.0)
        .px(14.0)
        .pb(14.0);
    panel = panel.h_full();
    if !in_window {
        panel = panel.child(
            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .child(text("Sketch").font(type_::BODY).color(p.ink))
                .child(el().grow(1.0))
                .child(
                    text_button(p, "sketch-snip", "Snip", p.muted)
                        .on_press(|s: &mut State| s.trigger_screen_snip()),
                )
                .child(
                    text_button(p, "sketch-popout", "Pop out", p.muted)
                        .on_press(|s: &mut State| s.open_sketch_window()),
                )
                .child(
                    text_button(
                        p,
                        "sketch-fullscreen",
                        if fullscreen { "Exit" } else { "Full" },
                        p.muted,
                    )
                    .on_press(move |_s: &mut State, tx: &mut Tx| tx.set_full_screen(!fullscreen)),
                )
                .child(
                    text_button(p, "close-sketch", "×", p.muted).on_press(|s: &mut State| {
                        s.commit_sketch_text();
                        s.drawing_open = false;
                    }),
                ),
        );
    }
    let mut tools_row = row()
        .key("sketch-tools")
        .w_full()
        .gap(1.0)
        .center_y()
        .child(tool_button(
            "tool-pen",
            "Pen",
            ChromeIcon::ToolPen,
            Tool::Pen,
        ))
        .child(tool_button(
            "tool-line",
            "Line",
            ChromeIcon::ToolLine,
            Tool::Line,
        ))
        .child(tool_button(
            "tool-arrow",
            "Arrow",
            ChromeIcon::ToolArrow,
            Tool::Arrow,
        ))
        .child(tool_button(
            "tool-box",
            "Box",
            ChromeIcon::ToolBox,
            Tool::Box,
        ))
        .child(tool_button(
            "tool-ellipse",
            "Circle",
            ChromeIcon::ToolCircle,
            Tool::Ellipse,
        ))
        .child(tool_button(
            "tool-text",
            "Text",
            ChromeIcon::ToolText,
            Tool::Text,
        ))
        .child(tool_button(
            "tool-eraser",
            "Eraser",
            ChromeIcon::ToolEraser,
            Tool::Eraser,
        ))
        .child(el().grow(1.0))
        .child(
            el().key("tool-grid")
                .role("button")
                .label("Toggle dot grid")
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .fill(if s.sketch.show_grid && !s.sketch.has_background() {
                    p.accent.alpha(0.14)
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(p.button_hover)
                .on_press(|s: &mut State| {
                    s.sketch.show_grid = !s.sketch.show_grid;
                    s.persist_sketch();
                })
                .child(chrome_icon_colored(
                    ChromeIcon::Grid,
                    if s.sketch.show_grid && !s.sketch.has_background() {
                        p.accent
                    } else {
                        p.muted
                    },
                )),
        )
        .child(
            el().key("tool-undo")
                .role("button")
                .label("Undo")
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .hover_fill(p.button_hover)
                .on_press(|s: &mut State| {
                    if s.sketch.text_anchor.is_some() {
                        s.cancel_sketch_text();
                    } else {
                        s.sketch.strokes.pop();
                        s.persist_sketch();
                    }
                })
                .child(chrome_icon_colored(ChromeIcon::Undo, p.muted)),
        )
        .child(
            el().key("tool-reset-view")
                .role("button")
                .label("Reset view")
                .size(26.0, 26.0)
                .center()
                .radius(7.0)
                .hover_fill(p.button_hover)
                .on_press(|s: &mut State| {
                    s.sketch.pan = (0.0, 0.0);
                    s.sketch.zoom = 1.0;
                })
                .child(chrome_icon_colored(ChromeIcon::ResetView, p.muted)),
        );
    let _ = &mut tools_row;
    let mut actions_row = row()
        .key("sketch-actions")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(colors)
        .child(el().grow(1.0))
        .child(
            row()
                .key("sketch-weights")
                .gap(2.0)
                .center_y()
                .child(size_button("size-s", "Small stroke", STROKE_WIDTH_S, 4.0))
                .child(size_button("size-m", "Medium stroke", STROKE_WIDTH_M, 7.0))
                .child(size_button("size-l", "Large stroke", STROKE_WIDTH_L, 10.0)),
        );
    if s.sketch.has_background() {
        actions_row = actions_row.child(
            text_button(p, "sketch-clear-bg", "Clear bg", p.muted)
                .on_press(|s: &mut State| s.clear_sketch_background()),
        );
    }
    let mut panel = panel
        .child(tools_row)
        .child(actions_row)
        .child(canvas_el)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text_button(p, "copy-sketch", "Copy image", p.muted)
                        .on_press(|s: &mut State, tx: &mut Tx| s.copy_sketch_image(tx)),
                )
                .child(el().grow(1.0))
                .child(
                    el().key("attach-sketch")
                        .role("button")
                        .label("Attach sketch")
                        .radius(6.0)
                        .px(10.0)
                        .py(5.0)
                        .fill(p.sketch_attach_bg)
                        .hover_fill(p.sketch_attach_hover)
                        .on_press(|s: &mut State| s.attach_sketch())
                        .child(
                            text("Attach sketch")
                                .font(type_::LABEL)
                                .color(p.sketch_attach_fg),
                        ),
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
    let p = s.palette();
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
        .border(0.5, p.window_border)
        .fill(p.bg)
        .on_paste_content(|s: &mut State, content, _tx: &mut Tx| {
            if let Some(image) = content.image()
                && let Err(e) = s.set_sketch_background_png(image.png().to_vec())
            {
                s.set_status(e.to_string());
            }
        })
        .child(
            row()
                .key("sketch-window-header")
                .window_drag()
                .w_full()
                .px(14.0)
                .py(14.0)
                .gap(6.0)
                .center_y()
                .child(text("Sketch").font(type_::BODY).color(p.ink))
                .child(el().grow(1.0))
                .child(
                    text_button(&p, "sketch-snip", "Snip", p.muted)
                        .on_press(|s: &mut State| s.trigger_screen_snip()),
                )
                .child(
                    text_button(
                        &p,
                        "sketch-window-fullscreen",
                        if fullscreen {
                            "Exit fullscreen"
                        } else {
                            "Fullscreen"
                        },
                        p.muted,
                    )
                    .on_press(move |_s: &mut State, tx: &mut Tx| tx.set_full_screen(!fullscreen)),
                )
                .child(text_button(&p, "sketch-dock", "Dock", p.muted).on_press(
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
                        .fill(p.card)
                        .child(caption_button_tx(
                            &p,
                            ChromeIcon::Minimize,
                            "Minimize",
                            |tx| tx.minimize(),
                        ))
                        .child(caption_button_tx(&p, maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(caption_button_tx(&p, ChromeIcon::Close, "Close", |tx| {
                            tx.close_window()
                        })),
                ),
        )
        .child(
            el().key("sketch-window-body")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(sketch_panel(s, &p, fullscreen, true, s.animations)),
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
fn glass_button(p: &Palette, key: &'static str, label: &'static str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .radius(8.0)
        .px(10.0)
        .py(5.0)
        .fill(p.settings_btn_fill)
        .border(0.5, p.settings_btn_border)
        .hover_fill(p.settings_btn_hover)
        .box_shadow(Shadow {
            y: 0.5,
            blur: 1.5,
            color: c("#000000").alpha(if p.is_dark { 0.25 } else { 0.07 }),
            ..Shadow::default()
        })
        .child(text(label).font(type_::LABEL).color(p.ink))
}

/// A small translucent keycap (shortcut and chord labels).
fn glass_keycap(p: &Palette, label: &str, fg: Color) -> El {
    el().radius(7.0)
        .px(9.0)
        .py(4.0)
        .fill(p.settings_btn_fill)
        .border(0.5, p.settings_btn_border)
        .child(text(label.to_string()).font(small()).color(fg))
}

/// macOS-style inset group: a soft translucent panel with hairline dividers.
fn settings_group(p: &Palette, title: &str, rows: Vec<El>) -> El {
    let mut body = col()
        .w_full()
        .radius(18.0)
        .clip_rounded(18.0)
        .fill(p.settings_group_fill)
        .gradient(p.settings_group_top, p.settings_group_bottom)
        .border(0.5, p.settings_group_border)
        .box_shadow(Shadow {
            y: 1.0,
            blur: 2.0,
            color: c("#000000").alpha(if p.is_dark { 0.22 } else { 0.06 }),
            ..Shadow::default()
        });
    for (index, row_el) in rows.into_iter().enumerate() {
        if index > 0 {
            body = body.child(
                row()
                    .w_full()
                    .px(16.0)
                    .child(el().grow(1.0).h(0.5).fill(p.settings_divider)),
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
                .color(p.glass_label)
                .px(4.0),
        )
        .child(body)
}

fn toggle_row(
    p: &Palette,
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
            p.accent
        } else {
            p.settings_switch_off
        })
        .border(
            0.5,
            if enabled {
                c("#ffffff").alpha(0.18)
            } else {
                p.settings_switch_border_off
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
                .child(text(label).font(type_::BODY).color(p.ink))
                .child(text(description).font(small()).wrap().color(p.glass_muted)),
        )
        .child(
            el().key(format!("{key}-switch"))
                .role("button")
                .label(label)
                .hover_fill(p.settings_switch_hover)
                .radius(12.0)
                .on_press(handler)
                .child(track),
        )
}

fn timing_row(
    p: &Palette,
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
            .fill(p.settings_btn_fill)
            .border(0.5, p.settings_btn_border)
            .hover_fill(p.settings_btn_hover)
            .box_shadow(Shadow {
                y: 0.5,
                blur: 1.5,
                color: c("#000000").alpha(if p.is_dark { 0.22 } else { 0.07 }),
                ..Shadow::default()
            })
            .on_press(move |s: &mut State, _tx: &mut Tx| s.adjust_timing(interval, delta))
            .child(text(glyph).font(type_::LABEL).color(p.ink))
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
                .child(text(label).font(type_::BODY).color(p.ink))
                .child(text(description).font(small()).wrap().color(p.glass_muted)),
        )
        .child(step_button("minus", "-", -50))
        .child(
            el().key(format!("{key}-value")).min_w(60.0).center().child(
                text(format!("{value} ms"))
                    .font(small())
                    .color(p.glass_muted),
            ),
        )
        .child(step_button("plus", "+", 50))
}

fn chord_row(
    p: &Palette,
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
                .child(text(label).font(type_::BODY).color(p.ink))
                .child(text(description).font(small()).wrap().color(p.glass_muted)),
        )
        .child(
            el().key(format!("{key}-chord"))
                .role("button")
                .label(label)
                .radius(8.0)
                .fill(if recording {
                    p.accent.alpha(0.20)
                } else {
                    p.settings_btn_fill
                })
                .border(
                    0.5,
                    if recording {
                        p.accent.alpha(0.60)
                    } else {
                        p.settings_btn_border
                    },
                )
                .px(10.0)
                .py(5.0)
                .hover_fill(p.settings_btn_hover)
                .box_shadow(Shadow {
                    y: 0.5,
                    blur: 1.5,
                    color: c("#000000").alpha(if p.is_dark { 0.22 } else { 0.07 }),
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
                        "Press keys... Esc cancels"
                    } else {
                        current
                    })
                    .font(small())
                    .color(p.ink),
                ),
        )
}

fn tuner_key_capture(_s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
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

#[derive(Clone, Copy)]
enum TunerColor {
    Tint,
    Outline,
    Highlight,
}

impl TunerColor {
    fn title(self) -> &'static str {
        match self {
            TunerColor::Tint => "Tint",
            TunerColor::Outline => "Outline",
            TunerColor::Highlight => "Highlight",
        }
    }

    fn keys(self) -> [&'static str; 3] {
        match self {
            TunerColor::Tint => ["tuner-tint-r", "tuner-tint-g", "tuner-tint-b"],
            TunerColor::Outline => ["tuner-outline-r", "tuner-outline-g", "tuner-outline-b"],
            TunerColor::Highlight => [
                "tuner-highlight-r",
                "tuner-highlight-g",
                "tuner-highlight-b",
            ],
        }
    }

    fn hex(self, mode: &LensTuning) -> &str {
        match self {
            TunerColor::Tint => &mode.tint,
            TunerColor::Outline => &mode.outline,
            TunerColor::Highlight => &mode.highlight,
        }
    }

    fn rgb(self, mode: &LensTuning) -> [u8; 3] {
        hex_rgb_bytes(self.hex(mode)).unwrap_or([255, 255, 255])
    }

    fn write(self, mode: &mut LensTuning, rgb: [u8; 3]) {
        let hex = rgb_hex(rgb);
        match self {
            TunerColor::Tint => mode.tint = hex,
            TunerColor::Outline => mode.outline = hex,
            TunerColor::Highlight => mode.highlight = hex,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tuner_slider_row(
    p: &Palette,
    key: &'static str,
    label: &str,
    value: f32,
    display: String,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    on_change: impl Fn(&mut State, f32, bool) + 'static,
) -> El {
    let kit = Kit::neutral(p.is_dark);
    let slider = Slider::new(key, value)
        .range(range)
        .step(step)
        .keyboard_step(step)
        .hide_label()
        .control_size(ControlSize::Small)
        .fill()
        .on_change(on_change);
    col()
        .key(format!("{key}-row"))
        .w_full()
        .px(16.0)
        .py(8.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(label.to_string()).font(type_::LABEL).color(p.ink))
                .child(el().grow(1.0))
                .child(text(display).font(small()).color(p.glass_muted)),
        )
        .child(slider.build(&kit))
}

#[allow(clippy::too_many_arguments)]
fn tuner_lens_slider(
    p: &Palette,
    mode_dark: bool,
    key: &'static str,
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    decimals: usize,
    field: fn(&mut LensTuning) -> &mut f32,
) -> El {
    tuner_slider_row(
        p,
        key,
        label,
        value,
        format!("{:.*}", decimals, value),
        range,
        step,
        move |s: &mut State, value, done| {
            s.edit_glass(
                |tuning| {
                    let mode = if mode_dark {
                        &mut tuning.dark
                    } else {
                        &mut tuning.light
                    };
                    *field(mode) = value;
                },
                done,
            );
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn tuner_surface_slider(
    p: &Palette,
    mode_dark: bool,
    key: &'static str,
    label: &'static str,
    value: f32,
    step: f32,
    surface: fn(&mut GlassTuning) -> &mut SurfaceModes,
    field: fn(&mut SurfaceTuning) -> &mut f32,
) -> El {
    tuner_slider_row(
        p,
        key,
        label,
        value,
        format!("{value:.2}"),
        0.0..=1.0,
        step,
        move |s: &mut State, value, done| {
            s.edit_glass(
                |tuning| {
                    let modes = surface(tuning);
                    let mode = if mode_dark {
                        &mut modes.dark
                    } else {
                        &mut modes.light
                    };
                    *field(mode) = value;
                },
                done,
            );
        },
    )
}

fn tuner_color_slider(
    p: &Palette,
    mode_dark: bool,
    key: &'static str,
    label: &str,
    color: TunerColor,
    channel: usize,
    value: u8,
) -> El {
    tuner_slider_row(
        p,
        key,
        label,
        value as f32,
        value.to_string(),
        0.0..=255.0,
        1.0,
        move |s: &mut State, value, done| {
            let channel_value = value.round().clamp(0.0, 255.0) as u8;
            s.edit_glass(
                |tuning| {
                    let mode = if mode_dark {
                        &mut tuning.dark
                    } else {
                        &mut tuning.light
                    };
                    let mut rgb = color.rgb(mode);
                    rgb[channel] = channel_value;
                    color.write(mode, rgb);
                },
                done,
            );
        },
    )
}

fn tuner_view(s: &State, cx: &mut Cx<State>) -> El {
    let p = s.palette();
    let maximized = cx.is_maximized();
    let outer = window_radius(maximized);
    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
    let fallback = GlassTuning::default();
    let current = s.glass_tuner.as_ref().map(|watcher| watcher.current());
    let tuning = current.as_deref().unwrap_or(&fallback);
    let mode_dark = s.tuner_mode_dark;
    let mode = if mode_dark {
        &tuning.dark
    } else {
        &tuning.light
    };
    let tuning_path = s
        .glass_tuner
        .as_ref()
        .map(|watcher| watcher.path().display().to_string())
        .unwrap_or_default();

    let mode_button = |key: &'static str, label: &'static str, dark: bool| {
        let active = mode_dark == dark;
        el().key(key)
            .role("button")
            .label(label)
            .radius(7.0)
            .px(10.0)
            .py(4.0)
            .fill(if active {
                p.settings_seg_active_fill
            } else {
                Color::TRANSPARENT
            })
            .border(
                0.5,
                if active {
                    p.settings_seg_active_border
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.settings_seg_hover)
            .on_press(move |s: &mut State| {
                s.tuner_mode_dark = dark;
                s.theme_choice = if dark {
                    ThemeChoice::Dark
                } else {
                    ThemeChoice::Light
                };
            })
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { p.ink } else { p.glass_muted }),
            )
    };
    let mode_row = row()
        .w_full()
        .px(16.0)
        .py(11.0)
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Target mode").font(type_::BODY).color(p.ink))
                .child(
                    text("Previews this theme in the main window (not saved).")
                        .font(small())
                        .wrap()
                        .color(p.glass_muted),
                ),
        )
        .child(
            row()
                .radius(9.0)
                .fill(p.settings_seg_fill)
                .border(0.5, p.settings_seg_border)
                .px(2.5)
                .py(2.5)
                .gap(2.0)
                .child(mode_button("tuner-mode-dark", "Dark", true))
                .child(mode_button("tuner-mode-light", "Light", false)),
        );
    let actions_row = row()
        .w_full()
        .px(16.0)
        .py(11.0)
        .gap(8.0)
        .center_y()
        .child(
            glass_button(&p, "tuner-reset", "Reset defaults").on_press(|s: &mut State| {
                s.edit_glass(|tuning| *tuning = GlassTuning::default(), true);
            }),
        )
        .child(glass_button(&p, "tuner-copy", "Copy JSON").on_press(
            |s: &mut State, tx: &mut Tx| {
                if let Some(watcher) = &s.glass_tuner {
                    tx.copy(watcher.current().to_json_text());
                    s.set_status("Glass tuning JSON copied.");
                }
            },
        ))
        .child(el().grow(1.0))
        .child(
            text(if mode_dark {
                "Editing dark"
            } else {
                "Editing light"
            })
            .font(small())
            .color(p.glass_muted),
        );

    let lens_group = settings_group(
        &p,
        "Lens optics",
        vec![
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-veil",
                "Veil",
                mode.veil,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.veil,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-frost",
                "Frost",
                mode.frost,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.frost,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-tint-amount",
                "Tint amount",
                mode.tint_amount,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.tint_amount,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-bevel",
                "Bevel",
                mode.bevel,
                0.0..=40.0,
                0.5,
                1,
                |m| &mut m.bevel,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-depth",
                "Depth",
                mode.depth,
                0.0..=40.0,
                0.5,
                1,
                |m| &mut m.depth,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-dispersion",
                "Dispersion",
                mode.dispersion,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.dispersion,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-magnification",
                "Magnification",
                mode.magnification,
                0.8..=1.3,
                0.005,
                3,
                |m| &mut m.magnification,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-shadow",
                "Shadow",
                mode.shadow,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.shadow,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-rim",
                "Rim",
                mode.rim,
                0.0..=2.0,
                0.01,
                2,
                |m| &mut m.rim,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-light-angle",
                "Light angle",
                mode.light_angle,
                -3.15..=3.15,
                0.01,
                2,
                |m| &mut m.light_angle,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-outline-alpha",
                "Outline alpha",
                mode.outline_alpha,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.outline_alpha,
            ),
            tuner_lens_slider(
                &p,
                mode_dark,
                "tuner-highlight-alpha",
                "Highlight alpha",
                mode.highlight_alpha,
                0.0..=1.0,
                0.01,
                2,
                |m| &mut m.highlight_alpha,
            ),
        ],
    );

    let mut color_rows = Vec::new();
    for color in [TunerColor::Tint, TunerColor::Outline, TunerColor::Highlight] {
        let rgb = color.rgb(mode);
        color_rows.push(
            row()
                .w_full()
                .px(16.0)
                .pt(10.0)
                .pb(2.0)
                .gap(8.0)
                .center_y()
                .child(
                    el().size(14.0, 14.0)
                        .radius(4.0)
                        .fill(rune::color::hex(color.hex(mode)).unwrap_or(Color::WHITE))
                        .border(0.5, p.line),
                )
                .child(
                    text(format!("{}  {}", color.title(), rgb_hex(rgb)))
                        .font(type_::LABEL)
                        .color(p.ink),
                ),
        );
        let keys = color.keys();
        for (channel, channel_label) in ["R", "G", "B"].iter().enumerate() {
            color_rows.push(tuner_color_slider(
                &p,
                mode_dark,
                keys[channel],
                &format!("{} {channel_label}", color.title()),
                color,
                channel,
                rgb[channel],
            ));
        }
    }
    let color_group = settings_group(&p, "Colours", color_rows);

    let surface_mode = |modes: SurfaceModes| {
        if mode_dark { modes.dark } else { modes.light }
    };
    let switch_dims = surface_mode(tuning.section_switch);
    let toast_dims = surface_mode(tuning.toast);
    let lightbox_dims = surface_mode(tuning.lightbox);
    let surface_group = settings_group(
        &p,
        "Surface overrides",
        vec![
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-switch-frost",
                "Section switcher frost",
                switch_dims.frost,
                0.01,
                |t| &mut t.section_switch,
                |m| &mut m.frost,
            ),
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-switch-veil",
                "Section switcher veil",
                switch_dims.veil,
                0.01,
                |t| &mut t.section_switch,
                |m| &mut m.veil,
            ),
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-toast-frost",
                "Toast frost",
                toast_dims.frost,
                0.01,
                |t| &mut t.toast,
                |m| &mut m.frost,
            ),
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-toast-veil",
                "Toast veil",
                toast_dims.veil,
                0.01,
                |t| &mut t.toast,
                |m| &mut m.veil,
            ),
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-lightbox-frost",
                "Lightbox frost",
                lightbox_dims.frost,
                0.01,
                |t| &mut t.lightbox,
                |m| &mut m.frost,
            ),
            tuner_surface_slider(
                &p,
                mode_dark,
                "tuner-lightbox-veil",
                "Lightbox veil",
                lightbox_dims.veil,
                0.01,
                |t| &mut t.lightbox,
                |m| &mut m.veil,
            ),
        ],
    );

    let content = col()
        .key("tuner-content")
        .w_full()
        .px(24.0)
        .pb(24.0)
        .gap(20.0)
        .child(settings_group(&p, "Tuning", vec![mode_row, actions_row]))
        .child(lens_group)
        .child(color_group)
        .child(surface_group)
        .child(
            text(format!("Live file: {tuning_path}"))
                .font(small())
                .wrap()
                .px(4.0)
                .color(p.glass_muted),
        );

    col()
        .key("tuner-root")
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .gradient(p.settings_bg_top, p.settings_bg_bottom)
        .border(0.55, p.settings_border)
        .child(
            row()
                .key("tuner-header")
                .window_drag()
                .w_full()
                .px(24.0)
                .pt(18.0)
                .pb(14.0)
                .gap(10.0)
                .center_y()
                .child(
                    text("◐")
                        .font(tok::TextStyle::new(21.0, 400.0))
                        .color(p.glass_label),
                )
                .child(
                    text("Glass Tuner")
                        .font(tok::TextStyle::new(21.0, 600.0))
                        .color(p.ink),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("tuner-caption-pill")
                        .radius(15.0)
                        .clip_rounded(15.0)
                        .fill(p.settings_caption_fill)
                        .border(0.5, p.settings_caption_border)
                        .box_shadow(Shadow {
                            y: 1.0,
                            blur: 2.0,
                            color: c("#000000").alpha(if p.is_dark { 0.25 } else { 0.08 }),
                            ..Shadow::default()
                        })
                        .child(glass_caption_button(
                            &p,
                            ChromeIcon::Minimize,
                            "Minimize",
                            |tx| tx.minimize(),
                        ))
                        .child(glass_caption_button(&p, maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(glass_caption_button(&p, ChromeIcon::Close, "Close", |tx| {
                            tx.close_window()
                        })),
                ),
        )
        .child(
            el().key("tuner-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(content.scroll(ScrollSpec::default()).shrink().min_h(0.0)),
        )
}

fn settings_view(s: &State, cx: &mut Cx<State>) -> El {
    let p = s.palette();
    let maximized = cx.is_maximized();
    let outer = window_radius(maximized);
    let maximized_icon = if maximized {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
    let settings = &s.store.data.settings;
    let theme_seg_button = |key: &'static str, label: &'static str, choice: ThemeChoice| {
        let active = s.theme_choice == choice;
        el().key(key)
            .role("button")
            .label(label)
            .radius(7.0)
            .px(10.0)
            .py(4.0)
            .fill(if active {
                p.settings_seg_active_fill
            } else {
                Color::TRANSPARENT
            })
            .border(
                0.5,
                if active {
                    p.settings_seg_active_border
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.settings_seg_hover)
            .on_press(move |s: &mut State| {
                let result = s.store.change(|d| {
                    d.settings.theme = choice;
                    Ok(())
                });
                if result.is_ok() {
                    s.theme_choice = choice;
                    s.settings_notice = format!("Appearance: {label}.");
                } else {
                    s.report(result, "");
                    s.settings_notice = s.status.clone();
                }
            })
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { p.ink } else { p.glass_muted }),
            )
    };
    let appearance_row = glass_row()
        .key("appearance-row")
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Appearance").font(type_::BODY).color(p.ink))
                .child(
                    text("Match Windows or pick a theme.")
                        .font(small())
                        .wrap()
                        .color(p.glass_muted),
                ),
        )
        .child(
            row()
                .key("theme-segments")
                .radius(9.0)
                .fill(p.settings_seg_fill)
                .border(0.5, p.settings_seg_border)
                .px(2.5)
                .py(2.5)
                .gap(2.0)
                .child(theme_seg_button(
                    "theme-system",
                    "System",
                    ThemeChoice::System,
                ))
                .child(theme_seg_button("theme-light", "Light", ThemeChoice::Light))
                .child(theme_seg_button("theme-dark", "Dark", ThemeChoice::Dark)),
        );

    let mcp_config = r#"{ "command": "honcha-cli", "args": ["mcp"] }"#;
    let mcp_row = glass_row()
        .key("mcp-row")
        .gap(12.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text("Stdio MCP server").font(type_::BODY).color(p.ink))
                .child(
                    text("honcha-cli mcp")
                        .font(tok::TextStyle::new(11.0, 400.0))
                        .color(p.glass_muted),
                ),
        )
        .child(
            glass_button(&p, "copy-mcp-config", "Copy MCP config").on_press(
                move |s: &mut State, tx: &mut Tx| {
                    tx.copy(mcp_config.to_string());
                    s.set_status("MCP config copied.");
                    s.settings_notice = "MCP config copied.".into();
                },
            ),
        );

    let general = col()
        .key("settings-general")
        .w_full()
        .gap(20.0)
        .child(settings_group(
            &p,
            "Window",
            vec![
                appearance_row,
                toggle_row(
                    &p,
                    "pin",
                    "Always on top",
                    "Keep your notes above other windows.",
                    settings.always_on_top,
                    |s: &mut State, _tx| s.toggle_pin(),
                ),
                toggle_row(
                    &p,
                    "autostart",
                    "Start with Windows",
                    "Open Honcha when you sign in.",
                    settings.start_with_windows,
                    |s: &mut State, _tx| s.toggle_autostart(),
                ),
            ],
        ))
        .child(settings_group(
            &p,
            "Capture shortcuts",
            vec![
                toggle_row(
                    &p,
                    "double-shift",
                    "Double-tap Left Shift",
                    "Capture selected text from another app.",
                    settings.double_shift,
                    |s: &mut State, _tx| s.toggle_double_shift(),
                ),
                toggle_row(
                    &p,
                    "right-shift",
                    "Double-tap Right Shift",
                    "Show or hide your notes window.",
                    settings.right_shift_toggle,
                    |s: &mut State, _tx| s.toggle_right_shift(),
                ),
                timing_row(
                    &p,
                    "tap-interval",
                    "Double-tap interval",
                    "How close together the two taps must be.",
                    settings.shift_tap_interval_ms,
                    true,
                ),
                timing_row(
                    &p,
                    "hold-limit",
                    "Tap hold limit",
                    "A press held longer than this is not a tap.",
                    settings.shift_hold_limit_ms,
                    false,
                ),
            ],
        ))
        .child(settings_group(&p, "Local CLI & MCP", vec![mcp_row]))
        .child(settings_group(
            &p,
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
                            .color(p.glass_muted),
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
                            .fill(p.settings_btn_fill)
                            .border(0.5, p.settings_btn_border)
                            .hover_fill(p.settings_btn_hover)
                            .on_press(|_s: &mut State, tx: &mut Tx| {
                                let options = FileDialogOptions {
                                    title: "Export Honcha backup".into(),
                                    file_name: Some("Honcha-backup.json".into()),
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
                            .child(text("Export backup").font(type_::LABEL).color(p.ink)),
                    )
                    .child(
                        el()
                            .key("import")
                            .role("button")
                            .label("Restore backup")
                            .radius(8.0)
                            .px(9.0)
                            .py(5.0)
                            .fill(p.settings_btn_fill)
                            .border(0.5, p.settings_btn_border)
                            .hover_fill(p.settings_btn_hover)
                            .on_press(|_s: &mut State, tx: &mut Tx| {
                                let options = FileDialogOptions {
                                    title: "Restore Honcha backup".into(),
                                    filters: vec![("Honcha backup".into(), vec!["json".into()])],
                                    ..Default::default()
                                };
                                tx.open_files(options, |s: &mut State, result, _tx| match result {
                                    Ok(Some(paths)) => {
                                        if let Some(path) = paths.first() {
                                            let path = path.clone();
                                            if confirm_dialog(
                                                "Restore Honcha backup?",
                                                "Replace your current notes? Your previous notes file will remain as notes.json.bak. Export a full backup first to preserve attachments separately.",
                                                "Restore",
                                            ) {
                                                let r = s.store.import(&path);
                                                if r.is_ok() {
                                                    s.theme_choice = s.store.data.settings.theme;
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
                                        s.set_status(format!("File dialog unavailable: {e}"));
                                        s.settings_notice = s.status.clone();
                                    }
                                });
                            })
                            .child(text("Restore backup").font(type_::LABEL).color(p.ink)),
                    )
                    .child(
                        el()
                            .key("data-folder")
                            .role("button")
                            .label("Open data folder")
                            .radius(8.0)
                            .px(9.0)
                            .py(5.0)
                            .fill(p.settings_btn_fill)
                            .border(0.5, p.settings_btn_border)
                            .hover_fill(p.settings_btn_hover)
                            .on_press(|s: &mut State, tx: &mut Tx| {
                                let dir = s.store.directory.clone();
                                if let Err(e) = tx.open_path(dir) {
                                    s.set_status(e.to_string());
                                    s.settings_notice = s.status.clone();
                                }
                            })
                            .child(text("Open data folder").font(type_::LABEL).color(p.ink)),
                    ),
            ],
        ))
        .child(settings_group(
            &p,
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
                            .fill(p.accent)
                            .hover_fill(p.accent_hover)
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_download())
                            .child(
                                text("Download and install")
                                    .font(type_::LABEL)
                                    .color(Color::WHITE),
                            ),
                    ),
                    UpdateState::Downloading => (
                        "Downloading the latest release...".to_string(),
                        el()
                            .key("settings-update-busy")
                            .px(10.0)
                            .py(5.0)
                            .child(text("Updating...").font(type_::LABEL).color(p.glass_muted)),
                    ),
                    UpdateState::Checking => (
                        "Checking GitHub...".to_string(),
                        el()
                            .key("settings-update-busy")
                            .px(10.0)
                            .py(5.0)
                            .child(text("Checking...").font(type_::LABEL).color(p.glass_muted)),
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
                            .fill(p.settings_btn_fill)
                            .border(0.5, p.settings_btn_border)
                            .hover_fill(p.settings_btn_hover)
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_check())
                            .child(text("Try again").font(type_::LABEL).color(p.ink)),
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
                            .fill(p.settings_btn_fill)
                            .border(0.5, p.settings_btn_border)
                            .hover_fill(p.settings_btn_hover)
                            .on_press(|s: &mut State, _tx: &mut Tx| s.begin_update_check())
                            .child(
                                text("Check for updates")
                                    .font(type_::LABEL)
                                    .color(p.ink),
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
                            .child(text("Software updates").font(type_::BODY).color(p.ink))
                            .child(text(desc).font(small()).wrap().color(p.glass_muted)),
                    )
                    .child(button)
            }],
        ))
        .child(
            text("Changes are saved automatically. No account or telemetry.")
                .font(small())
                .wrap()
                .color(p.glass_muted)
                .px(4.0),
        );

    let spaced = |label: &str| label.replace('+', " + ");
    let mut shortcut_rows: Vec<El> = vec![
        chord_row(
            &p,
            "capture-chord-row",
            "Capture selected text",
            "Global shortcut, from any app. Click, then press the new keys.",
            &spaced(&settings.capture_hotkey),
            s.recording_chord == Some(ChordTarget::Capture),
            ChordTarget::Capture,
        ),
        chord_row(
            &p,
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
        ("Jump to section 1-9", "Ctrl + 1-9"),
        ("New note", "Ctrl + N"),
        ("Move selection / toggle done", "Up / Down / Space"),
        ("Edit selected note", "E"),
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
                        .child(text(label).font(type_::BODY).color(p.ink)),
                )
                .child(glass_keycap(&p, keys, p.glass_muted)),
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
                        .color(p.ink),
                ),
            )
            .child(
                glass_button(&p, "reset-shortcuts", "Reset")
                    .on_press(|s: &mut State, _tx: &mut Tx| s.reset_chords()),
            ),
    );
    let shortcuts = col()
        .key("settings-shortcuts")
        .w_full()
        .gap(20.0)
        .child(settings_group(&p, "Keyboard shortcuts", shortcut_rows))
        .child(
            text("Double-tap Shift gestures can be enabled in General. Left captures; right toggles the notes window.")
                .font(small())
                .wrap()
                .color(p.glass_muted)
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
                p.settings_seg_active_fill
            } else {
                Color::TRANSPARENT
            })
            .border(
                0.5,
                if active {
                    p.settings_seg_active_border
                } else {
                    Color::TRANSPARENT
                },
            )
            .hover_fill(p.settings_seg_hover)
            .box_shadow(Shadow {
                y: 0.5,
                blur: 1.5,
                color: c("#000000").alpha(if active { 0.14 } else { 0.0 }),
                ..Shadow::default()
            })
            .on_press(move |s: &mut State| s.settings_tab = tab)
            .child(
                text(label)
                    .font(type_::LABEL)
                    .color(if active { p.ink } else { p.glass_muted }),
            )
    };

    let content = match s.settings_tab {
        SettingsTab::General => general,
        SettingsTab::Shortcuts => shortcuts,
    };

    let mut root = col()
        .key("settings-root")
        .w_full()
        .h_full()
        .radius(outer)
        .clip_rounded(outer)
        .gradient(p.settings_bg_top, p.settings_bg_bottom)
        .border(0.55, p.settings_border)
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
                        .color(p.glass_label),
                )
                .child(
                    text("Settings")
                        .font(tok::TextStyle::new(21.0, 600.0))
                        .color(p.ink),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("settings-caption-pill")
                        .radius(15.0)
                        .clip_rounded(15.0)
                        .fill(p.settings_caption_fill)
                        .border(0.5, p.settings_caption_border)
                        .box_shadow(Shadow {
                            y: 1.0,
                            blur: 2.0,
                            color: c("#000000").alpha(if p.is_dark { 0.25 } else { 0.08 }),
                            ..Shadow::default()
                        })
                        .child(glass_caption_button(
                            &p,
                            ChromeIcon::Minimize,
                            "Minimize",
                            |tx| tx.minimize(),
                        ))
                        .child(glass_caption_button(&p, maximized_icon, "Maximize", |tx| {
                            tx.toggle_maximized()
                        }))
                        .child(glass_caption_button(&p, ChromeIcon::Close, "Close", |tx| {
                            tx.close_window()
                        })),
                ),
        )
        .child(
            row().key("settings-tabs").w_full().px(24.0).pb(16.0).child(
                row()
                    .key("settings-tab-segments")
                    .radius(10.0)
                    .fill(p.settings_seg_fill)
                    .border(0.5, p.settings_seg_border)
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
                        .color(p.glass_muted),
                ),
        );
    }
    root
}

// ---------------------------------------------------------------------------
// Primary view
// ---------------------------------------------------------------------------

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = s.palette();
    let search_mark = if p.is_dark {
        gfx::GLASS_SEARCH_DARK
    } else {
        gfx::GLASS_SEARCH
    };
    let composer_mark = if p.is_dark {
        gfx::GLASS_COMPOSER_DARK
    } else {
        gfx::GLASS_COMPOSER
    };
    let popover_mark = if p.is_dark {
        gfx::GLASS_POPOVER_DARK
    } else {
        gfx::GLASS_POPOVER_LIGHT
    };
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
        .placeholder("Search", p.muted)
        .color(p.ink)
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|s: &mut State| &mut s.search)
        .on_input_change(|s: &mut State, _| {
            s.selected.clear();
        });

    let (search_highlight, search_outline) = glass_chrome_overlays(&p, "search", GLASS_PILL_RADIUS);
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
                .child(glass_fill(
                    &p,
                    search_mark,
                    GLASS_PILL_RADIUS,
                    p.glass_frost,
                    p.glass_veil,
                ))
                .child(
                    row()
                        .w_full()
                        .h_full()
                        .pl(10.0)
                        .pr(3.0)
                        .gap(7.0)
                        .center_y()
                        .child(chrome_icon_colored(ChromeIcon::Search, p.muted))
                        .child(search_field)
                        .child(
                            el().key("settings-button")
                                .role("button")
                                .label("Settings")
                                .size(24.0, 24.0)
                                .radius(12.0)
                                .center()
                                .hover_fill(p.hover)
                                .child(text("⚙").font(type_::BODY).color(p.muted))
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
                    .fill(p.accent)
                    .hover_fill(p.accent_hover)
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
                    .fill(p.card)
                    .px(10.0)
                    .center()
                    .child(text("Updating...").font(type_::LABEL).color(p.muted)),
            );
        }
        _ => {}
    }
    header = header.child(
        row()
            .key("caption-pill")
            .child(caption_button(
                &p,
                ChromeIcon::Minimize,
                "Minimize",
                WindowAction::Minimize,
            ))
            .child(caption_button(
                &p,
                maximized_icon,
                "Maximize",
                WindowAction::ToggleMaximize,
            ))
            .child(caption_button(
                &p,
                ChromeIcon::Close,
                "Close",
                WindowAction::Close,
            )),
    );

    let (section_highlight, section_outline) =
        glass_chrome_overlays(&p, "section-bar", GLASS_PILL_RADIUS);
    let section_row = el()
        .key("section-row-wrap")
        .w_full()
        .px(14.0)
        .pb(10.0)
        .child(
            row()
                .key("section-row")
                .w_full()
                .h(32.0)
                .radius(GLASS_PILL_RADIUS)
                .clip_rounded(GLASS_PILL_RADIUS)
                .child(glass_fill(
                    &p,
                    popover_mark,
                    GLASS_PILL_RADIUS,
                    p.glass_frost,
                    p.glass_veil,
                ))
                .child(
                    row()
                        .w_full()
                        .h_full()
                        .pl(12.0)
                        .pr(4.0)
                        .gap(8.0)
                        .center_y()
                        .child(
                            text_input(&s.section_name, type_::BODY)
                                .key("section-name")
                                .label("Section name")
                                .placeholder("New section name", p.muted)
                                .color(p.ink)
                                .single_line()
                                .grow(1.0)
                                .min_w(0.0)
                                .on_edit(|s: &mut State| &mut s.section_name)
                                .on_submit(|s: &mut State, _tx| s.add_section()),
                        )
                        .child(
                            text_button(&p, "save-section", "Add", p.ink)
                                .on_press(|s: &mut State, _tx: &mut Tx| s.add_section()),
                        ),
                )
                .child(section_highlight)
                .child(section_outline),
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
                                .color(if section_drop_highlight {
                                    p.accent
                                } else {
                                    p.muted
                                }),
                        ),
                )
                .child(
                    el().grow(1.0)
                        .h(if section_drop_highlight { 2.0 } else { 1.0 })
                        .fill(if section_drop_highlight {
                            p.accent
                        } else {
                            p.line
                        }),
                ),
        );
        if let Some(indices) = visible.get(&section.id) {
            let last_note_id = indices.last().map(|&i| s.store.data.notes[i].id);
            for &index in indices {
                let note = &s.store.data.notes[index];
                let dragging = drag.is_some_and(|d| d.id == note.id);
                let drop_bar = drag.and_then(|d| {
                    let target = d.target?;
                    if note.id == d.id {
                        return None;
                    }
                    if target.before == Some(note.id) {
                        Some(DropBar::Top)
                    } else if target.before.is_none()
                        && target.section_id == section.id
                        && last_note_id == Some(note.id)
                    {
                        Some(DropBar::Bottom)
                    } else {
                        None
                    }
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
                        drop_bar,
                        previews: &previews,
                        palette: p,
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
                .child(sketch_panel(
                    s,
                    &p,
                    cx.is_full_screen(),
                    false,
                    s.animations,
                ))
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

    let composer_open = s.composer_is_open();
    let composer_dirty =
        s.editing.is_some() || !s.pending.is_empty() || !s.composer.text.is_empty();
    let placeholder = s.draft_placeholder();
    let composer_field = auto_grow(
        text_input(&s.composer, type_::BODY)
            .key("composer")
            .label("Note or prompt")
            .placeholder(placeholder, p.muted)
            .color(p.ink)
            .w_full()
            .return_inserts_newline(true)
            .on_edit(|s: &mut State| &mut s.composer)
            .on_submit(|s: &mut State, tx: &mut Tx| s.save_note(tx))
            .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| {
                if focused {
                    s.composer_open = true;
                }
            })
            .on_input_paste(|s: &mut State, content, _tx| {
                if let Some(image) = content.image() {
                    let has_text = !content.text().is_empty();
                    if let Err(e) = s.attach_image_bytes("Pasted image.png", image.png()) {
                        s.set_status(e);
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
                        .fill(p.accent.alpha(0.14))
                        .child(text("Editing note").font(small()).color(p.accent)),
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
                    .child(chrome_icon_colored(ChromeIcon::Plus, p.muted)),
            )
            .child(el().grow(1.0).min_w(0.0).child(composer_field)),
    );
    if s.drop_hover && !s.drawing_open {
        composer_col = composer_col.child(
            el().pt(6.0)
                .child(text("Drop to attach").font(small()).color(p.accent)),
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
                .hover_fill(p.button_hover)
                .on_press(move |s: &mut State| s.remove_pending(&remove_id))
                .child(text("×").font(type_::LABEL).color(p.muted));
            let meta = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(attachment.name.clone())
                        .font(type_::LABEL)
                        .color(p.ink),
                )
                .child(
                    text(format_bytes(attachment.size))
                        .font(small())
                        .color(p.muted),
                );
            let row_el = match &preview {
                Some(preview) => row()
                    .key(format!("pending/{}", attachment.id))
                    .w_full()
                    .radius(10.0)
                    .fill(p.pending_row_fill)
                    .border(0.5, p.line)
                    .px(6.0)
                    .py(5.0)
                    .gap(8.0)
                    .center_y()
                    .child(attachment_thumb_sized(
                        preview, 52.0, 38.0, 26.0, 6.0, p.line,
                    ))
                    .child(meta)
                    .child(remove_btn),
                None => row()
                    .key(format!("pending/{}", attachment.id))
                    .w_full()
                    .radius(10.0)
                    .fill(p.pending_row_fill)
                    .border(0.5, p.line)
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .center_y()
                    .child(text("↗").font(type_::LABEL).color(p.accent))
                    .child(meta)
                    .child(remove_btn),
            };
            pending_list = pending_list.child(row_el);
        }
        composer_col = composer_col.child(pending_list);
    }
    let mut toolbar_row = row()
        .key("composer-toolbar")
        .w_full()
        .h(26.0)
        .gap(2.0)
        .center_y()
        .child(
            text_button(&p, "attach", "+ File", p.muted)
                .radius(8.0)
                .on_press(|s: &mut State, tx: &mut Tx| s.attach_files(tx)),
        )
        .child(
            text_button(&p, "sketch", "Sketch", p.muted)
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
                text_button(&p, "clear-draft", "Clear", p.muted)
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
            .fill(p.accent)
            .hover_fill(p.accent_hover)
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
                .child(el().w_full().h(1.0).fill(p.composer_divider))
                .child(toolbar_row),
        );
    if s.animations {
        toolbar_wrap = toolbar_wrap
            .opacity(if composer_open { 1.0 } else { 0.0 })
            .frame_motion(Curve::tween(0.18, Easing::EASE_OUT));
    }
    composer_col = composer_col.child(toolbar_wrap);
    let (composer_highlight, composer_outline) =
        glass_chrome_overlays(&p, "composer", GLASS_PILL_RADIUS);
    let mut composer_card = el()
        .key("composer-card")
        .w_full()
        .radius(GLASS_PILL_RADIUS)
        .clip_rounded(GLASS_PILL_RADIUS)
        .child(glass_fill(
            &p,
            composer_mark,
            GLASS_PILL_RADIUS,
            p.glass_frost,
            p.glass_veil,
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
                .border(2.0, p.accent)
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
        .border(0.5, p.window_border)
        .fill(p.bg)
        // Paste with no field focused: images load onto sketch canvas when
        // sketching, otherwise images/files attach to the draft.
        .on_paste_content(|s: &mut State, content, _tx: &mut Tx| {
            if s.drawing_open {
                if let Some(image) = content.image()
                    && let Err(e) = s.set_sketch_background_png(image.png().to_vec())
                {
                    s.set_status(e.to_string());
                }
                return;
            }
            if let Some(image) = content.image() {
                if let Err(e) = s.attach_image_bytes("Pasted image.png", image.png()) {
                    s.set_status(e);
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
        let selected_idx = if matches.is_empty() {
            0
        } else {
            s.section_switch_index.min(matches.len().min(6) - 1)
        };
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
                        .placeholder("Switch section", p.muted)
                        .color(p.ink)
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .on_edit(|s: &mut State| &mut s.section_switch_query)
                        .on_input_change(|s: &mut State, _| {
                            s.section_switch_index = 0;
                        })
                        .on_submit(|s: &mut State, _tx: &mut Tx| s.pick_selected_switch_match()),
                ),
        );
        if matches.is_empty() {
            panel = panel.child(
                el().key("section-switch-empty")
                    .px(8.0)
                    .py(6.0)
                    .child(text("No matching section").font(small()).color(p.muted)),
            );
        }
        for (idx, &id) in matches.iter().take(6).enumerate() {
            let section = s.store.data.sections.iter().find(|x| x.id == id).unwrap();
            let active = section.id == s.store.data.settings.active_section;
            let highlighted = idx == selected_idx;
            let name = section.name.clone();
            panel = panel.child(
                el().key(format!("switch-to-{id}"))
                    .role("button")
                    .label(name.clone())
                    .w_full()
                    .radius(8.0)
                    .fill(if highlighted {
                        p.active_row
                    } else if active {
                        p.accent.alpha(0.08)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover_fill(p.button_hover)
                    .px(8.0)
                    .py(6.0)
                    .on_press(move |s: &mut State, _tx: &mut Tx| s.switch_section(id))
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .center_y()
                            .child(text(name).font(type_::BODY).color(p.ink))
                            .child(el().grow(1.0))
                            .child(
                                text(if active { "Active" } else { "" })
                                    .font(small())
                                    .color(p.muted),
                            ),
                    ),
            );
        }
        let switch_top = HEADER_BAND + if s.section_open { SECTION_BAND } else { 0.0 };
        let (switch_highlight, switch_outline) = glass_chrome_overlays(&p, "section-switch", 14.0);
        let (switch_frost, switch_veil) = surface_glass(&p, GlassSurface::SectionSwitch);
        root = root.child(
            el().key("section-switch-wrap")
                .w_full()
                .px(14.0)
                .child(
                    el().w_full()
                        .radius(14.0)
                        .clip_rounded(14.0)
                        .child(glass_fill(
                            &p,
                            popover_mark,
                            14.0,
                            switch_frost,
                            switch_veil,
                        ))
                        .child(el().w_full().px(8.0).py(8.0).child(panel))
                        .child(switch_highlight)
                        .child(switch_outline),
                )
                .pin(Some(0.0), Some(switch_top), Some(0.0), None),
        );
    }
    let mut bottom_dock = col().key("bottom-dock").w_full();
    if !s.status.is_empty() {
        let (toast_highlight, toast_outline) = glass_chrome_overlays(&p, "toast", 12.0);
        let (toast_frost, toast_veil) = surface_glass(&p, GlassSurface::Toast);
        bottom_dock = bottom_dock.child(
            el().key("status-wrap").w_full().px(14.0).pb(8.0).child(
                el().w_full()
                    .radius(12.0)
                    .clip_rounded(12.0)
                    .child(glass_fill(&p, popover_mark, 12.0, toast_frost, toast_veil))
                    .child(
                        el().w_full()
                            .px(12.0)
                            .py(7.0)
                            .child(text(s.status.clone()).font(small()).color(p.ink)),
                    )
                    .child(toast_highlight)
                    .child(toast_outline),
            ),
        );
    }
    bottom_dock = bottom_dock.child(composer);
    root = root.child(bottom_dock.pin(Some(0.0), None, Some(0.0), Some(0.0)));

    if let Some(attachment) = s.lightbox.clone() {
        let preview = lightbox_preview_for(s, &attachment);
        let attachment_id = attachment.id.clone();
        let copy_id = attachment_id.clone();
        let open_id = attachment_id.clone();
        let (modal_highlight, modal_outline) = glass_chrome_overlays(&p, "lightbox-card", 14.0);
        let (modal_frost, modal_veil) = surface_glass(&p, GlassSurface::Lightbox);
        let modal_body = col()
            .w_full()
            .gap(10.0)
            .px(12.0)
            .py(12.0)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        el().grow(1.0).min_w(0.0).clip_soft(0.0).child(
                            text(attachment.name.clone())
                                .font(type_::LABEL)
                                .color(p.ink),
                        ),
                    )
                    .child(
                        text_button(&p, "lightbox-close", "×", p.muted)
                            .on_press(|s: &mut State| s.lightbox = None),
                    ),
            )
            .child(match preview {
                Some(prev) => el()
                    .w_full()
                    .h(260.0)
                    .radius(8.0)
                    .clip_rounded(8.0)
                    .fill(p.sketch_canvas_bg)
                    .border(1.0, p.line)
                    .child(
                        el().w_full()
                            .h_full()
                            .pixels_fit(&prev.pixels, SurfaceFit::Fit),
                    ),
                None => el()
                    .w_full()
                    .h(180.0)
                    .center()
                    .child(text("Preview unavailable").font(small()).color(p.muted)),
            })
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text_button(&p, "lightbox-copy", "Copy image", p.ink).on_press(
                            move |s: &mut State, tx: &mut Tx| {
                                let Some(cache) = s.cache.as_ref() else {
                                    s.set_status("Image clipboard is available on Windows.");
                                    return;
                                };
                                let Ok(path) = s.store.attachment_path(&copy_id) else {
                                    s.set_status("Image file not found.");
                                    return;
                                };
                                match decode_bounded_image(&path) {
                                    Some(img) => {
                                        let rgba = img.to_rgba8();
                                        let (w, h) = rgba.dimensions();
                                        let cached = cache.rgba(w, h, rgba.into_raw());
                                        tx.copy_image(&cached);
                                        s.set_status("Image copied.");
                                    }
                                    None => s.set_status("Could not decode image."),
                                }
                            },
                        ),
                    )
                    .child(el().grow(1.0))
                    .child(
                        text_button(&p, "lightbox-open", "Open externally", p.accent).on_press(
                            move |s: &mut State, tx: &mut Tx| {
                                if let Ok(path) = s.store.attachment_path(&open_id)
                                    && let Err(e) = tx.open_path(path)
                                {
                                    s.set_status(e.to_string());
                                }
                            },
                        ),
                    ),
            );
        let overlay = el()
            .key("lightbox-backdrop")
            .w_full()
            .h_full()
            .fill(Color::BLACK.alpha(0.45))
            .center()
            .px(20.0)
            .py(20.0)
            .on_press(|s: &mut State| s.lightbox = None)
            .child(
                el().key("lightbox-card")
                    .w_full()
                    .max_w(680.0)
                    .radius(14.0)
                    .clip_rounded(14.0)
                    .child(glass_fill(&p, popover_mark, 14.0, modal_frost, modal_veil))
                    .child(modal_body)
                    .child(modal_highlight)
                    .child(modal_outline)
                    .on_press(|_s: &mut State| {}),
            );
        root = root.child(overlay.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)));
    }
    root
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
            .expect("honcha: instance lock file");
        if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
            MessageDialog::error("Honcha is already running")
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
                    width: 0.0,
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
            ("dark-mode", |s: &mut State| {
                s.theme_choice = ThemeChoice::Dark;
                let _ = s.store.add(
                    "# Dark theme preview\n\nSome **bold**, `inline_code()`, and [a link](https://opencode.ai).\n\n- Crisp contrast on `#1e2328` cards\n- Liquid glass pills stay subtle".into(),
                    String::new(),
                    vec![],
                );
                let _ = s.store.add(
                    "Review keyboard triage: `Down`/`Up`, `Space`, `E`, `Ctrl+1..9`.".into(),
                    String::new(),
                    vec![],
                );
            }),
            ("dark-sketch", |s: &mut State| {
                s.theme_choice = ThemeChoice::Dark;
                s.drawing_open = true;
                s.sketch.strokes.push(Stroke::with_width(
                    Tool::Pen,
                    vec![(0.10, 0.60), (0.35, 0.28), (0.60, 0.56), (0.88, 0.34)],
                    0x262b2e,
                    STROKE_WIDTH_M,
                ));
                s.sketch.strokes.push(Stroke::with_width(
                    Tool::Box,
                    vec![(0.60, 0.16), (0.84, 0.70)],
                    0x007aff,
                    STROKE_WIDTH_S,
                ));
                s.sketch.strokes.push(Stroke::with_width(
                    Tool::Arrow,
                    vec![(0.42, 0.82), (0.82, 0.58)],
                    0xc05555,
                    STROKE_WIDTH_L,
                ));
                s.sketch.strokes.push(Stroke {
                    points: vec![(0.12, 0.12)],
                    color: 0x262b2e,
                    tool: Tool::Text,
                    text: "Callout".into(),
                    font_size: DEFAULT_TEXT_SIZE,
                    width: 0.0,
                });
            }),
        ],
        ..AppSpec::new("Honcha", (360.0, 640.0), init, view)
    };
    let sec_spec =
        SharedWindowSpec::new("settings", "Honcha Settings", (480.0, 620.0), settings_view)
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
        "Honcha Sketch",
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
    let tuner_spec = SharedWindowSpec::new(
        "glass-tuner",
        "Honcha Glass Tuner",
        (430.0, 760.0),
        tuner_view,
    )
    .min_size((380.0, 520.0))
    .titlebar(Titlebar::new(66.0).controls(false))
    .options(
        WindowOptions::default()
            .transparent(true)
            .visible(false)
            .min_size((380.0, 520.0)),
    )
    .keep_running()
    .on_key_capture(tuner_key_capture);
    let mut app = App::new(spec);
    let settings_handle = app.shared_window(sec_spec);
    let sketch_handle = app.shared_window(sketch_spec);
    let tuner_handle = app.shared_window(tuner_spec);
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
                    eprintln!("honcha: bound HWND {hwnd:#x}");
                    true
                } else {
                    false
                }
            });
            if bound != Ok(true) {
                eprintln!("honcha: no Win32 handle available (headless or non-Windows)");
            }
        })
        .on_ready(move |_| {
            ready_handle.update(|s: &mut State, _tx: &mut Tx| {
                if s.glass_tuner.is_some()
                    && !headless()
                    && let Some(handle) = &s.tuner_window
                {
                    handle.open();
                }
                s.begin_update_check();
            });
        })
        .init(move || {
            let mut s = init();
            s.settings_window = Some(settings_handle.clone());
            s.sketch_window = Some(sketch_handle.clone());
            s.tuner_window = Some(tuner_handle.clone());
            if !headless() {
                let wake_handle = app_handle.clone();
                Native::set_waker(move || wake_handle.wake());
            }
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
        std::env::temp_dir().join(format!("honcha-rune-test-{}-{n}", std::process::id()))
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
            tuner_window: None,
            sketch_window_open: false,
            theme_choice: ThemeChoice::System,
            system_dark: false,
            tuner_mode_dark: false,
            last_reload_check: Instant::now(),
            last_theme_check: Instant::now(),
            glass_tuner: None,
            selected: HashSet::new(),
            collapsed: HashSet::new(),
            status: String::new(),
            status_expires: None,
            search: TextEdit::default(),
            composer: TextEdit::default(),
            section_name: TextEdit::default(),
            composer_open: false,
            section_open: false,
            section_switch_open: false,
            section_switch_query: TextEdit::default(),
            section_switch_index: 0,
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
            lightbox: None,
            lightbox_preview: std::cell::RefCell::new(None),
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
        s.pick_selected_switch_match();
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
    #[ignore = "downloads the real setup asset from GitHub; run with --ignored"]
    fn live_download_streams_past_body_limit() {
        let url = "https://github.com/mahammadismayilov/honcha/releases/download/v0.5.0/Honcha-Setup-0.5.0.exe";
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
            width: 0.0,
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
            width: 0.0,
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
            width: 0.0,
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

    #[test]
    fn theme_choice_resolves_light_and_dark_palettes() {
        assert!(!theme::is_dark(ThemeChoice::System, false));
        assert!(theme::is_dark(ThemeChoice::System, true));
        assert!(!theme::is_dark(ThemeChoice::Light, true));
        assert!(theme::is_dark(ThemeChoice::Dark, false));

        let light = Palette::for_theme(ThemeChoice::Light, false);
        let dark = Palette::for_theme(ThemeChoice::Dark, false);
        assert!(!light.is_dark);
        assert!(dark.is_dark);
        assert_ne!(light.bg, dark.bg);
        assert_ne!(light.card, dark.card);
        assert_ne!(light.ink, dark.ink);
    }

    #[test]
    fn glass_tuning_overrides_palette_tokens() {
        let mut tuning = GlassTuning::default();

        // Default tuning reproduces the shipped glass tokens in both modes.
        let baseline_dark = Palette::dark();
        let mut tuned_dark = baseline_dark;
        apply_glass_tuning(&mut tuned_dark, &tuning);
        assert_eq!(tuned_dark.glass_veil, baseline_dark.glass_veil);
        assert_eq!(tuned_dark.glass_frost, baseline_dark.glass_frost);
        assert_eq!(
            tuned_dark.glass_outline.hex(),
            baseline_dark.glass_outline.hex()
        );
        assert_eq!(
            tuned_dark.glass_highlight.hex(),
            baseline_dark.glass_highlight.hex()
        );
        let baseline_light = Palette::light();
        let mut tuned_light = baseline_light;
        apply_glass_tuning(&mut tuned_light, &tuning);
        assert_eq!(tuned_light.glass_veil, baseline_light.glass_veil);
        assert_eq!(tuned_light.glass_frost, baseline_light.glass_frost);
        assert_eq!(
            tuned_light.glass_outline.hex(),
            baseline_light.glass_outline.hex()
        );
        assert_eq!(
            tuned_light.glass_highlight.hex(),
            baseline_light.glass_highlight.hex()
        );

        tuning.dark.veil = 0.71;
        tuning.dark.frost = 0.33;
        tuning.dark.outline = "#ff0000".into();
        tuning.dark.outline_alpha = 0.5;
        tuning.dark.highlight = "#00ff00".into();
        tuning.dark.highlight_alpha = 0.25;
        let mut p = Palette::dark();
        apply_glass_tuning(&mut p, &tuning);
        assert_eq!(p.glass_veil, 0.71);
        assert_eq!(p.glass_frost, 0.33);
        assert_eq!(p.glass_outline.hex(), "#ff000080");
        assert_eq!(p.glass_highlight.hex(), "#00ff0040");
        // Light tokens stay at the defaults.
        assert_eq!(p.glass_veil, 0.71);
        let mut light = Palette::light();
        apply_glass_tuning(&mut light, &tuning);
        assert_eq!(light.glass_veil, 0.72);
        assert_eq!(light.glass_frost, 0.02);
    }

    #[test]
    fn theme_mode_persists_and_reloads_from_external_store() {
        let mut s = test_state();
        let initial_id = s.store.data.notes[0].id;
        s.selected.insert(initial_id);

        // Simulate CLI/MCP modifying the same data dir externally.
        let mut external = Store::open(s.store.directory.clone()).unwrap();
        external
            .change(|d| {
                d.settings.theme = ThemeChoice::Dark;
                Ok(())
            })
            .unwrap();
        let added = external
            .add("Added via MCP".into(), "MCP".into(), vec![])
            .unwrap();
        external.delete_note(initial_id).unwrap();

        assert!(
            s.reload_if_changed(),
            "external write should trigger reload"
        );
        assert_eq!(s.theme_choice, ThemeChoice::Dark);
        assert!(s.store.data.notes.iter().any(|n| n.id == added));
        assert!(
            !s.selected.contains(&initial_id),
            "deleted note id should be pruned from selection"
        );
        // Second check without new writes is a fast no-op.
        assert!(!s.reload_if_changed());
    }

    #[test]
    fn encode_snip_png_loads_onto_sketch_background() {
        let snip = SnipImage {
            width: 8,
            height: 6,
            rgba: [40, 180, 90, 255].repeat(8 * 6),
        };
        let png = encode_snip_png(&snip).unwrap();
        let mut s = test_state();
        s.sketch_window_open = true;
        s.set_sketch_background_png(png).unwrap();
        assert!(
            !s.drawing_open,
            "detached sketch window should not open duplicate inline panel"
        );
        assert!(s.sketch.has_background());
        let out = s.sketch.raster();
        assert_eq!(out.dimensions(), (960, 640));
        let center = out.get_pixel(480, 320).0;
        assert!(
            center[1] > 150 && center[0] < 80,
            "expected green snipped background at center, got {center:?}"
        );
        // Verify background pan/zoom rect matches world corners (0,0) and (1,1).
        let pan = (0.25, -0.1);
        let zoom = 2.0;
        let view = (400.0, 300.0);
        let (bx, by, bw, bh) = sketch_bg_rect(pan, zoom, view);
        let to_canvas = |pt: (f32, f32)| {
            (
                (pt.0 - pan.0) * zoom * view.0,
                (pt.1 - pan.1) * zoom * view.1,
            )
        };
        assert_eq!((bx, by), to_canvas((0.0, 0.0)));
        assert_eq!((bx + bw, by + bh), to_canvas((1.0, 1.0)));
    }

    #[test]
    fn section_switch_index_navigates_and_resets() {
        let mut s = test_state();
        s.store.section("Archive".into()).unwrap();
        s.store.section("Later".into()).unwrap();
        s.open_section_switcher();
        assert_eq!(s.section_switch_index, 0);
        s.step_section_switch(1);
        assert_eq!(s.section_switch_index, 1);
        s.step_section_switch(1);
        assert_eq!(s.section_switch_index, 2);
        // Wraps cleanly around.
        s.step_section_switch(1);
        assert_eq!(s.section_switch_index, 0);
        s.step_section_switch(-1);
        assert_eq!(s.section_switch_index, 2);
        // Picking selects the highlighted match.
        let expected = s.store.data.sections[2].id;
        s.pick_selected_switch_match();
        assert_eq!(s.store.data.settings.active_section, expected);
        assert_eq!(s.section_switch_index, 0);
        assert!(!s.section_switch_open);
    }

    #[test]
    fn sketch_width_compat_and_background_compositing() {
        let legacy: Stroke =
            serde_json::from_str(r#"{"points":[[0.1,0.1],[0.9,0.1]],"color":123,"tool":"Line"}"#)
                .unwrap();
        assert_eq!(legacy.width, 0.0);
        assert_eq!(legacy.effective_width(), 7.0);

        let mut thin = Sketch::default();
        thin.strokes.push(Stroke::with_width(
            Tool::Line,
            vec![(0.1, 0.5), (0.9, 0.5)],
            0x000000,
            STROKE_WIDTH_S,
        ));
        let mut thick = Sketch::default();
        thick.strokes.push(Stroke::with_width(
            Tool::Line,
            vec![(0.1, 0.5), (0.9, 0.5)],
            0x000000,
            STROKE_WIDTH_L,
        ));
        let count_dark = |img: &image::RgbaImage| img.pixels().filter(|p| p.0[0] < 100).count();
        assert!(count_dark(&thick.raster()) > count_dark(&thin.raster()));

        // Background PNG compositing preserves background color and overlays strokes.
        let mut bg_png = Vec::new();
        image::RgbaImage::from_pixel(320, 200, image::Rgba([20, 120, 220, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bg_png),
                image::ImageFormat::Png,
            )
            .unwrap();
        let mut s = test_state();
        s.set_sketch_background_png(bg_png).unwrap();
        assert!(s.drawing_open);
        assert!(s.sketch.has_background());
        s.sketch.strokes.push(Stroke::with_width(
            Tool::Line,
            vec![(0.1, 0.5), (0.9, 0.5)],
            0xff0000,
            STROKE_WIDTH_L,
        ));
        let out = s.sketch.raster();
        assert_eq!(out.dimensions(), (960, 640));
        // Background blue remains away from the red stroke.
        let bg_px = out.get_pixel(480, 160).0;
        assert!(
            bg_px[2] > 180 && bg_px[0] < 60,
            "expected blue bg, got {bg_px:?}"
        );
        // Red stroke sits on top of background.
        let fg_px = out.get_pixel(480, 320).0;
        assert!(
            fg_px[0] > 200 && fg_px[2] < 60,
            "expected red stroke, got {fg_px:?}"
        );
    }

    #[test]
    fn keyboard_triage_section_jump_and_lightbox_escape_priority() {
        let mut s = test_state();
        s.show_done = true;
        s.store.section("Later".into()).unwrap();
        let sec2 = s.store.data.sections[1].id;
        let n1 = s.store.data.notes[0].id;
        let n2 = s.store.data.notes[1].id;
        let n3 = s
            .store
            .add("Third note in Later".into(), String::new(), vec![])
            .unwrap();

        // Down from none selects first; steps cleanly across sections.
        assert!(s.step_selection(1));
        assert!(s.selected.contains(&n1));
        assert!(s.step_selection(1));
        assert!(s.selected.contains(&n2));
        assert!(s.step_selection(1));
        assert!(s.selected.contains(&n3));
        // Up returns to previous note.
        assert!(s.step_selection(-1));
        assert!(s.selected.contains(&n2));

        // Ctrl+1..9 section jump helper.
        assert!(s.jump_to_section_index(2));
        assert_eq!(s.store.data.settings.active_section, sec2);
        assert!(!s.jump_to_section_index(9));

        // Lightbox has highest priority in escape_ladder.
        s.section_switch_open = true;
        s.drawing_open = true;
        s.lightbox = Some(Attachment {
            id: "fake.png".into(),
            name: "fake.png".into(),
            size: 10,
        });
        assert!(s.escape_ladder());
        assert!(s.lightbox.is_none());
        assert!(s.section_switch_open, "escape should close lightbox first");
    }
}
