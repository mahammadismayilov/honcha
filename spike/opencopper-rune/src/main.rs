//! Phase 2 of the GPUI -> Rune spike: real text
//! entry and note interactions on top of the Phase 1 shell.
//!
//! - Composer: multiline `TextEdit`, `auto_grow(1, 8)`, Enter = newline,
//!   Ctrl+Enter = save via field `on_submit`; toolbar reveals on focus /
//!   editing / dirty / pending attachments (GPUI `composer_open` semantics).
//! - Search: single-line `TextEdit`, live filter ported from GPUI `visible()`.
//! - Notes: rune-kit Markdown rendering; checkbox done-toggle; click select,
//!   Ctrl/cmd-click toggle multi-select (`Tx::mods()` at press time).
//! - Keys: `on_key_capture` for Ctrl+Q / Escape ladder / Ctrl+K / Ctrl+N;
//!   `on_key` fallback for Ctrl+Enter-send / Ctrl+C-copy / Ctrl+M-merge, so a
//!   focused editor always gets its own Ctrl+C first (GPUI `&& !Input`).
//!
//! Still Phase 3: context menus, sketch panel, settings window, open-file
//! capture from header menu, entrance/selection motion polish.
//!
//! Data safety: $OPENCOPPER_DATA_DIR if set, else temp `opencopper-rune-spike`.

#![forbid(unsafe_code)]

use opencopper::{
    model::{Attachment, Note, Store},
    native::{Native, NativeEvent, WindowAction},
};
use rune::raw_window_handle::RawWindowHandle;
use rune::tok::{self, type_};
use rune::{
    App, AppSpec, CloseResponse, Color, Cx, El, FileDialogOptions, Key, KeyEvent, LineCap, Mods, ScrollSpec,
    Shape, TextEdit, Titlebar, Tx, WindowOptions, auto_grow, canvas, col, el, row, text, text_input,
};
use rune_kit::{Markdown, MarkdownStyle};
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

fn c(s: &str) -> Color {
    rune::color::hex(s).expect("static hex colour")
}

/// Win11 default window corner radius; the window goes square when maximized.
const WINDOW_RADIUS: f32 = 8.0;
fn window_radius(maximized: bool) -> f32 {
    if maximized { 0.0 } else { WINDOW_RADIUS }
}
/// Concentric inner radius: a surface corner inset by `inset` from the
/// matching window corner shares its arc center, so r_inner = r_outer −
/// inset (floored at 0; past the outer arc's reach the corner is free).
fn conc(outer: f32, inset: f32) -> f32 {
    (outer - inset).max(0.0)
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
        eprintln!("spike: window action {action:?} failed: {error:#}");
    }
}

struct State {
    store: Store,
    native: Option<Native>,
    selected: HashSet<Uuid>,
    collapsed: HashSet<Uuid>,
    status: String,
    search: TextEdit,
    composer: TextEdit,
    composer_open: bool,
    editing: Option<Uuid>,
    pending: Vec<Attachment>,
    show_done: bool,
    all: bool,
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
    std::env::temp_dir().join("opencopper-rune-spike")
}

fn edit_with_caret_end(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    let end = edit.text.len();
    edit.anchor = end;
    edit.focus = end;
    edit
}

