# WP3: Sketch text, line, arrow, and eraser

Baseline files: `apps/opencopper/src/main.rs`, `apps/opencopper/Cargo.toml`, `Cargo.lock`, `README.md`.
Dependency change allowed: add direct `ab_glyph = "0.2.32"` to `apps/opencopper/Cargo.toml` (already present in `Cargo.lock` as a transitive dependency; verify same version, run `cargo check --workspace` to update the lock entry for the app crate, then ensure `--locked` builds pass). Do not add a network service or shell-out.

## Goal

Extend the sketch pad from Pen/Box/Circle/color/undo to also support:

- **Line** tool: straight line from press point to release point.
- **Arrow** tool: straight line with arrowhead at the end.
- **Text** tool: click a point on the canvas, type a label, commit it as a vector text stroke that renders on canvas and in exported PNG/copy image.
- **Eraser** tool: drag to erase whole vector strokes it touches (and text labels), undoable with the existing Undo button.

Keep the existing draft persistence (`sketch-draft.json`), pan/zoom/wheel/pinch controls, detachable sketch window/fullscreen, colors, undo, Attach sketch, Copy image, and back-compatible loading of old drafts.

## Current implementation

- `Tool { Pen, Box, Ellipse }` and `Stroke { points: Vec<(f32,f32)>, color: u32, tool: Tool }` in `apps/opencopper/src/main.rs:153-170`.
- `Sketch` holds `strokes`, `tool`, `color`, view `pan`/`zoom`, and ephemeral `pan_start`, `view_size`, `active`; persisted JSON via `serde`.
- `path_points(&Stroke) -> Vec<(f32,f32)>` (lines 318-342) produces normalized coordinates (0..1 = 960x640 export frame): Pen returns its points, Box returns 5 corners, Ellipse returns 64 sampled points.
- `Sketch::raster()` (lines 237-278) paints a white 960x640 `image::RgbaImage` by drawing 5px-radius dots along path segments. `Sketch::png()`/`rgba()` export it. `Sketch::shape()` (lines 280-306) builds a Rune `Shape` stroke for canvas display (`shape.stroke(scaled, 7.0, color)`, `.view_box(960, 640)`).
- Canvas input is `.on_drag` on `canvas(s.sketch.shape())` (main.rs:1752-1818): secondary button pans; primary maps pointer to normalized world coords `(pan + d.x / d.w / zoom)` clamped `-2.0..3.0`, and calls `s.sketch.down/moved`, persisting on `Up`. `down` pushes a `Stroke` and sets `active`; `moved` appends points.
- Tool row and colors in `sketch_panel` (main.rs:1719-1914): `sketch-tools` row with `tool-pen`, `tool-box`, `tool-ellipse`, `tool-undo`, `tool-reset-view`; colors row; canvas; footer with `copy-sketch`, `attach-sketch`. There is also a detached sketch window (`sketch_window_view`) and a playground scene `"sketch-open"` that pushes strokes (main.rs ~3320).
- App has `#![forbid(unsafe_code)]`.

## Data model and rendering design

### Tools and Stroke fields

- Extend `Tool`:

```rust
enum Tool {
    Pen,
    Box,
    Ellipse,
    Line,
    Arrow,
    Text,
    Eraser,
}
```

- Extend `Stroke` with back-compatible defaults:

```rust
struct Stroke {
    points: Vec<(f32, f32)>,
    color: u32,
    tool: Tool,
    #[serde(default)]
    text: String,      // non-empty only for Tool::Text
    #[serde(default)]
    font_size: f32,    // normalized world height for Text; 0.0 -> default 0.055
}
```

- Every place constructing `Stroke` in tests/scenes must set/derive defaults (for example `#[serde(default)]` on fields and an explicit constructor helper `Stroke::new(tool, points, color)` or `..Default` pattern; derive Default if useful). Keep old `sketch-draft.json` loading (serde defaults).
- `Sketch` gains ephemeral fields (not persisted, `#[serde(skip)]`, included in `Default::default()`):

