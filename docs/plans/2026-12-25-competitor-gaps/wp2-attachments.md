# WP2: Paste and drop attachments, image thumbnails, drag-out

Baseline files: `src/model.rs`, `apps/opencopper/src/main.rs`, `apps/opencopper/Cargo.toml`, maybe `Cargo.lock`, `README.md`.
Dependency change allowed: enable image decoding formats in the existing `image` crate and add direct `ab_glyph` only if needed elsewhere; for this package the only expected change is `image` features.

## Goal

Close the attachment gaps:

1. Paste clipboard images/files into the composer.
2. Drop files from Explorer onto the main window or composer and attach them to the draft.
3. Show real image thumbnails for image attachments in pending draft rows and saved note cards, with filename fallback for non-images or decode failures.
4. Optional stretch: drag saved attachments/pending thumbnails out of the window as files (Rune `El::drag_out` + `DragItem::new().file(...)`). Only attempt after 1-3 are green and tested; report as deferred if not done.

Keep existing `+ File` dialog, attachment open-on-click, 50 MB per-file limit, backup/restore, and encryption-free local files unchanged.

## Current state and APIs

- `Store::attach(&self, file: &Path)` copies a file into `<data>/attachments/<uuid>.<ext>` with a 50 MB limit (`src/model.rs:434-459`). `Attachment { id, name, size }`. `Store::attachment_path(id)` validates id and returns the path (`src/model.rs:430`).
- `State.pending: Vec<Attachment>` holds draft attachments; `attach_files` uses `tx.open_files` (`apps/opencopper/src/main.rs:766-783`); `attach_sketch` pushes a PNG attachment (`791-805`). `save_note` moves `pending` into the note (`587-637`).
- Note cards render attachments as clickable `file/<id>` chips (`1636-1659`). Pending attachments render as plain text rows in the composer (`3086-3092`).
- `State.cache: Option<ImageCache>` is created in `setup_cache` (`~544`); `ImageCache::rgba(w, h, rgba)` returns a `Pixels` handle used by `copy_sketch_image` (`807-819`). `ImageCache::rgba` is a reusable decoded-image handle; verify exact signature in Rune source.
- Rune image elements: `El::pixels(&pixels)` and `El::pixels_fit(&pixels, SurfaceFit::Fit)`; `SurfaceFit` / `Pixels` are exported by `rune`. Decode attachments with the `image` crate in the app crate (already `image = { version = "0.25", default-features = false, features = ["png"] }` in `apps/opencopper/Cargo.toml`); enable `jpeg`, `gif`, `webp`, `bmp` features as needed. Update `Cargo.lock` via `cargo check --workspace`; ensure `cargo build --locked` passes.
- Rune paste API (verified in Rune tests):
  - On a `text_input`, `.on_input_paste(|s: &mut State, content: &ClipboardContent, tx: &mut Tx| -> bool)` is called while focused. Returning `true` consumes the paste; returning `false` lets the editor paste text. `content.image()` -> `Option<&ClipboardImage>`; `image.png()` returns PNG bytes; `image.size()` returns `(w, h)`. `content.files()` returns `&[PathBuf]`; `content.text()` returns `&str`.
  - Root `El::on_paste_content(|s, content, tx| ...)` handles paste when no text field is focused.
  - Rune headless scripts support `{"type":"paste","paste":{"png":"path/to.png"}}` and `{"type":"paste","paste":{"text":"...","png":"..."}}`.
- Rune file drop API (verified in Rune source `el/drop.rs`):
  - `.on_drop_files(|s: &mut State, files: &[PathBuf], tx: &mut Tx| ...)`
  - `.accepts_files(|path: &Path| -> bool)` (or `.accepts_extensions(&[...])`)
  - `.on_drop_hover(|s: &mut State, over: bool, tx: &mut Tx| ...)`
  - Drop targets have no pointer events, so they do not block clicks.
  - Headless scripts support `{"type":"drop_files","drop_files":{"paths":["C:/..."],"key":"composer-card","hover":0.1}}` and `{"type":"drag_files",...}`; verify schema in `tooling/script.rs::parse_files`.
- `El::drag_out` example from Rune source: `el().drag_out(|s: &App| Some(DragItem::new().file(&s.bundle)))`; check exact closure/borrow signature in Rune before optional stretch.

