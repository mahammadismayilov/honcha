# Ember review of competitor-gap plans

Date: 2026-12-25
Baseline: `main` at `3444c01` (includes the plan set at `0036891` ancestors)
Reviewer: Muse Ember 1.1 Free, isolated worktree
Method: read all four plan files, `src/model.rs`, `apps/opencopper/src/main.rs`,
`apps/opencopper/Cargo.toml`, `Cargo.lock`, and the pinned Rune sources at
rev `e681c9bdcabc960e3ccd29338b5afae8958d259e` under the cargo git checkout.

## Verdict

The plans are implementable as written with the corrections below. No plan
needs to be cut. Order WP1, then WP2, then WP3 stands: WP1 and WP2 both touch
`src/model.rs` and the notes/composer render code, WP3 is mostly self-contained
in the sketch panel.

## Confirmed APIs

- `El::on_layout_tx(|s, [x, y, w, h], tx|)` and `Tx::live_only()` exist
  (`crates/rune/src/el/layout_watch.rs`, `crates/rune/src/el/tx.rs`). Layout
  rects are window points after scrolling, reported after first layout and
  again when the rect moves or resizes by more than half a point. Inside a
  scroll viewport that means reports during scrolling; `live_only()` keeps
  them off the render path. WP1 layout registration works as planned.
- `El::on_drag(|s, d: &mut Drag, tx|)` exists (`crates/rune/src/el/handlers.rs`).
  `Drag` fields confirmed: `phase` (`Phase::Down/Move/Up`), `x`, `y`, `w`, `h`
  (element-local points after scrolling), `start_x`, `start_y`, `dx`, `dy`
  (pointer travel in window points since press), plus `data`, `clicks`.
- `El::on_press` after a drag: Rune suppresses `on_press` once a press travels
  past the click slop (default 4 points per axis; see `El::click_slop` docs in
  `handlers.rs`). Within slop, `on_press` runs alongside `on_drag`. So WP1 does
  not need the planned `suppress_note_click` field: a real drag (past 6 points)
  will not fire the card press, and a short press still selects. I will rely on
  Rune behavior and verify with a scripted click after a drag rather than add
  dead state.
- `Drag::cancelled()` exists and Rune docs require checking it on `Phase::Up`
  before committing. WP1 as written omits this; implementation will skip the
  move when `d.cancelled()` is true. This is a correction to step "On Up".
- Drop APIs confirmed in `crates/rune/src/el/drop.rs`:
  `on_drop_files(|s, files: &[PathBuf], tx|)`,
  `accepts_files(|path: &Path| -> bool)`, `on_drop_hover(|s, over: bool, tx|)`.
  Drop targets do not take pointer events, so root handlers will not block
  note clicks. WP2 plan is accurate.
- Paste APIs confirmed:
  - `text_input(...).on_input_paste(|s, content: &ClipboardContent, tx| -> bool)`
    in `crates/rune/src/el/input.rs`. Returning `true` consumes, `false`
    declines to the default editor paste.
  - `El::on_paste_content(|s, content, tx|)` in `crates/rune/src/el/handlers/text.rs`.
  - `ClipboardContent::text() -> &str`, `content.image() -> Option<&ClipboardImage>`,
    `content.files() -> &[PathBuf]`, `ClipboardImage::png() -> &[u8]`,
    `ClipboardImage::size() -> (u32, u32)` in
    `crates/rune-transfer/src/clipboard/content.rs`, re-exported by `rune`.
- `El::pixels_fit(&pixels, SurfaceFit::Fit)` confirmed in
  `crates/rune/src/el/visuals/image.rs`. `SurfaceFit` is re-exported by `rune`.
- `ImageCache::rgba(w, h, bytes)` exists but returns a `rune::Image`, not a
  `Pixels` (see correction below).
- `El::drag_out(|s: &S| -> Option<DragItem>)` and `DragItem::new().file(&path)`
  confirmed in `crates/rune/src/el/handlers.rs` docs. A press released before
  the drag threshold still runs `on_press`, so pairing `drag_out` with the
  existing click-to-open chip is safe in principle.
- Headless script events confirmed in `crates/rune/src/tooling/script.rs`:
  `drag` (with `key`/`to` or `dx`/`dy`), `drag_files` / `drop_files` with
  `paths` plus `at: [x, y]` or `key`, `hover` seconds for `drop_files`, and
  `paste` objects (including a string shorthand for text).
- `Shape::view_box(w, h)` stretches coordinates to the element size
  (non-uniform stretch, `crates/rune-core/src/shape.rs`). WP3 overlay mapping
  is therefore: screen offset within the canvas element equals
  `(world - pan) * zoom * (element_w, element_h)`, which matches both the
  existing `Sketch::shape()` scaling and the existing canvas drag mapping.
  No aspect-ratio correction is needed.
- `ab_glyph 0.2.32` is present in `Cargo.lock` (transitive). Adding it as a
  direct app dependency in WP3 needs no new downloads.
- The `image` crate in `Cargo.lock` is 0.25.10 and already carries `gif`,
  `image-webp`, and `zune-jpeg` dependencies through Rune's `rune-image`
  feature unification. Enabling `jpeg`, `gif`, `webp`, `bmp` in
  `apps/opencopper/Cargo.toml` for WP2 should not require new crates beyond
  what the lock already contains; `cargo check --workspace` will confirm and
  update the lock entry for the app crate only.

## Corrections to the plans

1. WP1: do not implement `suppress_note_click` (Rune suppresses `on_press`
   after click slop, confirmed above). Do check `d.cancelled()` on `Up`.
