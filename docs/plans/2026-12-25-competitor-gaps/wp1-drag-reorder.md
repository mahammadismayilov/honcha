# WP1: Drag reorder and move notes between sections by drag

Baseline files: `src/model.rs`, `apps/opencopper/src/main.rs`, `README.md`
No new dependencies.

## Goal

Let a user drag a single note card to reorder it within its section or drop it into another section, with a visible insertion target and persisted order. Keep the existing context-menu move, selection, checkbox, link, and attachment behavior intact.

## Current state

- Order is the order of `Data.notes: Vec<Note>` (`src/model.rs`). `State::visible()`
  (`apps/opencopper/src/main.rs` around line 520-575) iterates `notes` in order and groups indices by `note.section_id`. Within each section, visible order is therefore the relative order of those notes in the global vector.
- `Store::change` clones, validates, persists atomically, and keeps `notes.json.bak` (`src/model.rs:368`).
- Notes render in `notes_view` (`apps/opencopper/src/main.rs:2970-3018`) using `note_card(...)` (`note_card` ends around line 1713). Cards are keyed `note/{id}`. `note_card` currently handles `.on_press` (selection) and `.on_secondary_press` (context menu), plus children for checkbox, markdown, and attachment chips.
- Moving selected notes already exists via the context menu (`State::move_selected`, around line 726). It only changes `section_id`, not order.
- Rune `El::on_layout` / `El::on_layout_tx` reports `[x, y, w, h]` in window points after scrolling; `Tx::live_only()` can cache layout without triggering a re-render. `El::on_drag` gives `Drag { phase, x, y, w, h, start_x, start_y, dx, dy, ... }`; `x/y` are element-local, `dx/dy` are pointer travel in window points since press. Verify exact behavior in the Rune source before coding.

## Data model and Store API

Add a single transactional move method in `src/model.rs`:

```rust
/// Move one note to `target_section`.
/// `before`: Some(other_note_id) inserts immediately before that note
/// (which must belong to `target_section`); None appends to the end of
/// `target_section`.
pub fn move_note(
    &mut self,
    note_id: Uuid,
    target_section: Uuid,
    before: Option<Uuid>,
) -> Result<()>
```

Semantics to implement and test:

1. Validate `target_section` exists in `d.sections`; otherwise error (`Section not found`).
2. Validate `note_id` exists; otherwise error (`Note not found`).
3. If `before == Some(note_id)`, treat as no-op success (dropping before itself changes nothing). Do not corrupt order.
4. If `before == Some(other)`:
   - `other` must exist and its `section_id` must equal `target_section`; otherwise error (`Target note is not in that section`).
   - Remove the dragged note from `d.notes`, find `other` in the remaining vector, and insert the dragged note at that index.
5. If `before == None`:
   - Remove the dragged note, set its `section_id = target_section`, and append it to the end of the vector (simplest canonical end-of-section position; `visible()` will show it last in that section).
   - If the section has no other notes this still works.
6. Set the dragged note's `section_id = target_section` in all cases. Do not change `created_at`, `text`, `done`, source, or attachments.
7. Use `self.change(|d| { ... })` so validation and atomic persistence / `.bak` behavior are reused.
8. Keep `Store::merge` and existing move behavior unchanged.

Why global-vector insertion is enough: `visible()` groups by section while preserving vector order, so relative order within every section is exactly the order in `Data.notes`. No `position` field or schema change is needed. `Data::validate` continues to pass.

## State and UI

Add to `State` (main.rs):

```rust
note_rects: HashMap<Uuid, [f32; 4]>,     // window points, updated by on_layout
section_rects: HashMap<Uuid, [f32; 4]>,  // section header rows
note_drag: Option<NoteDrag>,
suppress_note_click: Option<Uuid>,       // if Rune fires on_press after a drag
```

```rust
struct NoteDrag {
    id: Uuid,
    start_pointer: (f32, f32), // window points at press
    pointer: (f32, f32),       // current window pointer
    active: bool,              // true after > 6 points of travel
    target: Option<DropTarget>, // None when no valid target
}
struct DropTarget {
    section_id: Uuid,
    before: Option<Uuid>, // None = append to section end
}
```

Initialize new fields in `init()` and `test_state()` with empty/default values.

### Layout registration

- On each note card in `note_card` (or at the call site where `note/{id}` is built): attach `.on_layout_tx` to record `s.note_rects.insert(id, rect)` and call `tx.live_only()` (verify API behavior; if `live_only` is awkward, use `.on_layout` and confirm no render loop). Also clear/remove the id from `note_rects` when no longer rendered is optional; stale entries are harmless if only visible cards are compared.
- On each section header row keyed `section/{section.id}`: record its rect in `section_rects` the same way. Section header row currently has key `section/{id}` at main.rs ~2983; add layout callback without changing its click behavior.
- Rects are in window points after scrolling, so pointer window coordinates are:

  `press_window = (note_rect.x + drag.start_x, note_rect.y + drag.start_y)`
  `pointer_window = (press_window.0 + drag.dx, press_window.1 + drag.dy)`

  Verify `note_rects` has the dragged card's rect at Down; if missing, do not start a drag.

### Drag gesture on the card