## Model changes (`src/model.rs`)

Add:

```rust
/// Copy bytes into the attachments folder with a safe, unique id.
/// `name` is the display filename (clipboard images: "Pasted image.png").
/// Rejects empty payloads and payloads over 50 MB.
pub fn attach_bytes(&self, name: &str, bytes: &[u8]) -> Result<Attachment>
```

Rules:

- `ensure!(!bytes.is_empty(), "File is empty")` and `ensure!(bytes.len() as u64 <= 50 * 1024 * 1024, "Files must be smaller than 50 MB")`.
- Determine extension from `Path::new(name).extension()`: pass through the same rule as `attach` (non-empty, <= 12 ASCII alphanumerics) else `"png"`? Use `"bin"` when unknown (match `attach`); for `"Pasted image.png"` this yields `png`.
- Display name: use file name component only (strip any directory; fallback `"Attachment"`), same as `attach`.
- Generate `id = format!("{}.{}", Uuid::new_v4(), ext)`, create the attachments dir, `fs::write(self.attachment_path(&id)?, bytes)?`, return `Attachment { id, name, size: bytes.len() as u64 }`.
- Refactor `Store::attach` to reuse the id/display-name/validation logic where it reduces duplication, without changing its behavior or error messages that tests rely on.
- No changes to `Attachment` schema or `notes.json` version.

Tests (add to existing `src/model.rs` tests):
1. `attach_bytes_saves_png_and_reports_size`: writes bytes, returned id validates, `attachment_path` file contents equal bytes, name preserved.
2. `attach_bytes_rejects_empty_and_oversize`: empty errors; > 50 MB (do not allocate 50 MB unnecessarily; use a `Vec` of 50MB+1 or test boundary via helper if memory is okay, or at least verify empty + display-name sanitization; report what was tested).
3. `attach_bytes_strips_display_name_path`: name like `"C:\\tmp\\shot.png"` or `"dir/Pasted image.png"` becomes basename, extension preserved and safe.
4. Backup/import round-trip with an attachment added via `attach_bytes` (extend existing backup test or add one).
5. Existing `attach` tests still pass unchanged.

## App state and helpers (`apps/opencopper/src/main.rs`)

Add to `State` (init/test_state defaults):

```rust
drop_hover: bool,
attachment_previews: std::cell::RefCell<HashMap<String, Option<AttachmentPreview>>>,
```

```rust
#[derive(Clone)]
struct AttachmentPreview {
    pixels: rune::Pixels,
    width: u32,
    height: u32,
}
```

Cache helper:

```rust
fn attachment_preview(
    store: &Store,
    cache: &ImageCache,
    memo: &RefCell<HashMap<String, Option<AttachmentPreview>>>,
    id: &str,
) -> Option<AttachmentPreview>
```

- Look up memo by attachment id first.
- If absent: read `store.attachment_path(id)` bytes; guard file size <= 50 MB; decode with `image` crate. Avoid decompression bombs: use `image::ImageReader`/`image::guess_format` + dimension check (reject if `w * h > 64_000_000` or side 0) before full decode where possible; `image::load_from_memory` inside a closure with error handling; convert to `RgbaImage`; call `cache.rgba(w, h, rgba.into_raw())`; store `Some(AttachmentPreview { pixels, width, height })`. On any error store `None`.
- Return cached value (clone `Pixels` is cheap). Do not panic on corrupt/missing files; render the filename chip fallback.
- Memo key is attachment id (ids are unique UUIDs; imported attachments get new ids in `Store::import`). If files can be replaced in place, ignore; not a scenario.
- Because `view` takes `&State`, using `RefCell` here is intentional; keep borrows short and never hold a borrow across child construction that could re-enter.

Helper for attaching pending files/images from paths or bytes:

```rust
fn attach_paths(&mut self, paths: &[PathBuf]) -> usize // returns number attached
fn attach_image_bytes(&mut self, name: &str, png: &[u8]) -> Result<Attachment, String>
```

- `attach_paths`: for each path, skip directories / report error via existing `store.attach` error style; push valid `Attachment`s to `self.pending`; set `self.composer_open = true` when any attached; aggregate status: on first error set `self.status = e.to_string()`; otherwise `"Attached N file(s)."` or keep existing behavior of per-file errors. Must not crash.
- `attach_image_bytes`: `self.store.attach_bytes(name, png)` -> push to pending -> `self.composer_open = true` -> status `"Image attached."`; on err return string for status.