2. WP1: `note_card` currently takes plain values, not `&State`. Pass the extra
   drag visual state (being dragged, drop target for this card) as parameters
   at the call site, and attach `on_layout_tx` plus `on_drag` there or inside
   `note_card` with the note id captured. Either works; keep the `note/{id}`
   key unchanged.
3. WP1 insertion line: the plan allows an accent border on the target card as
   fallback to an absolute overlay. I will use the border approach first
   (target card gets a 2px accent top border via existing `border` call, plus
   reduced opacity on the dragged card). Absolute overlays from cached rects
   inside a scroll viewport are the fragile option the plan itself flags;
   the border is layout-stable and visible in snapshots.
4. WP1 scroll conflict is the main unknown: the notes list lives in a scroll
   viewport. Mouse drags on an `on_drag` element are expected to win over
   viewport pan (the sketch canvas already drags inside the app), but this
   must be proven with a scripted `drag` event before calling WP1 done. If
   the viewport steals the drag, fallback options are `claims_drag_axis` on
   the card or restricting drag start to the card body; neither is planned
   now, and failure would be reported as a blocker with evidence.
5. WP1 child presses: checkbox and attachment chips are descendants with their
   own `on_press`. A simple click must still reach them, and a drag starting
   on one should ideally still reorder. Rune runs descendant presses within
   slop; past slop the drag latches and presses suppress. Scripted checks
   (tap checkbox toggles, tap note selects, drag reorders) will confirm.
6. WP2 preview type: plan says store `cache.rgba(...)` result as
   `rune::Pixels`. `ImageCache::rgba` returns `rune::Image`. The correct
   pairing is `Pixels::new()` plus `ImageCache::rgba_into(&pixels, w, h, bytes)`,
   which populates a `Pixels` handle in place, then `pixels_fit(&pixels, Fit)`.
   `AttachmentPreview { pixels: rune::Pixels, width, height }` then stands.
7. WP2 decode guard: `image::load_from_memory` needs the format features
   enabled in the app crate; relying on Rune's feature unification alone
   would be fragile. Enable `jpeg`, `gif`, `webp`, `bmp` explicitly in
   `apps/opencopper/Cargo.toml` as the plan allows. Dimension pre-check via
   `ImageReader::with_format(...).into_dimensions()` where practical; the
   64 MP cap and error-to-`None` fallback stay as planned.
8. WP2 root paste: `on_paste_content` on the root handles paste when no text
   field is focused; the composer hook handles the focused case. Only one
   runs per paste. Scripted paste checks will confirm no double attach.
9. WP3 text on canvas: plan prefers inline absolute positioning inside a
   canvas wrapper with a fallback text row above the canvas. Implementation
   order: try the wrapper overlay first (committed labels as inert `text`
   children, editing field as `text_input` at the anchor, `absolute(x, y)`
   positioning as already used by `glass_fill`). If headless snapshots show
   misalignment or broken canvas drag, fall back to the row above the canvas
   and document it. Either way the committed label must render at the clicked
   point at default pan/zoom.
10. WP3 `stroke_segments` returning `Vec<Vec<(f32, f32)>>` replaces
    `path_points` for display and raster. `path_points` is also used nowhere
    else (only `Sketch::shape` and `Sketch::raster`), so replacing it is safe.
    Arrowhead math in pixel space (960x640) as planned; zero-length arrow
    falls back to a tiny segment, no NaN.
11. WP3 tool row: nine buttons will not fit one row at 360pt wide. Plan's
    two-row split stands (tools row, then colors plus Undo/Reset row). Keys
    `tool-pen`, `tool-box`, `tool-ellipse`, `tool-undo`, `tool-reset-view`
    preserved; new keys `tool-line`, `tool-arrow`, `tool-text`, `tool-eraser`.

## Risks

- WP1 drag inside the scroll viewport (see correction 4) is the highest risk.
  Mitigation: scripted drag evidence before commit; model tests cover the
  persisted order regardless of gesture path.
- WP1 `on_layout_tx` fires during scroll for every visible card. With
  `live_only()` this is a HashMap insert per report; acceptable. Stale rects
  for unmounted notes are harmless because drop targeting only reads rects of
  currently visible notes plus section headers in render order.
- WP2 thumbnail decode on the render path: memo is keyed by attachment id and
  failures cache as `None`, so decode cost is once per attachment per process.
  Oversized-dimension guard prevents decompression bombs.
- WP2 `drag_out` stretch: API is compatible with click-to-open per Rune docs,
  but headless verification of an OS-level drag-out is limited. Decision rule
  from the plan stands: attempt only after core WP2 is green; ship only if a
  scripted `drag` past threshold starts a drag-out without breaking the click;
  otherwise defer and document.
- WP3 text rasterization depends on a system font at
  `C:\Windows\Fonts\segoeui.ttf` or `arial.ttf`. Both are standard on Windows
  10/11. Missing font must degrade to skipping text in raster, never panic.
- WP3 eraser persistence: eraser strokes stay in `strokes` and compose in
  order. Undo pops the last stroke, which restores erased content when the
  popped stroke is the eraser. This matches the plan and keeps
  `sketch-draft.json` a plain append history.

## Scope adjustments

- None of the three packages are cut. The WP2 drag-out stretch and the WP3
  inline-text-positioning preference remain conditional as described above;
  deferral is allowed only with honest evidence in the final report.
- WP1 `suppress_note_click` state is dropped (correction 1). WP2 preview
  construction uses `rgba_into` (correction 6). These are implementation
  corrections, not scope changes; plan files are otherwise left unchanged.