```rust
#[serde(skip)]
text_edit: TextEdit,          // current in-progress label (single line)
#[serde(skip)]
text_anchor: Option<(f32, f32)>, // world coords while editing
```

- Constant for export frame: `const SKETCH_W: f32 = 960.0; const SKETCH_H: f32 = 640.0;` (or keep literals consistent with existing code).

### Geometry and rendering helpers

Replace single-path assumptions with shared segment logic so display and raster never drift:

```rust
/// Polyline segments in normalized world coordinates for a stroke.
/// Pen -> [points]; Box -> closed box; Ellipse -> closed 64-point ellipse;
/// Line -> [a, b]; Arrow -> shaft [a,b] + two arrowhead wing segments.
/// Text -> empty (rendered separately).
fn stroke_segments(stroke: &Stroke) -> Vec<Vec<(f32, f32)>>
```

- Line: `vec![vec![a, b]]`.
- Arrow: compute arrowhead in pixel space `(x * SKETCH_W, y * SKETCH_H)` so head shape is not skewed by aspect ratio; shaft `[a, b]`; head length about 18px, half-angle about 30 degrees; wing points computed from `b` toward `a`; return `[shaft, [wing1, b, wing2]]` as separate polylines (so raster does not draw a connecting line from wing2 to shaft). Handle zero-length arrow safely (no NaN; fall back to line or tiny segment).
- Text: empty segments; optionally expose `fn text_bounds(stroke) -> (x0,y0,x1,y1)` in pixel space for eraser hit-testing; font pixel size = `(font_size.max(0.02) * SKETCH_H).max(12.0)`, width estimate `chars * font_px * 0.58` (or measured if font available); height `font_px * 1.25`.

Eraser as an operation stroke:

- `Tool::Eraser` is stored like Pen strokes (points sampled during drag, wider hit radius). It is not drawn. Instead define a shared helper:

```rust
/// Return indices (or references) of strokes visible after applying eraser strokes in order.
/// An eraser removes earlier non-eraser strokes it hits; strokes drawn after the eraser
/// are unaffected; nested erasers compose; undo simply pops the last stroke.
fn effective_stroke_indices(strokes: &[Stroke]) -> Vec<usize>
```

- Hit test in pixel space (`x * 960`, `y * 640`) for correct circular distances: eraser radius about 14px; a stroke is hit if any eraser sample point is within radius of any of its polyline segments (point-to-segment distance) or inside its text bounding box. `Pen`/`Line`/`Arrow`/`Box`/`Ellipse` use the polyline segments from `stroke_segments`. Text uses approximate bounds; acceptable for stroke-level erasing.
- `Sketch::shape()` and `Sketch::raster()` iterate `effective_stroke_indices(&self.strokes)` (draw only non-eraser visible strokes). Because erasers stay in `strokes`, Undo pops the eraser and restores erased content automatically; persistence keeps them.
- While dragging an eraser, preview works because the active eraser stroke is already in `strokes`; moving appends points and updates `effective_stroke_indices`.

### Text display on canvas

- Primary approach: the canvas element in `sketch_panel` is wrapped so text strokes render as real Rune `text(...)` children overlaying the canvas at matching positions, and the in-progress text is an inline `text_input` at the anchor:
  - Determine the exact mapping between normalized world coords and canvas element points. Existing canvas uses `Shape::view_box(960, 640)` into the laid-out canvas rect; verify whether Rune's view_box maps with Fit/contain or stretches to the element. Use the same transform for overlay text so labels line up at default zoom/pan and under pan/zoom. If Shape view_box behavior is hard to match, the fallback is to display text via Rune `Shape` if a text/vector API exists; check Rune source before committing to overlay math.
  - Compute screen position from world `(wx, wy)`: offset by `pan`, multiply by `zoom`, scale by `(view_w / 960.0, view_h / 640.0)` or whatever mapping Rune view_box uses. Verify with a rendered snapshot at default view and after pan/zoom if feasible.
  - For each effective Text stroke, render `text(stroke.text.clone())` positioned around the anchor, colored by `stroke.color`, font size matching `font_size * canvas_scale` (clamp reasonable), no wrapping or width close to canvas. Keep text non-interactive (`inert`) so canvas drag still works.
  - While `text_anchor` is `Some` and `tool == Text`: render a `text_input(&s.sketch.text_edit, type_::HEAD?)` keyed `sketch-text-input` at the anchor, `.single_line()`, `.placeholder("Text", c(MUTED))`, `.on_edit(|s: &mut State| &mut s.sketch.text_edit)`, `.on_submit(|s: &mut State, _tx| s.commit_sketch_text())`, colored with current sketch color; focus it when anchor is placed via `tx.focus("sketch-text-input", false)`. Verify focus/positioning/pan-zoom behavior in a headless snapshot. If absolute positioning inside the canvas wrapper is unreliable with scrolling/layout, fallback to a compact text input row directly above the canvas while the Text tool is active; this is acceptable if the anchor point is still marked on canvas and the committed label appears at the clicked point, but prefer inline.