fn init() -> State {
    let mut store = Store::open(data_dir()).expect("spike: open store");
    let mut status = String::new();
    if store.data.notes.is_empty() {
        // Match docs/screenshot.png so snapshot diffs stay meaningful.
        for text in [
            "Room for your thoughts. Keep useful context close while you work.",
            "Collect the details before they disappear.",
            "What should we build next?",
        ] {
            store
                .add(text.into(), String::new(), vec![])
                .expect("spike: seed note");
        }
        status = "Saved on this device.".into();
    }
    // Untouched by the framework: hotkey/tray/gesture thread from native.rs.
    // Skipped headlessly so `--snap` runs never register hotkeys or a tray icon.
    let native = if headless() {
        None
    } else {
        let native = Native::start();
        native.gestures(&store.data.settings);
        native.pin(store.data.settings.always_on_top);
        Some(native)
    };
    State {
        store,
        native,
        selected: HashSet::new(),
        collapsed: HashSet::new(),
        status,
        search: TextEdit::default(),
        composer: TextEdit::default(),
        composer_open: false,
        editing: None,
        pending: vec![],
        show_done: false,
        all: true,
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

    fn report(&mut self, result: anyhow::Result<()>, success: &str) {
        self.status = match result {
            Ok(()) => success.into(),
            Err(e) => e.to_string(),
        };
    }

    /// Port of GPUI `save`: new note or edit-in-place, then reset draft.
    fn save_note(&mut self, tx: &mut Tx) {
        let text = self.composer.text.clone();
        let pending = self.pending.clone();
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
        self.report(result, "Saved on this device.");
    }

    /// Port of GPUI `edit_note` (draft-dirty guard included). Entry point is
    /// the note context menu in Phase 3; the state flow lands now.
    #[allow(dead_code)] // entry point arrives with the Phase 3 context menu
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

    fn clear_draft(&mut self, tx: &mut Tx) {
        self.editing = None;
        self.composer_open = false;
        self.pending.clear();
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

    fn attach_files(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Attach context to your prompt".into(),
            ..Default::default()
        };
        tx.open_files(options, |s: &mut State, result, _tx| {
            if let Ok(Some(paths)) = result {
                for path in paths {
                    match s.store.attach(&path) {
                        Ok(a) => s.pending.push(a),
                        Err(e) => s.status = e.to_string(),
                    }
                }
            }
        });
    }

    /// Escape ladder (GPUI `escape`): section/sketch panels join in Phase 3.
    fn escape_ladder(&mut self) -> bool {
        if !self.selected.is_empty() {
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

/// Window-wide capture (runs before focused routing, skipped during IME
/// composition): quit, Escape ladder, and focus jumps work from anywhere,
/// matching the GPUI binding contexts.
fn on_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('q') {
        tx.quit();
        return true;
    }
    if matches!(ev.key, Key::Escape) {
        return s.escape_ladder();
    }
    if ev.is_command('k') {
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
            NativeEvent::Captured(text, source) => {
                match s.store.add(text, source, vec![]) {
                    Ok(id) => {
                        s.selected = HashSet::from([id]);
                        s.status = "Captured to your active section.".into();
                    }
                    Err(e) => s.status = e.to_string(),
                }
            }
            NativeEvent::CaptureRequest(source) => native.capture(source),
            NativeEvent::Show => {
                native.show();
                s.composer_open = true;
                tx.focus("composer", false);
            }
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
}

/// Vector chrome icons matching the GPUI app's canvas-drawn icons:
/// 1.2pt strokes in a 14pt box, MUTED.
fn chrome_icon(icon: ChromeIcon) -> El {
    let stroke = c(MUTED);
    let shape = match icon {
        ChromeIcon::Minimize => Shape::new().line([3.0, 7.0], [11.0, 7.0], 1.2, LineCap::Butt, stroke),
        ChromeIcon::Maximize => Shape::new()
            .stroke(&[[3.0, 3.0], [11.0, 3.0], [11.0, 11.0], [3.0, 11.0], [3.0, 3.0]], 1.2, stroke),
        ChromeIcon::Restore => Shape::new()
            .stroke(&[[3.0, 4.5], [9.5, 4.5], [9.5, 11.0], [3.0, 11.0], [3.0, 4.5]], 1.2, stroke)
            .stroke(&[[5.0, 2.0], [12.0, 2.0], [12.0, 9.0]], 1.2, stroke),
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
            Shape::new()
                .stroke(circle, 1.2, stroke)
                .line([9.0, 9.0], [13.0, 13.0], 1.2, LineCap::Butt, stroke)
        }
    };
    canvas(shape.view_box(14.0, 14.0)).size(14.0, 14.0)
}

fn caption_button(icon: ChromeIcon, label: &'static str, action: WindowAction) -> El {
    el()
        .key(label)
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

fn text_button(key: &'static str, label: &'static str, fg: &str) -> El {
    el()
        .key(key)
        .role("button")
        .label(label)
        .radius(6.0)
        .px(8.0)
        .py(4.0)
        .hover_fill(c("#dce1e5"))
        .child(text(label).font(type_::LABEL).color(c(fg)))
}

fn note_card(note: &Note, selected: bool, collapsed: bool) -> El {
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
        .child(text(if done { "✓" } else { "" }).font(small()).color(Color::WHITE))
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
        el().key("body-text").w_full().min_w(0.0).max_h(54.0).clip_soft(0.0).child(markdown)
    } else {
        el().key("body-text").w_full().min_w(0.0).child(markdown)
    };
    let mut body = col()
        .key("body")
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(body_text);
    for attachment in &note.attachments {
        body = body.child(
            text(format!("↗ {}", attachment.name))
                .font(type_::LABEL)
                .color(c(ACCENT)),
        );
    }
    el()
        .key(format!("note/{id}"))
        .role("button")
        .label("Select note")
        .w_full()
        .radius(WINDOW_RADIUS)
        .border(2.0, if selected { c(ACCENT) } else { Color::TRANSPARENT })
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
}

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

    // Header: search pill + settings gear + caption pill. The row is the
    // titlebar band: `.window_drag()` moves the window (and double-click
    // maximizes) while interactive children keep their presses.
    let header = row()
        .key("header")
        .window_drag()
        .w_full()
        .px(14.0)
        .py(14.0)
        .gap(6.0)
        .center_y()
        .child(
            row()
                .key("search-pill")
                .grow(1.0)
                .h(30.0)
                .radius(15.0)
                .fill(c(CARD))
                .px(10.0)
                .gap(7.0)
                .center_y()
                .child(chrome_icon(ChromeIcon::Search))
                .child(search_field),
        )
        .child(
            el()
                .key("settings-button")
                .role("button")
                .label("Settings (Phase 3)")
                .size(30.0, 30.0)
                .radius(15.0)
                .fill(c(CARD))
                .center()
                .child(text("⚙").font(type_::BODY).color(c(MUTED)))
                .on_press(|s: &mut State| {
                    s.status = "Settings window lands in Phase 3 (shared window).".into();
                }),
        )
        .child(
            row()
                .key("caption-pill")
                .radius(15.0)
                .clip_rounded(15.0)
                .fill(c(CARD))
                .child(caption_button(ChromeIcon::Minimize, "Minimize", WindowAction::Minimize))
                .child(caption_button(maximized_icon, "Maximize", WindowAction::ToggleMaximize))
                .child(caption_button(ChromeIcon::Close, "Close", WindowAction::Close)),
        );

    let visible = s.visible();
    let mut notes = col().key("notes").w_full().gap(9.0).px(14.0).pb(14.0);
    for section in &s.store.data.sections {
        let section_id = section.id;
        notes = notes.child(
            row()
                .key(format!("section/{}", section.id))
                .w_full()
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(
                    el()
                        .role("button")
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
                                .color(c(MUTED)),
                        ),
                )
                .child(el().grow(1.0).h(1.0).fill(c(LINE))),
        );
        if let Some(indices) = visible.get(&section.id) {
            for &index in indices {
                let note = &s.store.data.notes[index];
                notes = notes.child(note_card(
                    note,
                    s.selected.contains(&note.id),
                    s.collapsed.contains(&note.id),
                ));
            }
        }
    }
    let notes_viewport = el()
        .key("notes-viewport")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(notes.scroll(ScrollSpec::default()).shrink().min_h(0.0));

    // Composer: port of the GPUI card — circle marker + field, clear-draft
    // and pending attachments when dirty, File/Sketch/Save toolbar when open.
    // (GPUI animates the toolbar reveal over 180ms; Rune layout springs land
    // with the Phase 3 motion pass.)
    let composer_open = s.composer_is_open();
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
            }),
        1,
        8,
    );
    let mut composer_col = col()
        .key("composer-col")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(4.0)
                .center_y()
                .child(
                    el()
                        .size(16.0, 16.0)
                        .radius(8.0)
                        .border(1.0, c(MUTED)),
                )
                .child(el().grow(1.0).min_w(0.0).child(composer_field)),
        );
    if s.editing.is_some() || !s.pending.is_empty() || !s.composer.text.is_empty() {
        composer_col = composer_col.child(
            el()
                .key("clear-draft-wrap")
                .child(
                    text_button("clear-draft", "Clear draft", MUTED)
                        .on_press(|s: &mut State, tx: &mut Tx| s.clear_draft(tx)),
                ),
        );
    }
    for attachment in &s.pending {
        composer_col = composer_col.child(
            text(format!("↗ {}", attachment.name))
                .font(small())
                .color(c(ACCENT)),
        );
    }
    if composer_open {
        composer_col = composer_col.child(
            row()
                .key("composer-toolbar")
                .w_full()
                .h(28.0)
                .center_y()
                .child(
                    text_button("attach", "+ File", MUTED)
                        .on_press(|s: &mut State, tx: &mut Tx| s.attach_files(tx)),
                )
                .child(el().grow(1.0))
                .child(
                    text_button("sketch", "Sketch", MUTED).on_press(|s: &mut State| {
                        s.status = "Sketch panel lands in Phase 3.".into();
                    }),
                )
                .child(
                    el()
                        .key("save")
                        .role("button")
                        .label("Save note")
                        .radius(6.0)
                        .px(8.0)
                        .py(4.0)
                        .fill(c(INK))
                        .hover_fill(c("#3a4147"))
                        .on_press(|s: &mut State, tx: &mut Tx| s.save_note(tx))
                        .child(text("Save ↵").font(type_::LABEL).color(c(CARD))),
                ),
        );
    }
    let composer = el()
        .key("composer-wrap")
        .w_full()
        .px(14.0)
        .pb(12.0)
        .child(
            el()
                .key("composer-card")
                .w_full()
                .min_h(60.0)
                // Top corners float mid-window (match the outer radius);
                // bottom corners sit 12pt inside the window's bottom
                // corners, so concentric: outer − 12 (floored at 0).
                .corners([WINDOW_RADIUS, WINDOW_RADIUS, conc(outer, 12.0), conc(outer, 12.0)])
                .clip_corners([WINDOW_RADIUS, WINDOW_RADIUS, conc(outer, 12.0), conc(outer, 12.0)])
                .fill(c(CARD))
                .px(10.0)
                .py(10.0)
                .child(composer_col),
        );

    let mut root = col()
        .key("root")
        .focusable(true)
        .w_full()
        .h_full()
        // Win11 default window corner (8 DIP); square when maximized.
        .radius(outer)
        .clip_rounded(outer)
        .border(0.5, c(WINDOW_BORDER))
        .fill(c(BG))
        .child(header)
        .child(notes_viewport);
    if !s.status.is_empty() {
        root = root.child(
            el()
                .key("status-wrap")
                .w_full()
                .px(12.0)
                .pb(8.0)
                .child(
                    el()
                        .w_full()
                        .radius(8.0)
                        .fill(c("#dce2e6"))
                        .px(12.0)
                        .py(8.0)
                        .child(text(s.status.clone()).font(small()).color(c(INK))),
                ),
        );
    }
    root.child(composer)
}

