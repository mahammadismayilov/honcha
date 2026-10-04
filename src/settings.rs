use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Shortcuts,
}

pub(super) struct SettingsWindow {
    owner: Entity<Copper>,
    pub(super) focus: FocusHandle,
    tab: Tab,
    notice: String,
    _subscription: Subscription,
}

impl SettingsWindow {
    pub(super) fn new(owner: Entity<Copper>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&owner, |_, _, cx| cx.notify());
        Self {
            owner,
            focus: cx.focus_handle(),
            tab: Tab::General,
            notice: String::new(),
            _subscription: subscription,
        }
    }

    fn update_owner(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Copper, &mut Context<Copper>),
    ) {
        self.notice = self.owner.update(cx, |owner, cx| {
            owner.status.clear();
            change(owner, cx);
            owner.status.clone()
        });
        cx.notify();
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        description: &'static str,
        enabled: bool,
        change: fn(&mut Copper, &mut Context<Copper>),
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(description),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .w(px(34.))
                    .h(px(20.))
                    .p(px(3.))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(if enabled { ACCENT } else { 0xc5cbd0 }))
                    .when(enabled, |el| el.justify_end())
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.8))
                    .child(div().size(px(14.)).rounded_full().bg(rgb(0xffffff)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_owner(cx, change);
                    })),
            )
    }

    fn general(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = &self.owner.read(cx).store.data.settings;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(group("Window").child(self.toggle(
                "pin",
                "Always on top",
                "Keep your notes above other windows.",
                settings.always_on_top,
                |owner, cx| {
                    let enabled = !owner.store.data.settings.always_on_top;
                    let result = owner.store.change(|data| {
                        data.settings.always_on_top = enabled;
                        Ok(())
                    });
                    if result.is_ok() {
                        owner.native.pin(enabled);
                    }
                    owner.report(result, "Preference saved.", cx);
                },
                cx,
            )))
            .child(
                group("Capture shortcuts")
                    .child(self.toggle(
                        "double-shift",
                        "Double-tap Left Shift",
                        "Capture selected text from another app.",
                        settings.double_shift,
                        |owner, cx| {
                            let result = owner.store.change(|data| {
                                data.settings.double_shift = !data.settings.double_shift;
                                Ok(())
                            });
                            if result.is_ok() {
                                owner.native.gestures(&owner.store.data.settings);
                            }
                            owner.report(result, "Shortcut preference saved.", cx);
                        },
                        cx,
                    ))
                    .child(divider())
                    .child(self.toggle(
                        "right-shift",
                        "Double-tap Right Shift",
                        "Show or hide your notes window.",
                        settings.right_shift_toggle,
                        |owner, cx| {
                            let result = owner.store.change(|data| {
                                data.settings.right_shift_toggle =
                                    !data.settings.right_shift_toggle;
                                Ok(())
                            });
                            if result.is_ok() {
                                owner.native.gestures(&owner.store.data.settings);
                            }
                            owner.report(result, "Shortcut preference saved.", cx);
                        },
                        cx,
                    )),
            )
            .child(
                group("Backups")
                    .child(
                        div()
                            .pt_2()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("Notes stay on this device. Backups include attachments."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .pt_3()
                            .child(button("export", "Export backup").bg(rgb(BG)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.update_owner(cx, |owner, cx| owner.export(cx));
                                }),
                            ))
                            .child(button("import", "Restore backup").bg(rgb(BG)).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.update_owner(cx, |owner, cx| owner.import(cx));
                                }),
                            ))
                            .child(
                                button("data-folder", "Open data folder")
                                    .bg(rgb(BG))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.update_owner(cx, |owner, cx| {
                                            let result = open_path(&owner.store.directory);
                                            owner.report(result, "", cx);
                                        });
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child("Changes are saved automatically. No account or telemetry."),
            )
    }

    fn shortcuts(&self) -> impl IntoElement {
        let entries = [
            ("Capture selected text", "Ctrl + Shift + Space"),
            ("Show notes", "Ctrl + Alt + Space"),
            ("Save draft / send selection", "Ctrl + Enter"),
            ("Copy selected notes", "Ctrl + C"),
            ("Merge selected notes", "Ctrl + M"),
            ("Search notes", "Ctrl + K"),
            ("New note", "Ctrl + N"),
            ("Dismiss / hide notes", "Esc"),
        ];
        div().flex().flex_col().gap_4()
            .child(group("Keyboard shortcuts").children(entries.into_iter().map(|(label, keys)| {
                div().flex().items_center().justify_between().gap_3().py_3()
                    .child(div().flex_1().child(label))
                    .child(div().flex_shrink_0().px_2().py_1().rounded_md().bg(rgb(BG))
                        .text_size(px(11.)).text_color(rgb(MUTED)).child(keys))
            })))
            .child(div().text_size(px(11.)).text_color(rgb(MUTED))
                .child("Double-tap Shift gestures can be enabled in General. Left captures; right toggles the notes window."))
    }
}

fn group(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .px_4()
        .py_3()
        .rounded(px(16.))
        .bg(rgb(CARD))
        .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(title))
}

fn divider() -> Div {
    div().h(px(1.)).bg(rgb(LINE)).flex_shrink_0()
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(if window.is_maximized() { 0. } else { 30. }))
            .border(px(1. / window.scale_factor()))
            .border_color(rgb(WINDOW_BORDER))
            .overflow_hidden()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .text_size(px(13.))
            .font_family("Segoe UI")
            .key_context("Settings")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &Escape, window, _| window.remove_window()))
            .child(
                div()
                    .id("settings-header")
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .on_mouse_down(MouseButton::Left, drag_window)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(chrome_icon(ChromeIcon::Settings))
                            .child(div().text_size(px(20.)).child("Settings")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .relative()
                            .bg(rgb(CARD))
                            .rounded(px(15.))
                            .overflow_hidden()
                            .child(window_controls_hover())
                            .child(window_control(
                                "settings-minimize",
                                ChromeIcon::Minimize,
                                WindowAction::Minimize,
                            ))
                            .child(window_control(
                                "settings-maximize",
                                if window.is_maximized() {
                                    ChromeIcon::Restore
                                } else {
                                    ChromeIcon::Maximize
                                },
                                WindowAction::ToggleMaximize,
                            ))
                            .child(window_control(
                                "settings-close",
                                ChromeIcon::Close,
                                WindowAction::Close,
                            )),
                    ),
            )
            .child(
                div().flex().flex_shrink_0().gap_2().px_6().pb_4().children(
                    [(Tab::General, "General"), (Tab::Shortcuts, "Shortcuts")]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (tab, label))| {
                            button(("settings-tab", index), label)
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(rgb(if self.tab == tab { INK } else { MUTED }))
                                .when(self.tab == tab, |el| el.bg(rgb(CARD)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.tab = tab;
                                    cx.notify();
                                }))
                        }),
                ),
            )
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .pb_5()
                    .child(if self.tab == Tab::General {
                        self.general(cx).into_any_element()
                    } else {
                        self.shortcuts().into_any_element()
                    }),
            )
            .when(!self.notice.is_empty(), |el| {
                el.child(
                    div()
                        .mx_6()
                        .mb_4()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(self.notice.clone()),
                )
            })
    }
}