- Text input flow:
  - `Sketch::place_text(&mut self, p: (f32,f32))`: if an existing pending anchor has non-empty text, commit it first (or call `State::commit_sketch_text` before placing); set `text_anchor = Some(p)`, reset `text_edit` to empty, set `tool = Tool::Text`.
  - `commit_sketch_text(&mut self)`: trim text; if non-empty and anchor Some, push `Stroke { points: vec![anchor], color, tool: Tool::Text, text, font_size: DEFAULT_TEXT_SIZE }`; clear text_edit/anchor; `persist_sketch()`. If empty, just clear anchor.
  - `cancel_sketch_text(&mut self)`: clear edit/anchor.
  - Text tool interactions: canvas primary press on Phase::Down commits any pending label and places a new anchor at clicked world point; Phase::Move/Up do not draw. Switching tool away from Text via `tool_button` commits pending text first. `attach_sketch`, `copy_sketch_image`, `open_sketch_window`, closing sketch (`drawing_open = false` handlers/popout) must call commit first so typed text is not lost. Escape while editing cancels if easy; at minimum `on_submit` (Enter) and clicking elsewhere commit; report exact behavior. `.single_line()` prevents newlines; keep labels single-line.
- PNG export text rasterization:
  - Add `ab_glyph = "0.2.32"` to `apps/opencopper/Cargo.toml` (already in `Cargo.lock`; verify version with `cargo check --workspace`). Load a system font lazily/once per export: try `C:\Windows\Fonts\segoeui.ttf`, then `C:\Windows\Fonts\arial.ttf` (or generic fallback if missing). Use `ab_glyph::{FontVec, Font, ScaleFont, PxScale, point}`.
  - For each effective Text stroke, scale font to pixel size `font_px = font_size * 640.0` (default font_size 0.055 -> ~35px, a readable label on 960x640), baseline at anchor pixel `(wx * 960, wy * 640 + ascent)`, rasterize each glyph and alpha-blend `stroke.color` into the RGBA image over white/previous strokes; support ASCII and common Unicode present in the font; if a glyph is missing (`glyph_id == 0`) still advance or fall back; never panic on missing font file (if font cannot load, skip text in raster and return? Better: ensure export includes text in normal Windows environment; test with the system font and report). Note the existing raster uses straight RGBA white background; draw text in `effective_stroke_indices` order so erasers/text layering is respected.
  - Clamp decoded text size/width? Labels are single-line; cap input length (e.g., 200 chars) or clip to export frame naturally by pixel bounds check. Avoid out-of-bounds writes; guard negative/outside pixels.