fn main() {
    // Identical to the GPUI app: the capture-helper process must exit before
    // any window/store/framework initialization.
    if Native::run_capture_helper() {
        return;
    }
    let spec = AppSpec {
        min_size: Some((320.0, 500.0)),
        families: ("Segoe UI", "Consolas"),
        poll: Some(poll_events),
        on_key: Some(on_key),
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
            ("markdown-demo", |s: &mut State| {
                let _ = s.store.add(
                    "# Release notes\n\nSome **bold**, `code`, and [a link](https://opencode.ai).\n\n- item one\n- [ ] task item\n\n```rust\nfn main() {}\n```".into(),
                    String::new(),
                    vec![],
                );
            }),
        ],
        ..AppSpec::new("OpenCopper", (360.0, 640.0), init, view)
    };
    App::new(spec)
        // Custom titlebar with Rune's own caption controls OFF: we draw our
        // own pill (above) and drive the real HWND through Native, while
        // Windows keeps its invisible resize borders, Aero Snap and the
        // Alt+Space window menu.
        .titlebar(Titlebar::new(58.0).controls(false))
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
                    eprintln!("spike: bound HWND {hwnd:#x}");
                    true
                } else {
                    false
                }
            });
            if bound != Ok(true) {
                eprintln!("spike: no Win32 handle available (headless or non-Windows)");
            }
        })
        .run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> State {
        let dir = std::env::temp_dir().join(format!(
            "opencopper-rune-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut store = Store::open(dir).unwrap();
        let _a = store.add("Alpha note".into(), String::new(), vec![]).unwrap();
        let b = store.add("Beta collect this".into(), String::new(), vec![]).unwrap();
        store
            .change(|d| {
                d.notes.iter_mut().find(|n| n.id == b).unwrap().done = true;
                Ok(())
            })
            .unwrap();
        State {
            store,
            native: None,
            selected: HashSet::new(),
            collapsed: HashSet::new(),
            status: String::new(),
            search: TextEdit::default(),
            composer: TextEdit::default(),
            composer_open: false,
            editing: None,
            pending: vec![],
            show_done: false,
            all: true,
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
            s.store.data.notes.iter().find(|n| n.id == ids[0]).unwrap().text,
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
}