## Paste handling

1. Composer field (`text_input(&s.composer, ...)` around line 3052):
   - Add `.on_input_paste(|s: &mut State, content, _tx| -> bool`:
     - `let mut consumed = false;`
     - If `let Some(image) = content.image()`: call `s.attach_image_bytes("Pasted image.png", image.png())`; on Ok `consumed = true`; on Err set `s.status` and consume to avoid pasting raw bytes. (If `content.text()` is non-empty, you may still attach the image and return `false` so the caption text also pastes; verify state updates show the preview along with text. Document choice in code comment and test if implemented.)
     - If `content.text().is_empty()` and `!content.files().is_empty()`: attach file paths via `attach_paths`; consume if any handled; errors set status and consume.
     - Return `false` for normal text-only paste so existing editor behavior is untouched.
   - Verify with a script that `paste` with PNG attaches the image while `paste` with plain text still inserts text in the composer.
2. Root paste when no field focused:
   - Add `.on_paste_content(|s: &mut State, content, _tx| ...)` on the main root (`root` element around line 3145).
   - If image present -> `attach_image_bytes`; else if files present -> `attach_paths`; ignore text-only pastes here (no focused field behavior unchanged).
   - Confirm returning from the callback cannot double-attach with the composer hook; only one handler runs based on focus per Rune tests.
3. Root `Ctrl+V` behavior remains Rune's; no custom key interception unless needed.

## File drop handling

- Apply to the main root element (and/or composer card; root is required to catch drops anywhere):
  - `.accepts_files(|path| path.is_file())`
  - `.on_drop_files(|s: &mut State, files, _tx| { let count = s.attach_paths(files); if count > 0 { s.composer_open = true; } })`
  - `.on_drop_hover(|s: &mut State, over, _tx| s.drop_hover = over)`
- Do not attach directories; `accepts_files` filters files. If all dropped are rejected, no attachment; Rune ignores the drop safely.
- Visual feedback:
  - When `s.drop_hover` is true and not `s.drawing_open`: draw a subtle accent ring/overlay on the composer card (`border(2.0, c(ACCENT))` or accent glow) and/or a small "Drop to attach" line above the composer. Keep it simple; must not break existing composer glass. Alternatively use `.drop_feedback()` if Rune provides built-in overlay; check docs. Verify with a `drag_files` script + snapshot.
  - Ensure root drop handlers do not intercept note clicks (Rune drop targets ignore pointer events).
- Headless verification: script with `drag_files` hover (snap while hovered if possible) then `drop_files` with a temp PNG and a temp TXT at key `composer-card`/root; assert pending list shows image thumbnail + text chip, then click `save` and assert `notes.json` contains both attachments, then snapshot.

## Thumbnail rendering

Create shared helper(s) in main.rs:

```rust
fn attachment_preview_el(preview: &AttachmentPreview, open: impl Fn(...) + 'static) -> El
```

or inline in a helper `attachment_chip(s: &State, attachment: &Attachment, open_on_press: bool) -> El`.

Design:

- Only image attachments get thumbnails. Detection is decode-based: call `attachment_preview`; if `Some(preview)` render thumbnail, else render the existing filename chip (`↗ name`) with the exact same look/behavior.
- Sizing: cap thumbnail box at max width 180pt, max height 120pt, min 44pt, preserving aspect ratio from `preview.width/height` (use point dimensions). Example:
  - `scale = (180.0 / w).min(120.0 / h).min(1.0)` but if image is tiny allow upscaling? Prefer `scale = (180.0 / w).min(120.0 / h)` with clamp max 1.0 or fit inside box; ensure at least 44pt to remain clickable for small images. Use `el().size(tw, th).radius(8.0).clip_rounded(8.0).fill(c("#ffffff")).border(0.5, c(LINE)).pixels_fit(&preview.pixels, rune::SurfaceFit::Fit)` inside a pressable wrapper keyed `file/<id>` so the whole thumbnail opens the attachment.
  - Keep filename visible: either small caption under/next to thumbnail (`attachment.name`, `small()`, muted) or overlay? Prefer caption below thumbnail in a column, still inside clickable wrapper. For pending rows show thumbnail + filename so the user knows what is attached.
