//! Phase 1 of the GPUI -> Rune spike: window shell
//! plus native binding, read-only notes. Text entry (Phase 2), menus / sketch
//! / settings window (Phase 3) are deliberately absent; placeholder presses
//! say so in the status line instead of silently doing nothing.
//!
//! Data safety: uses $OPENCOPPER_DATA_DIR if set (mirroring the GPUI app's
//! smoke-test isolation), otherwise a temp `opencopper-rune-spike` directory.
//! It never touches the real OpenCopper data dir unless explicitly pointed at it.

#![forbid(unsafe_code)]

use opencopper::{
    model::{Note, Store},
    native::{Native, NativeEvent, WindowAction},
};
use rune::raw_window_handle::RawWindowHandle;
use rune::tok::{self, type_};
use rune::{App, AppSpec, CloseResponse, Color, Cx, El, LineCap, ScrollSpec, Shape, Titlebar, Tx, WindowOptions, canvas, col, el, row, text};
use std::collections::HashSet;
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
    status: String,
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

fn init() -> State {
    let mut store = Store::open(data_dir()).expect("spike: open store");
    let mut status = String::new();
    if store.data.notes.is_empty() {
        // Match docs/screenshot.png so the Phase 1 snapshot diff is meaningful.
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
        status,
    }
}

/// Drains the same `NativeEvent` channel the GPUI app polls every 100 ms.
fn poll_events(s: &mut State, _now: f64, _tx: &mut Tx) -> bool {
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
            NativeEvent::Show => native.show(),
            NativeEvent::Toggle => {
                if native.is_focused() {
                    native.hide();
                } else {
                    native.show();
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
}

/// Vector caption icons matching the GPUI app's canvas-drawn chrome:
/// 1.2pt strokes in a 14pt box, MUTED. (Text glyphs rendered visibly
/// worse — thin, baseline-off — in the first spike build.)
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

fn note_card(note: &Note, selected: bool) -> El {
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
    let mut body = col()
        .key("body")
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(note.text.clone())
                .wrap()
                .shrink()
                .font(type_::BODY)
                .color(c(if done { MUTED } else { INK })),
        );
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
        .radius(18.0)
        .border(2.0, if selected { c(ACCENT) } else { Color::TRANSPARENT })
        .fill(c(CARD))
        .px(12.0)
        .py(9.0)
        .child(row().w_full().gap(8.0).child(check).child(body))
        .on_press(move |s: &mut State| {
            s.selected.clear();
            s.selected.insert(id);
        })
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let maximized_icon = if cx.is_maximized() {
        ChromeIcon::Restore
    } else {
        ChromeIcon::Maximize
    };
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
            el()
                .key("search-pill")
                .role("button")
                .label("Search (Phase 2)")
                .grow(1.0)
                .h(30.0)
                .radius(15.0)
                .fill(c(CARD))
                .px(10.0)
                .center_y()
                .child(row().gap(7.0).center_y().child(text("Search").font(type_::BODY).color(c(MUTED))))
                .on_press(|s: &mut State| {
                    s.status = "Search field lands in Phase 2 (TextEdit).".into();
                }),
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

    // Notes, grouped by section like the GPUI `visible()` grouping (minus
    // search filtering, which arrives with the Phase 2 search field).
    let mut notes = col().key("notes").w_full().gap(9.0).px(14.0).pb(14.0);
    for section in &s.store.data.sections {
        let section_id = section.id;
        let active = section_id == s.store.data.settings.active_section;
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
                        })
                        .child(
                            text(section.name.to_uppercase())
                                .font(if active { type_::SECTION } else { type_::SECTION })
                                .color(c(MUTED)),
                        ),
                )
                .child(el().grow(1.0).h(1.0).fill(c(LINE))),
        );
        for note in s
            .store
            .data
            .notes
            .iter()
            .filter(|n| n.section_id == section_id && !n.done)
            .chain(
                s.store
                    .data
                    .notes
                    .iter()
                    .filter(|n| n.section_id == section_id && n.done),
            )
        {
            notes = notes.child(note_card(note, s.selected.contains(&note.id)));
        }
    }
    let notes_viewport = el()
        .key("notes-viewport")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(notes.scroll(ScrollSpec::default()).shrink().min_h(0.0));

    let composer = el()
        .key("composer-wrap")
        .w_full()
        .px(14.0)
        .pb(12.0)
        .child(
            el()
                .key("composer")
                .role("button")
                .label("Composer (Phase 2)")
                .w_full()
                .min_h(60.0)
                .radius(18.0)
                .fill(c(CARD))
                .px(10.0)
                .py(10.0)
                .on_press(|s: &mut State| {
                    s.status = "Composer (TextEdit) lands in Phase 2.".into();
                })
                .child(
                    row()
                        .gap(12.0)
                        .center_y()
                        .child(
                            el()
                                .size(16.0, 16.0)
                                .radius(8.0)
                                .border(1.0, c(MUTED)),
                        )
                        .child(
                            text(format!(
                                "Add a note or a prompt ({})",
                                s.store
                                    .data
                                    .sections
                                    .iter()
                                    .find(|sec| sec.id == s.store.data.settings.active_section)
                                    .map(|sec| sec.name.as_str())
                                    .unwrap_or("Inbox")
                            ))
                            .font(type_::BODY)
                            .color(c(MUTED)),
                        ),
                ),
        );

    let mut root = col()
        .key("root")
        .w_full()
        .h_full()
        .radius(30.0)
        .clip_rounded(30.0)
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
        families: ("Segoe UI", "IBM Plex Mono"),
        poll: Some(poll_events),
        scenes: &[("selected-first", |s: &mut State| {
            if let Some(id) = s.store.data.notes.first().map(|n| n.id) {
                s.selected.insert(id);
            }
        })],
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
