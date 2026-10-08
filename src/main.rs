#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use anyhow::Result;
use gpui::{prelude::*, *};
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    text::TextView,
    tooltip::Tooltip,
};
use opencopper::{
    model::{Attachment, Note, Store},
    native::{Native, NativeEvent, WindowAction},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};
use uuid::Uuid;
mod settings;
mod sketch;
use sketch::{Sketch, Tool};

const BG: u32 = 0xe5e8ea;
const CARD: u32 = 0xf6f7f8;
const INK: u32 = 0x262b2e;
const MUTED: u32 = 0x858d93;
const LINE: u32 = 0xd4d9dd;
const WINDOW_BORDER: u32 = 0xb5bbc1;
const ACCENT: u32 = 0x007aff;
actions!(
    opencopper,
    [
        SaveNote,
        CopyNotes,
        SendNotes,
        MergeNotes,
        FocusSearch,
        FocusComposer,
        Escape,
        Quit
    ]
);
fn button(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .text_size(px(11.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0xdce1e5)))
        .child(text.into())
}
// Keep transitions continuous when a user reverses them, and stop requesting
// frames as soon as they settle. Windows' reduced-motion setting skips them.
struct Motion {
    from: f32,
    target: f32,
    started: Instant,
}
impl Motion {
    fn new(value: f32) -> Self {
        Self {
            from: value,
            target: value,
            started: Instant::now(),
        }
    }
    fn value(&self, now: Instant) -> f32 {
        let t = (now.duration_since(self.started).as_secs_f32() / 0.18).min(1.);
        if t >= 1. {
            self.target
        } else {
            self.from + (self.target - self.from) * (1. - (1. - t).powi(3))
        }
    }
    fn update(&mut self, target: f32, enabled: bool, now: Instant, window: &mut Window) -> f32 {
        if !enabled {
            self.from = target;
            self.target = target;
            return target;
        }
        if self.target != target {
            self.from = self.value(now);
            self.target = target;
            self.started = now;
        }
        if self.from != self.target && now.duration_since(self.started) < Duration::from_millis(180)
        {
            window.request_animation_frame();
        }
        self.value(now)
    }
}
fn window_action(action: WindowAction, window: &mut Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
            && let Err(error) = Native::window_action(handle.hwnd.get(), action)
        {
            log::error!("Window action {action:?} failed: {error:#}");
        }
    }
    #[cfg(not(windows))]
    match action {
        WindowAction::Minimize => window.minimize_window(),
        WindowAction::ToggleMaximize => window.zoom_window(),
        WindowAction::Close => window.remove_window(),
        WindowAction::Move => window.start_window_move(),
    }
}
#[derive(Clone, Copy)]
enum ChromeIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
    Search,
    Settings,
}
fn chrome_icon(icon: ChromeIcon) -> impl IntoElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.2));
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            match icon {
                ChromeIcon::Minimize => {
                    path.move_to(at(3., 7.));
                    path.line_to(at(11., 7.));
                }
                ChromeIcon::Maximize | ChromeIcon::Restore => {
                    let offset = if matches!(icon, ChromeIcon::Restore) {
                        1.5
                    } else {
                        0.
                    };
                    path.move_to(at(3., 3. + offset));
                    path.line_to(at(11. - offset, 3. + offset));
                    path.line_to(at(11. - offset, 11.));
                    path.line_to(at(3., 11.));
                    path.close();
                    if offset > 0. {
                        path.move_to(at(5., 2.));
                        path.line_to(at(12., 2.));
                        path.line_to(at(12., 9.));
                    }
                }
                ChromeIcon::Close => {
                    path.move_to(at(4., 4.));
                    path.line_to(at(10., 10.));
                    path.move_to(at(10., 4.));
                    path.line_to(at(4., 10.));
                }
                ChromeIcon::Search => {
                    for i in 0..=24 {
                        let angle = i as f32 * std::f32::consts::TAU / 24.;
                        let p = at(6. + 4. * angle.cos(), 6. + 4. * angle.sin());
                        if i == 0 {
                            path.move_to(p);
                        } else {
                            path.line_to(p);
                        }
                    }
                    path.move_to(at(9., 9.));
                    path.line_to(at(13., 13.));
                }
                ChromeIcon::Settings => {
                    // Eight teeth and an open center, drawn with the other
                    // chrome icons so it does not depend on a symbol font.
                    for i in 0..=64 {
                        let angle = i as f32 * std::f32::consts::TAU / 64.;
                        let radius = if i % 8 <= 3 { 6. } else { 4.7 };
                        let p = at(7. + radius * angle.cos(), 7. + radius * angle.sin());
                        if i == 0 {
                            path.move_to(p);
                        } else {
                            path.line_to(p);
                        }
                    }
                    path.close();
                    for i in 0..=24 {
                        let angle = i as f32 * std::f32::consts::TAU / 24.;
                        let p = at(7. + 2. * angle.cos(), 7. + 2. * angle.sin());
                        if i == 0 {
                            path.move_to(p);
                        } else {
                            path.line_to(p);
                        }
                    }
                    path.close();
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(MUTED));
            }
        },
    )
    .size(px(14.))
    .flex_shrink_0()
}
// GPUI's overflow mask is rectangular. Paint the shared pill through the
// hovered button's square slot so the container alone defines the outer curve.
fn window_controls_hover() -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |bounds, hitbox, window, _| {
            if !hitbox.is_hovered(window) {
                return;
            }
            let width = bounds.size.width / 3.;
            let slot = ((window.mouse_position().x - bounds.origin.x) / width)
                .floor()
                .clamp(0., 2.);
            let mask = Bounds::new(
                bounds.origin + point(width * slot, px(0.)),
                size(width, bounds.size.height),
            );
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                window
                    .paint_quad(fill(bounds, rgb(0xd5dade)).corner_radii(bounds.size.height / 2.));
            });
        },
    )
    .absolute()
    .size_full()
}
fn window_control(id: &'static str, icon: ChromeIcon, action: WindowAction) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(30.))
        .h(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        // Register hover invalidation; the container paints the shared fill.
        .hover(|style| style)
        // These are ordinary client-area buttons. The action is sent explicitly
        // to the actual window; no native hit-test region can swallow the click.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            window_action(action, window);
        })
        .child(chrome_icon(icon))
}
fn drag_window(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    window.prevent_default();
    cx.stop_propagation();
    window_action(
        if event.click_count == 2 {
            WindowAction::ToggleMaximize
        } else {
            WindowAction::Move
        },
        window,
    );
}
struct Copper {
    store: Store,
    native: Native,
    composer: Entity<InputState>,
    search: Entity<InputState>,
    section_name: Entity<InputState>,
    selected: HashSet<Uuid>,
    pending: Vec<Attachment>,
    editing: Option<Uuid>,
    show_done: bool,
    all: bool,
    settings_window: Option<WindowHandle<Root>>,
    section_open: bool,
    status: String,
    composer_open: bool,
    collapsed: HashSet<Uuid>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    sketch: Sketch,
    drawing_open: bool,
    animations: bool,
    composer_motion: Motion,
    drawing_motion: Motion,
    note_motion: HashMap<Uuid, (Motion, Motion)>,
}
impl Copper {
    fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| {
            InputState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(draft_placeholder(&store))
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let section_name = cx.new(|cx| InputState::new(window, cx).placeholder("Section name"));
        let subscription = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.selected.clear();
                cx.notify();
            }
        });
        let composer_subscription = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Focus) {
                    this.composer_open = true;
                    cx.notify();
                }
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
                if matches!(event, InputEvent::PressEnter { secondary: true }) {
                    this.save(&SaveNote, window, cx);
                }
            },
        );
        #[cfg(windows)]
        bind_native_window(window);
        let native = Native::start();
        native.gestures(&store.data.settings);
        native.pin(store.data.settings.always_on_top);
        let weak = cx.entity().downgrade();
        let handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if handle
                    .update(cx, |_, window, cx| {
                        weak.update(cx, |this, cx| {
                            while let Ok(event) = this.native.events.try_recv() {
                                match event {
                                    NativeEvent::Captured(text, source) => {
                                        match this.store.add(text, source, vec![]) {
                                            Ok(id) => {
                                                this.selected = HashSet::from([id]);
                                                this.status =
                                                    "Captured to your active section.".into();
                                            }
                                            Err(e) => this.status = e.to_string(),
                                        }
                                    }
                                    NativeEvent::CaptureRequest(source) => {
                                        this.native.capture(source)
                                    }
                                    NativeEvent::Show => this.summon(window, cx),
                                    NativeEvent::Toggle => {
                                        if this.native.is_focused() {
                                            this.native.hide();
                                        } else {
                                            this.summon(window, cx);
                                        }
                                    }
                                    NativeEvent::Status(message) => this.status = message,
                                    NativeEvent::Attention(message) => {
                                        log::warn!("{message}");
                                        this.status = message;
                                    }
                                }
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            native,
            composer,
            search,
            section_name,
            selected: HashSet::new(),
            pending: vec![],
            editing: None,
            show_done: false,
            all: true,
            settings_window: None,
            section_open: false,
            status: String::new(),
            composer_open: false,
            collapsed: HashSet::new(),
            focus: cx.focus_handle(),
            _subscriptions: vec![subscription, composer_subscription],
            sketch: Sketch::default(),
            drawing_open: false,
            animations: Native::animations_enabled(),
            composer_motion: Motion::new(0.),
            drawing_motion: Motion::new(0.),
            note_motion: HashMap::new(),
        }
    }
    fn report(&mut self, result: Result<()>, success: &str, cx: &mut Context<Self>) {
        self.status = match result {
            Ok(()) => success.into(),
            Err(e) => e.to_string(),
        };
        cx.notify();
    }
    fn save(&mut self, _: &SaveNote, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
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
            window.focus(&self.focus);
            self.composer
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.report(result, "Saved on this device.", cx);
    }
    fn visible(&self, cx: &App) -> HashMap<Uuid, Vec<usize>> {
        let query = self.search.read(cx).value().to_lowercase();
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
    fn copy(&mut self, _: &CopyNotes, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.store.data.selected_text(&self.selected),
        ));
        self.status = if self.selected.len() > 1 {
            "Copied as a list."
        } else {
            "Copied."
        }
        .into();
        cx.notify();
    }
    fn send(&mut self, _: &SendNotes, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        self.copy(&CopyNotes, window, cx);
        if cfg!(windows) {
            self.native.hide();
            self.native.paste();
        } else {
            self.status = "Copied. Switch to your app and paste.".into();
        }
        cx.notify();
    }
    fn merge(&mut self, _: &MergeNotes, _: &mut Window, cx: &mut Context<Self>) {
        let result = self.store.merge(&self.selected);
        if result.is_ok() {
            self.selected.clear();
        }
        self.report(result, "Notes merged.", cx);
    }
    fn capture_clipboard(&mut self, cx: &mut Context<Self>) {
        let result = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .ok_or_else(|| anyhow::anyhow!("Copy some text first"))
            .and_then(|text| self.store.add(text, "Clipboard".into(), vec![]).map(|_| ()));
        self.report(result, "Captured from clipboard.", cx);
    }
    fn attach(&mut self, cx: &mut Context<Self>) {
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Attach context to your prompt")
            .pick_files()
        {
            for file in files {
                match self.store.attach(&file) {
                    Ok(a) => self.pending.push(a),
                    Err(e) => self.status = e.to_string(),
                }
            }
            cx.notify();
        }
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = rfd::FileDialog::new()
            .set_file_name("OpenCopper-backup.json")
            .save_file()
        {
            let result = self.store.export(&file);
            self.report(result, "Backup exported, including attachments.", cx);
        }
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = rfd::FileDialog::new()
            .add_filter("OpenCopper backup", &["json"])
            .pick_file()
            && rfd::MessageDialog::new().set_title("Restore OpenCopper backup?").set_description("Replace your current notes? Your previous notes file will remain as notes.json.bak. Export a full backup first to preserve attachments separately.").set_buttons(rfd::MessageButtons::OkCancel).show()==rfd::MessageDialogResult::Ok{let result=self.store.import(&file);if result.is_ok(){self.selected.clear();self.native.gestures(&self.store.data.settings);}self.report(result,"Backup restored.",cx);}
    }
    fn summon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.native.show();
        window.activate_window();
        self.composer_open = true;
        window.focus(&self.composer.focus_handle(cx));
    }
    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search.focus_handle(cx));
    }
    fn focus_composer(&mut self, _: &FocusComposer, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.composer.focus_handle(cx));
    }
    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.section_open || self.drawing_open {
            self.section_open = false;
            self.drawing_open = false;
        } else if !self.selected.is_empty() {
            self.selected.clear();
        } else {
            self.native.hide();
        }
        cx.notify();
    }
    fn attach_sketch(&mut self, cx: &mut Context<Self>) {
        let result = (|| -> Result<()> {
            let file = tempfile::Builder::new()
                .prefix("Sketch-")
                .suffix(".png")
                .tempfile()?;
            std::fs::write(file.path(), self.sketch.png()?)?;
            let mut attachment = self.store.attach(file.path())?;
            attachment.name = "Sketch.png".into();
            self.pending.push(attachment);
            self.drawing_open = false;
            Ok(())
        })();
        self.report(result, "Sketch attached to your draft.", cx);
    }
    fn drawing(&mut self, cx: &mut Context<Self>) -> impl IntoElement + Styled {
        let canvas = self.sketch.canvas();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child("A quick sketch")
                    .child(
                        button("close-sketch", "×").on_click(cx.listener(|this, _, _, cx| {
                            this.drawing_open = false;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(button("pen", "Pen").on_click(cx.listener(|this, _, _, cx| {
                        this.sketch.tool = Tool::Pen;
                        cx.notify();
                    })))
                    .child(button("box", "Box").on_click(cx.listener(|this, _, _, cx| {
                        this.sketch.tool = Tool::Box;
                        cx.notify();
                    })))
                    .child(
                        button("ellipse", "Circle").on_click(cx.listener(|this, _, _, cx| {
                            this.sketch.tool = Tool::Ellipse;
                            cx.notify();
                        })),
                    )
                    .child(button("undo-sketch", "Undo").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.sketch.strokes.pop();
                            cx.notify();
                        },
                    ))),
            )
            .child(
                div().flex().gap_2().children(
                    [ACCENT, INK, 0x64876d, 0x557ab1, 0xc05555]
                        .into_iter()
                        .enumerate()
                        .map(|(i, color)| {
                            button(("color", i), "●")
                                .text_color(rgb(color))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sketch.color = color;
                                    cx.notify();
                                }))
                        }),
                ),
            )
            .child(
                div()
                    .id("sketch-canvas")
                    .w_full()
                    .h(px(260.))
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(LINE))
                    .cursor_crosshair()
                    .child(canvas)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.sketch.down(event.position);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                        this.sketch.moved(event.position);
                        if this.sketch.active {
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.sketch.active = false;
                            cx.notify();
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.sketch.active = false;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(button("copy-sketch", "Copy image").on_click(cx.listener(
                        |this, _, _, cx| {
                            match this.sketch.png() {
                                Ok(bytes) => {
                                    if cfg!(windows) {
                                        cx.write_to_clipboard(ClipboardItem::new_image(
                                            &Image::from_bytes(ImageFormat::Png, bytes),
                                        ));
                                        this.status = "Sketch copied. Paste into your prompt composer.".into();
                                    } else {
                                        this.status = "Image clipboard is available on Windows. Attach the sketch to save a PNG here.".into();
                                    }
                                }
                                Err(e) => this.status = e.to_string(),
                            }
                            cx.notify();
                        },
                    )))
                    .child(
                        button("attach-sketch", "Attach sketch")
                            .bg(rgb(INK))
                            .text_color(rgb(CARD))
                            .on_click(cx.listener(|this, _, _, cx| this.attach_sketch(cx))),
                    ),
            )
    }
    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        if rfd::MessageDialog::new().set_title("Delete selected notes?").set_description("Attached files remain in your data folder. Export a backup if you want to keep these notes.").set_buttons(rfd::MessageButtons::OkCancel).show()==rfd::MessageDialogResult::Ok{let ids=self.selected.clone();let result=self.store.change(|d|{d.notes.retain(|n|!ids.contains(&n.id));Ok(())});if result.is_ok(){self.selected.clear();}self.report(result,"Notes deleted.",cx);}
    }
    fn note(
        &mut self,
        n: Note,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = n.id;
        let done = n.done;
        let selected = self.selected.contains(&id);
        let now = Instant::now();
        let (entrance, selection) = self
            .note_motion
            .entry(id)
            .or_insert_with(|| (Motion::new(0.), Motion::new(0.)));
        let entrance = entrance.update(1., self.animations, now, window);
        let selection =
            selection.update(if selected { 1. } else { 0. }, self.animations, now, window);
        let check = div()
            .id(("check", index))
            .size(px(16.))
            .flex_shrink_0()
            .mt(px(2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(rgb(if done { ACCENT } else { MUTED }))
            .bg(if done {
                rgb(ACCENT).into()
            } else {
                transparent_black()
            })
            .text_color(rgb(0xffffff))
            .text_size(px(11.))
            .child(if done { "✓" } else { "" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let result = this.store.change(|d| {
                    if let Some(n) = d.notes.iter_mut().find(|n| n.id == id) {
                        n.done = !n.done;
                    }
                    Ok(())
                });
                this.report(result, "", cx);
                this.selected.remove(&id);
            }));
        let edit = n.text.clone();
        let expanded = !self.collapsed.contains(&id);
        let view = cx.entity();
        let files = n
            .attachments
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let file = this_path(&self.store, &a.id);
                button(("file", index * 100 + i), format!("↗ {}", a.name))
                    .bg(rgb(BG))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(file) = &file
                            && let Err(e) = open_path(file)
                        {
                            this.status = e.to_string();
                            cx.notify();
                        }
                    }))
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id(("note", index))
            .flex_shrink_0()
            .group("note")
            .opacity(entrance)
            .relative()
            .top(px(4. * (1. - entrance)))
            .flex()
            .gap_2()
            .px(px(12.))
            .py(px(9.))
            .min_h(px(40.))
            .rounded(px(18.))
            .border_2()
            .border_color(rgba((ACCENT << 8) | (selection * 255.).round() as u32))
            .bg(rgb(CARD))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus);
                if this.composer.read(cx).value().is_empty() {
                    this.composer_open = false;
                }
                if event.modifiers().control || event.modifiers().platform {
                    if !this.selected.insert(id) {
                        this.selected.remove(&id);
                    }
                } else {
                    this.selected.clear();
                    this.selected.insert(id);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    if !this.selected.contains(&id) {
                        this.selected.clear();
                        this.selected.insert(id);
                    }
                    window.focus(&this.focus);
                    cx.notify();
                }),
            )
            .child(check)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .when(!expanded, |s| s.max_h(px(54.)).overflow_hidden())
                            .text_color(rgb(if done { MUTED } else { INK }))
                            .child(
                                TextView::markdown(("markdown", index), n.text, window, cx)
                                    .selectable(false),
                            ),
                    )
                    .when(!files.is_empty(), |el| {
                        el.child(div().flex().flex_wrap().gap_1().children(files))
                    }),
            )
            .context_menu(move |menu, window, cx| {
                let focus = view.read(cx).focus.clone();
                let selected_count = view.read(cx).selected.len();
                let copy_view = view.clone();
                let list_view = view.clone();
                let done_view = view.clone();
                let edit_view = view.clone();
                let expand_view = view.clone();
                let send_view = view.clone();
                let merge_view = view.clone();
                let delete_view = view.clone();
                let sections = view.read(cx).store.data.sections.clone();
                let edit = edit.clone();
                let mut menu = menu
                    .action_context(focus)
                    .item(
                        PopupMenuItem::new("Copy")
                            .action(Box::new(CopyNotes))
                            .on_click(move |_, window, cx| {
                                copy_view.update(cx, |this, cx| this.copy(&CopyNotes, window, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Copy as List").on_click(move |_, _, cx| {
                            list_view.update(cx, |this, cx| {
                                let text = this
                                    .store
                                    .data
                                    .notes
                                    .iter()
                                    .filter(|n| this.selected.contains(&n.id))
                                    .map(|n| format!("- {}", n.text))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                this.status = "Copied as a list.".into();
                                cx.notify();
                            });
                        }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(if done {
                            "Mark as Not Done"
                        } else {
                            "Mark as Done"
                        })
                        .on_click(move |_, _, cx| {
                            done_view.update(cx, |this, cx| {
                                let ids = this.selected.clone();
                                let result = this.store.change(|d| {
                                    for n in &mut d.notes {
                                        if ids.contains(&n.id) {
                                            n.done = !done;
                                        }
                                    }
                                    Ok(())
                                });
                                this.selected.clear();
                                this.report(result, "", cx);
                            });
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if expanded { "Collapse" } else { "Expand" }).on_click(
                            move |_, _, cx| {
                                expand_view.update(cx, |this, cx| {
                                    if !this.collapsed.insert(id) {
                                        this.collapsed.remove(&id);
                                    }
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .separator()
                    .item(PopupMenuItem::new("Edit").on_click(move |_, window, cx| {
                        edit_view
                            .update(cx, |this, cx| this.edit_note(id, edit.clone(), window, cx));
                    }))
                    .item(
                        PopupMenuItem::new("Merge Notes")
                            .action(Box::new(MergeNotes))
                            .disabled(selected_count < 2)
                            .on_click(move |_, window, cx| {
                                merge_view
                                    .update(cx, |this, cx| this.merge(&MergeNotes, window, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Send to Previous App")
                            .action(Box::new(SendNotes))
                            .on_click(move |_, window, cx| {
                                send_view.update(cx, |this, cx| this.send(&SendNotes, window, cx));
                            }),
                    );
                let move_view = view.clone();
                let submenu = PopupMenu::build(window, cx, |menu, _, _| {
                    let mut menu = menu;
                    for section in &sections {
                        let move_view = move_view.clone();
                        let section_id = section.id;
                        menu = menu.item(PopupMenuItem::new(section.name.clone()).on_click(
                            move |_, _, cx| {
                                move_view.update(cx, |this, cx| {
                                    let ids = this.selected.clone();
                                    let result = this.store.change(|d| {
                                        for n in &mut d.notes {
                                            if ids.contains(&n.id) {
                                                n.section_id = section_id;
                                            }
                                        }
                                        Ok(())
                                    });
                                    this.report(result, "Notes moved.", cx);
                                });
                            },
                        ));
                    }
                    menu
                });
                menu = menu.item(PopupMenuItem::submenu("Move to", submenu));
                menu.separator()
                    .item(PopupMenuItem::new("Delete").on_click(move |_, _, cx| {
                        delete_view.update(cx, |this, cx| this.delete(cx));
                    }))
            })
    }
    fn edit_note(&mut self, id: Uuid, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing != Some(id)
            && (!self.composer.read(cx).value().trim().is_empty() || !self.pending.is_empty())
        {
            self.status = "Save or clear your draft before editing another note.".into();
            cx.notify();
            return;
        }
        self.editing = Some(id);
        self.composer_open = true;
        self.composer
            .update(cx, |input, cx| input.set_value(text, window, cx));
        window.focus(&self.composer.focus_handle(cx));
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity();
        let bounds = Bounds::centered(
            window.display(cx).map(|display| display.id()),
            size(px(480.), px(620.)),
            cx,
        );
        // Opening a GPUI window renders its first frame synchronously. Release
        // the notes entity's update before settings reads its preferences.
        cx.defer(move |cx| {
            if let Some(handle) = owner.read(cx).settings_window
                && handle
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
            {
                return;
            }
            let settings_owner = owner.clone();
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("OpenCopper Settings".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_background: WindowBackgroundAppearance::Transparent,
                    window_min_size: Some(size(px(380.), px(420.))),
                    app_id: Some("io.opencopper.app".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    #[cfg(windows)]
                    {
                        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                        if let Ok(handle) = HasWindowHandle::window_handle(window)
                            && let RawWindowHandle::Win32(handle) = handle.as_raw()
                            && let Err(error) = Native::set_panel_owner(handle.hwnd.get())
                        {
                            log::warn!(
                                "Could not associate settings with the notes window: {error:#}"
                            );
                        }
                    }
                    let view = cx.new(|cx| settings::SettingsWindow::new(settings_owner, cx));
                    window.focus(&view.read(cx).focus);
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            owner.update(cx, |this, cx| match result {
                Ok(handle) => this.settings_window = Some(handle),
                Err(error) => this.report(Err(error), "", cx),
            });
        });
    }
}
#[cfg(windows)]
fn bind_native_window(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        Native::bind_window(handle.hwnd.get());
    }
}
fn draft_placeholder(store: &Store) -> String {
    let section = store
        .data
        .sections
        .iter()
        .find(|s| s.id == store.data.settings.active_section)
        .map(|s| s.name.as_str())
        .unwrap_or("Inbox");
    format!("Add a note or a prompt ({section})")
}
fn this_path(store: &Store, id: &str) -> Option<PathBuf> {
    store.attachment_path(id).ok()
}
fn open_path(path: &std::path::Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            core::{PCWSTR, w},
        };
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let target = if [
            "exe", "com", "bat", "cmd", "ps1", "vbs", "js", "msi", "scr", "lnk", "hta",
        ]
        .contains(&ext.as_str())
        {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        let wide: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        anyhow::ensure!(result.0 as usize > 32, "Windows could not open this file");
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}
impl Render for Copper {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = self.store.data.sections.clone();
        let notes = self.visible(cx);
        let mut elements = Vec::new();
        let mut index = 0;
        for section in &sections {
            let id = section.id;
            elements.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mt_3()
                    .mb_1()
                    .px_2()
                    .child(
                        button(("section-heading", index), section.name.to_uppercase())
                            .text_size(px(9.))
                            .text_color(rgb(MUTED))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let result = this.store.change(|d| {
                                    d.settings.active_section = id;
                                    Ok(())
                                });
                                this.all = true;
                                let placeholder = draft_placeholder(&this.store);
                                this.composer.update(cx, |input, cx| {
                                    input.set_placeholder(placeholder, window, cx)
                                });
                                this.report(result, "", cx);
                            })),
                    )
                    .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                    .into_any_element(),
            );
            index += 1;
            for &note_index in notes.get(&id).into_iter().flatten() {
                let note = self.store.data.notes[note_index].clone();
                elements.push(self.note(note, index, window, cx).into_any_element());
                index += 1;
            }
        }
        let composer_open = self.composer_open
            || self.editing.is_some()
            || !self.pending.is_empty()
            || !self.composer.read(cx).value().is_empty();
        let now = Instant::now();
        let composer_progress = self.composer_motion.update(
            if composer_open { 1. } else { 0. },
            self.animations,
            now,
            window,
        );
        let drawing_progress = self.drawing_motion.update(
            if self.drawing_open { 1. } else { 0. },
            self.animations,
            now,
            window,
        );
        let live_note_ids: HashSet<_> = self.store.data.notes.iter().map(|note| note.id).collect();
        self.note_motion.retain(|id, _| live_note_ids.contains(id));
        let view = cx.entity();
        let pin = self.store.data.settings.always_on_top;
        let show_done = self.show_done;
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(if window.is_maximized() { 0. } else { 30. }))
            // Keep the outline one physical pixel on every display scale.
            .border(px(1. / window.scale_factor()))
            .border_color(rgb(WINDOW_BORDER))
            .overflow_hidden()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .text_size(px(13.))
            .font_family("Segoe UI")
            .key_context("Copper")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::send))
            .on_action(cx.listener(Self::merge))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::focus_composer))
            .on_action(cx.listener(Self::escape))
            .child(
                div()
                    .id("window-header")
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .pt(px(14.))
                    .pb(px(14.))
                    .on_mouse_down(MouseButton::Left, drag_window)
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .pl(px(10.))
                            .h(px(30.))
                            .bg(rgb(CARD))
                            .rounded(px(15.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(chrome_icon(ChromeIcon::Search))
                            .child(
                                Input::new(&self.search)
                                    .appearance(false)
                                    .px_0()
                                    .py_0()
                                    .text_size(px(13.))
                                    .min_h(px(30.))
                                    .max_h(px(30.)),
                            ),
                    )
                    .child(
                        div()
                            .id("settings")
                            .tooltip(|window, cx| Tooltip::new("Settings").build(window, cx))
                            .cursor_pointer()
                            .child(chrome_icon(ChromeIcon::Settings))
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(CARD))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .hover(|style| style.bg(rgb(0xd5dade)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .relative()
                            .bg(rgb(CARD))
                            .rounded(px(15.))
                            .overflow_hidden()
                            .child(window_controls_hover())
                            .child(window_control(
                                "minimize",
                                ChromeIcon::Minimize,
                                WindowAction::Minimize,
                            ))
                            .child(window_control(
                                "maximize",
                                if window.is_maximized() {
                                    ChromeIcon::Restore
                                } else {
                                    ChromeIcon::Maximize
                                },
                                WindowAction::ToggleMaximize,
                            ))
                            .child(window_control(
                                "close",
                                ChromeIcon::Close,
                                WindowAction::Close,
                            )),
                    )
                    .context_menu(move |menu, _, _| {
                        let settings_view = view.clone();
                        let section_view = view.clone();
                        let done_view = view.clone();
                        let clipboard_view = view.clone();
                        let pin_view = view.clone();
                        let hide_view = view.clone();
                        menu.item(
                            PopupMenuItem::new("Settings").on_click(move |_, window, cx| {
                                settings_view.update(cx, |this, cx| {
                                    this.open_settings(window, cx);
                                });
                            }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("New section").on_click(move |_, window, cx| {
                                section_view.update(cx, |this, cx| {
                                    this.section_open = true;
                                    window.focus(&this.section_name.focus_handle(cx));
                                    cx.notify();
                                });
                            }),
                        )
                        .item(
                            PopupMenuItem::new("Show completed notes")
                                .checked(show_done)
                                .on_click(move |_, _, cx| {
                                    done_view.update(cx, |this, cx| {
                                        this.show_done = !this.show_done;
                                        this.selected.clear();
                                        cx.notify();
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new("Capture clipboard").on_click(move |_, _, cx| {
                                clipboard_view.update(cx, |this, cx| this.capture_clipboard(cx));
                            }),
                        )
                        .separator()
                        .item(PopupMenuItem::new("Always on Top").checked(pin).on_click(
                            move |_, _, cx| {
                                pin_view.update(cx, |this, cx| {
                                    let result = this.store.change(|d| {
                                        d.settings.always_on_top = !pin;
                                        Ok(())
                                    });
                                    if result.is_ok() {
                                        this.native.pin(!pin);
                                    }
                                    this.report(result, "", cx);
                                });
                            },
                        ))
                        .separator()
                        .item(PopupMenuItem::new("Hide Window").on_click(move |_, _, cx| {
                            hide_view.update(cx, |this, _| this.native.hide());
                        }))
                        .menu("Quit OpenCopper", Box::new(Quit))
                    }),
            )
            .when(self.section_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .pb_3()
                        .child(Input::new(&self.section_name))
                        .child(button("save-section", "Add").on_click(cx.listener(
                            |this, _, window, cx| {
                                let name = this.section_name.read(cx).value().to_string();
                                let result = this.store.section(name);
                                if result.is_ok() {
                                    this.section_open = false;
                                    this.all = true;
                                    let placeholder = draft_placeholder(&this.store);
                                    this.composer.update(cx, |input, cx| {
                                        input.set_placeholder(placeholder, window, cx)
                                    });
                                    this.section_name
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                }
                                this.report(result, "Section created.", cx);
                            },
                        ))),
                )
            })
            .child(
                div()
                    .id("notes")
                    .flex_1()
                    .min_h_0()
                    .px(px(14.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .overflow_y_scroll()
                    .when(drawing_progress > 0., |el| {
                        el.child(
                            self.drawing(cx)
                                .opacity(drawing_progress)
                                .relative()
                                .top(px(6. * (1. - drawing_progress))),
                        )
                    })
                    .when(drawing_progress == 0., |el| el.children(elements)),
            )
            .when(!self.status.is_empty(), |el| {
                el.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0xdce2e6))
                        .text_size(px(10.))
                        .child(self.status.clone()),
                )
            })
            .when(!self.drawing_open, |el| {
                el.child(
                    div()
                        .mx(px(14.))
                        .mb(px(12.))
                        .p(px(10.))
                        .bg(rgb(CARD))
                        .border_1()
                        .border_color(rgb(0xeef0f1))
                        .rounded(px(18.))
                        .min_h(px(60.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap_1()
                                .child(
                                    div()
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .mt(px(7.))
                                        .mx(px(3.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(MUTED)),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.composer)
                                            .appearance(false)
                                            .text_size(px(13.))
                                            .px(px(5.))
                                            .py(px(3.)),
                                    ),
                                ),
                        )
                        .when(
                            self.editing.is_some()
                                || !self.pending.is_empty()
                                || !self.composer.read(cx).value().is_empty(),
                            |el| {
                                el.child(
                                    button("clear-draft", "Clear draft")
                                        .text_color(rgb(MUTED))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.editing = None;
                                            this.composer_open = false;
                                            this.pending.clear();
                                            this.composer.update(cx, |input, cx| {
                                                input.set_value("", window, cx)
                                            });
                                            window.focus(&this.focus);
                                            cx.notify();
                                        })),
                                )
                            },
                        )
                        .children(self.pending.iter().map(|a| {
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(ACCENT))
                                .child(format!("↗ {}", a.name))
                        }))
                        .when(composer_progress > 0., |el| {
                            el.child(
                                div()
                                    .h(px(28. * composer_progress))
                                    .min_h_0()
                                    .overflow_hidden()
                                    .opacity(composer_progress)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pt_1()
                                    .child(
                                        button("attach", "+ File").text_color(rgb(MUTED)).on_click(
                                            cx.listener(|this, _, _, cx| this.attach(cx)),
                                        ),
                                    )
                                    .child(
                                        button("sketch", "⌁ Sketch")
                                            .text_color(rgb(MUTED))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sketch = Sketch::default();
                                                this.drawing_open = true;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        button("save", "Save ↵")
                                            .bg(rgb(INK))
                                            .text_color(rgb(CARD))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save(&SaveNote, window, cx)
                                            })),
                                    ),
                            )
                        }),
                )
            })
    }
}
fn main() {
    if Native::run_capture_helper() {
        return;
    }
    let directory = std::env::var_os("OPENCOPPER_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("io", "OpenCopper", "OpenCopper")
                .map(|p| p.data_local_dir().to_owned())
        })
        .expect("No local data directory");
    init_logging(&directory);
    log_startup();
    let smoke_test = std::env::var("OPENCOPPER_SMOKE_TEST").as_deref() == Ok("1");
    let store = match Store::open(directory) {
        Ok(s) => s,
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("OpenCopper could not load your notes")
                .set_description(e.to_string())
                .set_level(rfd::MessageLevel::Error)
                .show();
            return;
        }
    };
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(store.directory.join("instance.lock"))
        .expect("Could not open instance lock");
    if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
        rfd::MessageDialog::new()
            .set_title("OpenCopper is already running")
            .set_description("Press Ctrl+Alt+Space or click the tray icon to open it.")
            .show();
        return;
    }
    Application::new().run(move |cx| {
        let _instance_lock = lock;
        cx.set_global(InstanceLock(_instance_lock));
        gpui_component::init(cx);
        Theme::change(ThemeMode::Light, None, cx);
        let theme = Theme::global_mut(cx);
        theme.font_family = "Segoe UI".into();
        theme.font_size = px(14.);
        theme.background = transparent_black();
        theme.foreground = rgb(INK).into();
        theme.input = rgb(CARD).into();
        theme.border = rgb(LINE).into();
        theme.muted_foreground = rgb(MUTED).into();
        theme.ring = rgb(ACCENT).into();
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([
            KeyBinding::new(
                "ctrl-home",
                gpui_component::input::MoveToStart,
                Some("Input"),
            ),
            KeyBinding::new("ctrl-end", gpui_component::input::MoveToEnd, Some("Input")),
            KeyBinding::new(
                "ctrl-shift-home",
                gpui_component::input::SelectToStart,
                Some("Input"),
            ),
            KeyBinding::new(
                "ctrl-shift-end",
                gpui_component::input::SelectToEnd,
                Some("Input"),
            ),
        ]);
        cx.bind_keys([
            KeyBinding::new("ctrl-enter", SaveNote, Some("Copper")),
            KeyBinding::new("ctrl-c", CopyNotes, Some("Copper && !Input")),
            KeyBinding::new("ctrl-enter", SendNotes, Some("Copper && !Input")),
            KeyBinding::new("ctrl-m", MergeNotes, Some("Copper && !Input")),
            KeyBinding::new("ctrl-k", FocusSearch, Some("Copper")),
            KeyBinding::new("ctrl-n", FocusComposer, Some("Copper")),
            KeyBinding::new("escape", Escape, Some("Copper")),
            KeyBinding::new("escape", Escape, Some("Settings")),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let bounds = Bounds::centered(None, size(px(360.), px(640.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("OpenCopper".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(320.), px(500.))),
                app_id: Some("io.opencopper.app".into()),
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(windows)]
                window.on_window_should_close(cx, |_, _| {
                    opencopper::native::Native::hide_current();
                    false
                });
                let view = cx.new(|cx| Copper::new(store, window, cx));
                window.focus(&view.read(cx).focus);
                if smoke_test {
                    window.on_next_frame(|window, cx| {
                        window.on_next_frame(|_, cx| {
                            // The first paint has completed, including font layout and GPU rendering.
                            log::info!("PASS: OpenCopper created and rendered its native window.");
                            cx.quit();
                        });
                        cx.refresh_windows();
                    });
                }
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .unwrap_or_else(|error| {
            log::error!("Could not create the native window: {error:#}");
            rfd::MessageDialog::new()
                .set_title("OpenCopper could not open its window")
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
            std::process::exit(1);
        });
        cx.activate(true);
    });
}
fn init_logging(directory: &std::path::Path) {
    let mut logger =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    #[cfg(windows)]
    if std::fs::create_dir_all(directory).is_ok()
        && let Ok(file) = std::fs::File::create(directory.join("startup.log"))
    {
        logger.target(env_logger::Target::Pipe(Box::new(file)));
    }
    #[cfg(not(windows))]
    let _ = directory;
    logger.init();
    std::panic::set_hook(Box::new(|info| {
        log::error!("Unhandled panic: {info}");
        log::logger().flush();
    }));
}
fn log_startup() {
    // The log contains framework startup diagnostics, never note text.
    log::info!("OpenCopper {} starting.", env!("CARGO_PKG_VERSION"));
}
struct InstanceLock(#[allow(dead_code)] std::fs::File);
impl Global for InstanceLock {}