- Canvas pointer mapping: keep existing clamp/persist logic. For Text tool, on Phase::Down compute point from `d.x/d.y` like current code and call a State method (needs `tx` to focus) instead of `sketch.down`. For Eraser/Line/Arrow, use existing down/moved/Up flow; `moved` appends points, which is fine for eraser and line/arrow (first/last used). On Phase::Up for Text do nothing. On pointer Down with Text, ensure `text_edit` has focus.
- Tool UI layout:
  - Add buttons `tool-line` "Line", `tool-arrow` "Arrow", `tool-text` "Text", `tool-eraser` "Eraser" alongside existing `tool-pen`, `tool-box`, `tool-ellipse`; keep `tool-undo` and `tool-reset-view`.
  - Main window is 360pt wide; the sketch panel inner width is roughly 332pt. Nine text buttons on one row will overflow. Reorganize into compact rows that fit at 360x640 and 720x560: for example row 1 (`sketch-tools`) with Pen, Line, Arrow, Box, Circle, Text, Eraser using compact buttons, and row 2 (`sketch-actions`) with color swatches plus Undo and Reset view, or two rows of tools + actions. Keep keys and active tool fill (`#dce1e5` like existing). Verify with headless snapshots at main window panel and detached sketch window; no clipped buttons.
  - For Eraser, color swatches are ignored; keep swatches visible/enabled (changing color affects next non-eraser stroke).
- Playground/demo scene: extend `"sketch-open"` scene with representative Line, Arrow, Text, Eraser strokes (or create a scene) for a visual snapshot; ensure old `Sketch` literals in tests/scenes compile.

## Tests and verification

Unit tests in `apps/opencopper/src/main.rs` `#[cfg(test)] mod tests`:

1. `sketch_line_and_arrow_segments_render`: build Sketch with Line + Arrow (and Pen), assert `stroke_segments` yields expected shapes (arrow has 3 polylines), raster has non-white pixels along shaft and arrowhead area; no NaN on zero-length arrow.
2. `sketch_text_rasterizes_into_png`: add a Text stroke ("Hi" or "OpenCopper") and assert `png()` decodes, contains colored pixels inside the expected label bounds, and does not panic; test with color 0xad653f. If system font missing in some environment, skip only the pixel assertion with a clear message; Windows CI has Segoe UI/Arial.
3. `sketch_eraser_removes_only_prior_strokes_and_undo_restores`: strokes A, B, eraser touching A, then stroke C after eraser; assert effective indices exclude A, include B and C; popping eraser (Undo) restores A; eraser touching Text removes text; raster pixel at erased location becomes white while later stroke remains visible.
4. `sketch_draft_json_backwards_compatible`: deserialize old JSON (Pen/Box/Ellipse without new fields) into Sketch; tool/points preserved, new fields default; new Line/Arrow/Text/Eraser serialize and reload.
5. Existing `sketch_draft_persists_as_vector_json` and `sketch_png_contains_the_drawing` continue passing (update struct literals if needed).

Headless visual checks:

- Use a scratch data dir; snapshot main sketch panel (`--snap` with scene or script that opens sketch and adds tools) and detached sketch window if feasible via `--window sketch`/`--script`.
- Verify new tool row(s) fit at 360x640; render a sketch containing Pen, Line, Arrow, Box, Circle, Text, Eraser result; inspect the PNG itself; optionally run Attach sketch path in a script? At minimum verify exported PNG from unit test visually or by pixel assertions.
- Test UI flow in script if keys/taps can drive canvas coords (`drag`/`click` at x,y): draw line/arrow, place text + type + Enter, erase; snapshot; confirm no crash and text appears. Report which parts were scripted vs unit-tested.

## Acceptance criteria

- Line, Arrow, Text, Eraser buttons exist, show active state, and fit the sketch layout at 360x640 and 720x560.
- Line/Arrow/Box/Circle/Pen render on canvas and in exported PNG; Arrow has a real arrowhead; zero-length gestures do not produce NaN/panic.
- Text placed with a click renders on canvas at the clicked position and in PNG/copy-image export; Enter or clicking elsewhere commits; typed text is not lost when switching tools/attaching/copying/closing; empty text is discarded.
- Eraser removes only strokes/text it touches that were drawn before it; Undo restores erased content; strokes drawn after the eraser survive.
- Old `sketch-draft.json` still loads; new tools persist and survive restart.
- Pan, wheel pan, pinch/Ctrl-wheel zoom, Reset view, fullscreen/popout, Attach sketch, Copy image still work.
- All checks pass; README Why bullets mention sketch text, arrows/lines, and eraser.