- Saved note cards (`note_card` attachment loop around lines 1636-1659):
  - Replace the simple chip loop with: if preview available render `attachment_thumb_button` (key `file/<id>`, role button, label `"Open attachment"`, on_press opens `attachment_path` via `tx.open_path`, accent hover/opacity feedback); else keep existing chip element, same key/label/open behavior.
  - Keep key `file/<id>` unchanged for existing scripts/tests.
  - Ensure markdown/links and note selection click still work: the button consumes its own press; verify via headless/scripted click or confirm Rune press bubbling.
- Pending attachments in composer (`composer_col` loop around lines 3086-3092):
  - Render each pending attachment as a row/col: image -> thumbnail + filename; non-image -> current `↗ name` line. Add keys `pending/<attachment.id>` (or similar) and `role("button")` if clickable; pending rows don't need to open yet (could open path similarly via `tx.open_path` if convenient; optional). Keep `clear-draft` clearing all pending as before.
- Memory/perf: decoding happens once per attachment id due to memo; only call preview for attachments whose filename extension looks like an image first (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, case-insensitive) as a cheap fast path, then decode; unknown/broken falls back to chip. Do not block on missing files; catch errors.
- Save/edit flow: `self.pending` attachments remain `Attachment` values; existing save/edit code works. Editing a note adds pending attachments via existing logic.
- Import/export: attachments are copied; memo lazy fills on next render; no model change needed. Clear memo when importing/replacing store data (`Store::import` call site in settings restore maybe) is optional but recommended to avoid stale ids if any; imported ids are new so harmless.

## Optional stretch: drag saved attachments out

Only if core paste/drop/thumbnails pass all checks:

- On saved note attachment thumbnail/chip and pending image thumb (if reasonable), add `.drag_out(|s: &State| ... )` returning `DragItem::new().file(&path)` for an existing attachment path; verify closure return type and `DragItem` import from Rune source/examples. Do not break click-to-open (Rune only starts drag after threshold; a click still fires `on_press`).
- If the API is not compatible with a clickable button or cannot be verified headlessly, leave it out and report it as remaining follow-up. Do not ship an unverified broken interaction.

## Tests and verification

- Model tests above.
- App helper tests: add a test in `apps/opencopper/src/main.rs` `#[cfg(test)] mod tests` for `attachment_preview` / decoding path if practical: create a scratch Store with a temp PNG (encode via `image` crate in the test), verify `attachment_preview` returns Some with correct dimensions and memo caches; invalid bytes return None. `ImageCache::new(Arc::new(|| {}))` is how Rune tests construct a cache; check how to construct one in app tests (or test decode helper separately from ImageCache if needed).
- Headless scripts:
  1. Composer paste image: focus `composer` (`tap` key `composer`), script `{"t":..,"type":"paste","paste":{"png":"<scratch image>"}}`, snapshot; verify pending thumbnail key exists in `--tree` or snapshot; then tap `save`, snapshot note card with thumbnail, read `notes.json` has attachment.
  2. Composer text paste still works: paste plain text into focused composer, verify text appears (no regression from hook).
  3. Drop files: script `drop_files` with a PNG + a TXT at `composer-card` (and/or root coordinates), snapshot while/after drop, save, verify `notes.json` attachments and thumbnails.
  4. Non-image file fallback: attach TXT -> chip still renders and opens (check tree/snapshot).
  5. Corrupt/oversize/missing: verify invalid file reports status and does not crash; a fake `.png` containing text should fall back to chip.
- Run full fmt/clippy/test/build and record results.

## Acceptance criteria

- `Ctrl+V` with an image on the clipboard while the composer is focused attaches a PNG to the draft with a visible thumbnail; clipboard text paste is unchanged.
- Dropping files onto the main window attaches them to the draft; hover state is visible or at minimum handled without errors (record evidence).
- Saved notes and pending drafts render thumbnails for valid images (PNG plus enabled formats) and keep filename chips for non-images or broken images.
- Paste/drop files never overwrite arbitrary paths, never execute files, keep 50 MB limit and existing backup/import round-trip.
- Existing `+ File`, sketch attach, click-to-open, clear draft, save/edit flows still work.
- Optional drag-out either works and is verified or is reported as deferred.
- All checks pass; README Why bullets mention paste/drop attachments with thumbnails (and drag-out only if implemented).