- Add `.on_drag` to the note card with primary button handling. Leave secondary button to the existing context menu (do not start a note drag on secondary).
- On `Phase::Down`: store candidate `NoteDrag { id, start_pointer, pointer: start_pointer, active: false, target: None }`; do not change selection yet.
- On `Phase::Move`:
  - Update pointer from `d.dx/dy` using the start pointer.
  - Set `active = true` once travel `((d.dx)^2 + (d.dy)^2).sqrt() > 6.0` (or similar threshold). Below threshold keep target None.
  - When active, compute drop target:
    - Determine the section row containing `pointer.y` using `store.data.sections` order and `section_rects`: a section owns the vertical band from its header's `y` to the next section header's `y`; the last section extends to a large value. If a section header rect is missing, skip it.
    - Within that section, get visible notes for the section using `visible().get(&section_id)` and their `note_rects`, in visible order. Choose `before = Some(first_note.id)` whose rect `y + h/2 > pointer.y`, otherwise `before = None` (append).
    - If the chosen target would be a no-op (dragging note onto itself with same section and same position), keep the target but the drop call is a no-op; simplest is to allow it and let `move_note` no-op.
- On `Phase::Up`:
  - If `active` and `target` is `Some(t)`: call `s.store.move_note(id, t.section_id, t.before)`; on Ok set status `"Note moved."`; on Err set status to the error message. Clear `note_drag`.
  - Set `s.suppress_note_click = Some(id)` if Rune fires `on_press` on release after a drag; verify Rune dispatch first. Clear it after the next click or at the end of the Up phase in a way that suppresses exactly that release.
  - If not active: clear `note_drag` and let the normal press select the note.
  - Always clear drag visual state.
- Selection rules: dragging moves only the dragged note, even if multiple notes were selected. Do not clear unrelated selection on Down. Keep the dragged note keyed `note/{id}` and all child controls working (checkbox, links, attachment chips should still receive their presses; check that `.on_drag` on the card does not steal child clicks; if Rune needs `.on_drag` on a drag rail/body area only, use the body area and document it).
- No auto-scroll during a drag in this pass. Mention in report if the user must scroll before dragging; do not add fragile scroll timers.

### Visual feedback

- Dragged card: reduced opacity (for example 0.55) and/or accent border while `note_drag` is active for that id. Keep it simple and consistent with existing selection accent (`ACCENT = #007aff`).
- Insertion target: show a clear 2px accent line at the target position (above the target card for `before = Some`, at the bottom of the section/after the last card for `None`). Prefer an absolutely positioned `.inert()` overlay element rendered at window coordinates from cached rects (do not insert layout nodes above/below cards during drag; that would shift layout and invalidate cached rects). If absolute overlay coordinates are awkward in the scroll viewport, a 2px accent border/top line on the target card is acceptable; it must be visible in a headless snapshot.
- Optional if cheap: change pointer cursor to grab/grabbing via `Cursor` if Rune supports it; not required.

## Tests and verification

### Model unit tests in `src/model.rs`

Add tests to the existing `#[cfg(test)] mod tests`:

1. `move_note_reorders_within_section`: notes A, B, C in one section; move C before A -> C, A, B; move A before B -> C, A, B; assert visible order and persisted `notes.json` after reopening `Store::open`.
2. `move_note_moves_across_sections_and_preserves_others`: two sections; move note from section 1 before a note in section 2; assert section ids and relative order in both sections, other notes unchanged.
3. `move_note_to_end_and_empty_section`: `before: None` lands last in target section, including when target section has no notes.
4. `move_note_rejects_bad_ids_and_foreign_before`: unknown note, unknown section, `before` note in another section -> errors; data unchanged after failure (reload or compare JSON).
5. `move_note_before_self_is_noop`: returns Ok and order/JSON unchanged semantically.
6. Backup round-trip: `export` then `import` after reordering preserves new order (can extend existing backup test or add a small one).

### Headless UI verification

- Create a scratch data dir with two sections and four notes with fixed UUIDs (for example copy the README demo `notes.json` structure). Use `$env:OPENCOPPER_DATA_DIR` pointing to it.
- Use Rune `--script` with `drag` events (`{"t":..,"type":"drag","key":"note/<id>","to":"note/<id2>","dur":0.4}`) on `--window main` and snapshot before/after; verify `notes.json` order after the scripted drag. Also try dragging to `section/<uuid>` for cross-section if script keys allow; otherwise verify cross-section with a script coordinate drop and model tests. Report exact script and result.
- Render `--snap` of the main window after the move to confirm no layout breakage.
- Confirm existing actions still work in the same script or separate checks: click note selects, checkbox still toggles, context move menu still compiles/works, links/attachments still clickable.

### Required command results

Run and record: `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `cargo build -p opencopper-app --locked`, plus the headless script/snapshot evidence.

## Acceptance criteria

- Dragging a card above/below another card in the same section persists the new order across restart.
- Dragging a card into another section persists the move and order; dragging to start/end of section works.
- Insertion target is visibly rendered while dragging (verified in snapshot or scripted capture; if headless cannot capture mid-drag, capture a frame during the drag or report the limitation honestly).
- Existing click selection, Ctrl-click multi-select, checkbox toggle, link/attachment click, and context-menu move still work.
- No schema/version bump; old `notes.json` and backups still load.
- All checks pass and README has a bullet mentioning drag reorder / drag between sections under Why OpenCopper.
