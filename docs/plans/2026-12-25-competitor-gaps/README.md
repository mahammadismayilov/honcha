# Competitor gap features - execution plan set

Date: 2026-12-25
Baseline: `main` at `0036891` (OpenCopper 0.3.7 + redesigned README)
Executor: Muse Ember 1.1 Free (`opencode/muse-ember-1.1-free`) in an isolated worktree
Owner: parent agent (review, integration, release)

## Why these three work packages

These close the highest-impact functional gaps competitors document, without changing OpenCopper's local-first product promise:

1. **WP1: Drag reorder and move notes between sections by drag** (`wp1-drag-reorder.md`)
   - Competitors: Cooper, Coffer, Carbon.
2. **WP2: Paste and drop attachments, image thumbnails, drag-out** (`wp2-attachments.md`)
   - Competitors: Cooper, Coffer, Carbon, FallDownTheSystem/copper.
3. **WP3: Sketch text, line, arrow, and eraser** (`wp3-sketch-tools.md`)
   - Competitors: Cooper, and the original Copper drawing update.

Suggested execution order: WP1 -> WP2 -> WP3. All touch `apps/opencopper/src/main.rs`; WP1 and WP2 also touch `src/model.rs`. One agent, sequential, one commit per package, avoids merge conflicts.

## Explicitly out of scope for this pass

Do not implement these in this run. They are either product decisions, new surfaces, or separate releases:

- E2EE sync/relay (contradicts the current local-only promise and needs key management).
- Link unfurls/previews (adds background network fetches; privacy decision).
- CLI executable.
- Screen region snip/capture.
- Color tags.
- Broader shortcut rebinding beyond the two global chords.
- Installer signing, version bump, release tags, README screenshots/demo refresh, or any push to `main`.

Record these as remaining follow-ups in the final report, not as code changes.

## Shared constraints (all work packages)

- **Workspace:** implement in your isolated T3 worktree. Do not edit the parent checkout, do not push, do not open a PR, do not bump the version, do not tag or release.
- **Stack:** Rust 2024, Rune pinned at `e681c9bdcabc960e3ccd29338b5afae8958d259e`. The app crate has `#![forbid(unsafe_code)]`.
- **No new runtime services:** no telemetry, no network calls, no background processes, no shelling out for feature code.
- **Dependencies:** prefer crates already in `Cargo.lock` (`ab_glyph 0.2.32` is already transitive). Only change `Cargo.toml` / `Cargo.lock` when a work package explicitly requires it; run `cargo check --workspace` to update the lock and then verify `cargo build --locked` works.
- **Data compatibility:**
  - `notes.json` stays `version: 1`; existing files must load unchanged.
  - Any new persisted struct field needs `#[serde(default)]` or a safe default so old data loads.
  - Backups (`Store::export` / `Store::import`) must still round-trip data and attachments.
  - `sketch-draft.json` from prior versions must still load; do not break existing `Tool::Pen`, `Box`, `Ellipse`.
- **UI and copy:**
  - Match the existing light glass main window, composer, notes, and sketch panel. No new brand names/logos, no external assets.
  - Keep English UI copy short and plain. Never use em dashes in UI strings, comments, docs, or commit messages; use hyphens or commas.
  - Main window default size is 360x640; sketch shared window is 720x560. Nothing may clip or overflow at those sizes.
  - Preserve existing element keys used by scripts/tests (`composer`, `composer-card`, `composer-toolbar`, `attach`, `save`, `search`, `settings-button`, `note/<id>`, `file/<id>`, `tool-pen`, `tool-box`, `tool-ellipse`, `tool-undo`, `tool-reset-view`, `sketch-canvas`, `attach-sketch`, `copy-sketch`). Add new keys clearly.
  - Keep interactive controls accessible: `role("button")`, `label(...)` on new buttons; do not make text inputs unreachable.
- **Safety:** never touch the real user data dir, Windows registry wallpaper, or desktop overlays. Use a temp/scratch `OPENCOPPER_DATA_DIR` for every snapshot/script run. Do not run fullscreen forms or change system settings.
- **Verification ladder (run and report command + result):**
  1. `cargo fmt --check`
  2. `cargo clippy --workspace --all-targets --locked -- -D warnings`
  3. `cargo test --workspace --locked`
  4. `cargo build -p opencopper-app --locked`
  5. Headless visual check for each changed surface with `--snap` or `--script` against a scratch data dir. Never claim a visual change is verified without a rendered PNG or scripted data check.
- **Commit shape:** Conventional Commits, one commit per work package after its checks pass. Keep the plan files unchanged except if a plan assumption is wrong; in that case update the plan and note the deviation in the commit body/final report.
  - Suggested: `feat: drag reorder notes within and across sections`
  - Suggested: `feat: paste and drop attachments with image thumbnails`
  - Suggested: `feat: add text, line, arrow, and eraser to sketch`
  - Update README feature bullets in the matching work package commit.

## Ember review protocol (before coding)

1. Read this file and all three work package plans.
2. Read the referenced code in `src/model.rs`, `apps/opencopper/src/main.rs`, `apps/opencopper/Cargo.toml`, and the Rune source if needed. Verify the API names and assumptions listed in each plan:
   - `El::on_layout_tx` / `Tx::live_only`, `El::on_drag` / `Drag` fields and whether `on_press` fires after a drag.
   - `El::on_drop_files`, `El::accepts_files`, `El::on_drop_hover`; script `drop_files` events.
   - `TextInput` / `El::on_input_paste` and root `El::on_paste_content`; `ClipboardContent::image()`, `ClipboardImage::png()`, `size()`.
   - `El::pixels_fit` / `Pixels` / `ImageCache::rgba`, `SurfaceFit::Fit`.
   - `ab_glyph 0.2.32` availability and system font path.
3. Write `docs/plans/2026-12-25-competitor-gaps/ember-review.md` with:
   - Confirmed APIs and any corrections to the plans.
   - Risks or ordering changes.
   - Anything you believe should be cut or deferred, with reason.
   Commit it as `docs: record Ember review of competitor-gap plans`.
4. Execute WP1, WP2, WP3 in order. If a core acceptance criterion cannot be met, stop that work package, leave the repo compiling, and report the blocker honestly in the final summary. Do not fake a screenshot or silently drop a requirement.
5. Final report must include: commits, exact commands run with pass/fail results, snapshot/script evidence paths, any deviations from plan, and remaining follow-ups.

## Definition of done

- All three work packages implemented with tests and headless visual evidence.
- Full workspace fmt, clippy (`-D warnings`), tests, and app build pass on the final commit.
- Working tree clean in the worktree; only the plan review file + feature commits + README feature bullet updates.
- No push, no version bump, no release.
