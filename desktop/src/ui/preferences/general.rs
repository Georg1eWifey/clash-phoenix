use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
};

use super::{
    InputKey, Preferences,
    fields::{self, Choice},
    model::{self, HOTKEYS},
    widgets::{field_error, list, list_item, mono, reset_button, row, section},
};
use crate::{
    feat,
    ui::{
        kit,
        locale::{t, tr_dynamic},
        style,
    },
};

impl Preferences {
    pub(in crate::ui) fn controls(&self, window: &Window, cx: &mut Context<Self>) -> super::Controls {
        if self.needs_sync {
            cx.defer_in(window, |this, window, cx| this.sync_widgets(window, cx));
        }
        let copy = Button::new("copy-env")
            .small()
            .ghost()
            .size(px(28.))
            .rounded_full()
            .p_0()
            .tooltip(t!("shared.actions.copy"))
            .when_else(
                self.jobs.copy_env.busy(),
                |button| kit::loading_ghost_button(button, cx),
                |button| {
                    button.child(kit::material(
                        "ContentCopyRounded",
                        18.,
                        cx.theme().foreground.opacity(0.75),
                    ))
                },
            )
            .on_click(cx.listener(|this, _, _, cx| {
                let copied = t!("shared.feedback.notifications.common.copySuccess");
                Self::run_action(&this.jobs.copy_env, feat::copy_clash_env(), Some(copied), cx);
            }));
        let select = |choice: Choice, width: f32| {
            self.select_state(choice).map_or_else(
                || div().into_any_element(),
                |state| {
                    let enabled = self.loaded && !self.is_pending(choice.key);
                    crate::ui::settings::select(state, width, enabled, cx).into_any_element()
                },
            )
        };
        super::Controls {
            language: select(fields::LANGUAGE, 110.),
            start_page: select(fields::START_PAGE, 140.),
            logo: select(fields::LOGO_ACTION, 140.),
            env: select(fields::ENV_TYPE, 140.),
            #[cfg(not(target_os = "linux"))]
            tray: Some(select(fields::TRAY_EVENT, 140.)),
            #[cfg(target_os = "linux")]
            tray: None,
            auto_launch: self.switch(fields::AUTO_LAUNCH, cx),
            silent_start: self.switch(fields::SILENT_START, cx),
            start_without_proxy: self.switch(fields::START_WITHOUT_PROXY, cx),
            theme: self.scheme_name(),
            copy,
            script: self.script_control(cx),
        }
    }

    fn script_control(&self, cx: &Context<Self>) -> Div {
        let script = self.startup_script();
        let picking = self.jobs.script.busy();
        let blocked = picking || self.is_pending("startup_script");
        let accent = cx.theme().primary;
        kit::row()
            .gap_0()
            .min_w_0()
            .max_w(px(230.))
            .when(!script.is_empty(), |row| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(model::display_file_name(script)),
                )
            })
            .child(
                kit::button(
                    "startup-script-browse",
                    t!("settings.components.verge.basic.actions.browse").to_uppercase(),
                )
                .ghost()
                .text_color(accent)
                .text_size(px(14.))
                .min_w(px(64.))
                .px(px(2.))
                .disabled(!self.loaded || blocked)
                .when(picking, kit::loading_button)
                .on_click(cx.listener(|this, _, _, cx| this.browse_startup_script(cx))),
            )
            .when(!script.is_empty(), |row| {
                row.child(
                    kit::button("startup-script-clear", t!("shared.actions.clear").to_uppercase())
                        .ghost()
                        .text_color(accent)
                        .disabled(blocked)
                        .on_click(cx.listener(|this, _, _, cx| this.set_startup_script("", cx))),
                )
            })
    }

    pub(super) fn render_misc(&self, cx: &Context<Self>) -> Div {
        let logs = kit::button("open-logs", t!("settings.modals.webUI.actions.openUrl"))
            .when_else(self.jobs.logs.busy(), kit::loading_button, |button| {
                button.icon(IconName::ExternalLink)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                Self::run_action(&this.jobs.logs, async { feat::open_logs_dir() }, None, cx);
            }));
        kit::column()
            .child(
                section(t!("settings.page.sections.logging"), None, cx)
                    .children(self.rows(fields::LOGGING, cx))
                    .child(row(
                        t!("settings.components.verge.advanced.fields.openLogsDir"),
                        None,
                        logs,
                        cx,
                    )),
            )
            .child(section(t!("settings.modals.misc.title"), None, cx).children(self.rows(fields::BEHAVIOR, cx)))
            .child(
                section(t!("settings.modals.misc.fields.defaultLatencyTest"), None, cx)
                    .children(self.rows(fields::LATENCY, cx)),
            )
            .child(
                section(t!("settings.modals.misc.fields.speedTest"), None, cx).children(self.rows(fields::SPEED, cx)),
            )
            .child(self.tests_section(cx))
    }

    pub(super) fn lightweight_section(&self, cx: &Context<Self>) -> Div {
        let enter = kit::button("enter-lightweight", t!("settings.modals.liteMode.actions.enter"))
            .when(self.jobs.lightweight.busy(), kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| {
                let work = crate::core::lightweight::request_lightweight_mode();
                Self::run_action(&this.jobs.lightweight, work, None, cx);
            }));
        section(
            t!("settings.modals.liteMode.title"),
            Some(t!("settings.components.verge.advanced.tooltips.liteMode")),
            cx,
        )
        .children(self.rows(fields::LIGHTWEIGHT, cx))
        .child(row(t!("settings.modals.liteMode.actions.enterNow"), None, enter, cx))
    }

    // MARK: Website tests

    fn tests_section(&self, cx: &Context<Self>) -> Div {
        let tests = model::tests(self.draft());
        let items = tests.iter().enumerate().map(|(ix, item)| {
            let url = item.url.clone().unwrap_or_default().to_string();
            let text = kit::column()
                .gap_0()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(item.name.clone().unwrap_or_default().to_string()),
                )
                .child(kit::muted(url, cx).truncate());
            let [up, down] = move_buttons("test", ix, tests.len(), cx);
            list_item(
                vec![
                    text.into_any_element(),
                    up.on_click(cx.listener(move |this, _, _, cx| this.move_test(ix, true, cx)))
                        .into_any_element(),
                    down.on_click(cx.listener(move |this, _, _, cx| this.move_test(ix, false, cx)))
                        .into_any_element(),
                    kit::button(("test-edit", ix), t!("shared.actions.edit"))
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| this.open_test_form(Some(ix), window, cx)))
                        .into_any_element(),
                    delete_button(("test-delete", ix), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_test(ix, cx)))
                        .into_any_element(),
                ],
                cx,
            )
        });
        let actions = kit::row()
            .child(
                kit::button("test-new", t!("shared.actions.new"))
                    .icon(IconName::Plus)
                    .disabled(!self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.open_test_form(None, window, cx))),
            )
            .child(
                reset_button("test-reset")
                    .disabled(!self.loaded)
                    .on_click(cx.listener(|this, _, _, cx| this.reset_tests(cx))),
            );
        section(
            t!("home.page.settings.cards.tests"),
            Some(t!("tests.page.description")),
            cx,
        )
        .child(
            list(cx)
                .child(actions)
                .when(self.test_form_open, |el| el.child(self.test_form(cx)))
                .children(items),
        )
    }

    fn test_form(&self, cx: &Context<Self>) -> Div {
        let title = if self.test_editing.is_some() {
            t!("tests.modals.test.title.edit")
        } else {
            t!("tests.modals.test.title.create")
        };
        kit::column()
            .gap_2()
            .p_3()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(cx.theme().primary.opacity(0.4))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .children(
                [InputKey::TestName, InputKey::TestUrl, InputKey::TestIcon]
                    .map(|key| self.text_input(key, None, None, cx)),
            )
            .children(self.test_error.clone().map(|error| field_error(error, cx)))
            .child(
                kit::row()
                    .justify_end()
                    .child(
                        kit::button("test-cancel", t!("shared.actions.cancel"))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.close_test_form(cx))),
                    )
                    .child(
                        kit::button("test-save", t!("shared.actions.save"))
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.submit_test(cx))),
                    ),
            )
    }

    // MARK: Hotkeys

    pub(super) fn hotkey_section(&self, cx: &Context<Self>) -> Div {
        let (map, _) = model::parse_hotkeys_list(self.draft().hotkeys.as_deref());
        let pending = self.is_pending("hotkeys");
        let enabled = fields::GLOBAL_HOTKEY.value(self.draft()) && !pending;
        let global = kit::row()
            .child(
                kit::button("hotkeys-clear-all", t!("shared.actions.clear"))
                    .ghost()
                    .disabled(!self.loaded || map.is_empty() || pending)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_all_hotkeys(cx))),
            )
            .child(self.switch(fields::GLOBAL_HOTKEY, cx));
        let hotkeys = HOTKEYS.iter().enumerate().map(|(ix, &(func, label))| {
            let combo = map.get(func).map_or("", String::as_str);
            let clear = kit::icon_button(("hotkey-clear", ix), IconName::Close, t!("shared.actions.clear"), cx)
                .disabled(combo.is_empty() || !enabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_hotkey(func, String::new(), cx);
                    cx.notify();
                }));
            let control = kit::row()
                .child(self.hotkey_recorder(ix, func, combo, enabled, cx))
                .child(clear);
            row(tr_dynamic(label), None, control, cx)
        });
        section(t!("settings.modals.hotkey.title"), None, cx)
            .child(row(t!("settings.modals.hotkey.toggles.enableGlobal"), None, global, cx))
            .children(self.rows(fields::HOTKEY_OPTIONS, cx))
            .children(hotkeys)
    }

    fn hotkey_recorder(
        &self,
        ix: usize,
        func: &'static str,
        combo: &str,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let accent = theme.primary;
        let recording = self.recording == Some(func);
        let text = if recording {
            t!("settings.modals.hotkey.messages.recording")
        } else if combo.is_empty() {
            t!("settings.modals.hotkey.messages.unset")
        } else {
            combo.replace('+', " + ").into()
        };
        kit::row()
            .id(("hotkey", ix))
            .w(px(250.))
            .h(px(28.))
            .px_2()
            .rounded(px(style::RADIUS_SM))
            .border_1()
            .border_color(if recording { accent } else { theme.border })
            .when(recording, |el| el.bg(accent.opacity(0.08)))
            .when(enabled && self.loaded, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_color(accent))
                    .on_click(cx.listener(move |this, _, window, cx| this.start_recording(func, window, cx)))
            })
            .text_color(if combo.is_empty() || recording {
                theme.muted_foreground
            } else {
                theme.foreground
            })
            .child(mono(text, cx).truncate())
            .into_any_element()
    }

    // MARK: Web dashboards

    pub(super) fn web_ui_section(&self, cx: &Context<Self>) -> Div {
        let accent = cx.theme().primary;
        let editing = self.web_ui_editing;
        let items = model::web_uis(self.draft()).into_iter().enumerate().map(|(ix, url)| {
            let segments = model::split_web_ui_segments(&url)
                .into_iter()
                .map(|(text, placeholder)| {
                    div()
                        .when(placeholder, |el| el.text_color(accent))
                        .child(text.to_owned())
                });
            list_item(
                vec![
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(style::TEXT_SM))
                        .whitespace_nowrap()
                        .children(segments)
                        .into_any_element(),
                    kit::icon_button(
                        ("web-ui-open", ix),
                        IconName::ExternalLink,
                        t!("settings.modals.webUI.actions.openUrl"),
                        cx,
                    )
                    .disabled(self.jobs.web_ui.busy())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_web_ui(ix, cx)))
                    .into_any_element(),
                    kit::button(("web-ui-edit", ix), t!("shared.actions.edit"))
                        .ghost()
                        .disabled(editing == Some(ix))
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_web_ui(Some(ix), window, cx)))
                        .into_any_element(),
                    delete_button(("web-ui-delete", ix), cx)
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_web_ui(ix, cx)))
                        .into_any_element(),
                ],
                cx,
            )
        });
        let submit = if editing.is_some() {
            t!("shared.actions.save")
        } else {
            t!("shared.actions.new")
        };
        let form = kit::row()
            .w_full()
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.text_input(InputKey::WebUi, None, None, cx)),
            )
            .child(
                kit::button("web-ui-submit", submit)
                    .primary()
                    .disabled(!self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_web_ui(window, cx))),
            )
            .when(editing.is_some(), |el| {
                el.child(
                    kit::button("web-ui-cancel", t!("shared.actions.cancel"))
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.edit_web_ui(None, window, cx))),
                )
            });
        section(
            t!("settings.modals.webUI.title"),
            Some(t!("settings.modals.webUI.messages.supportedPlaceholders")),
            cx,
        )
        .child(
            list(cx)
                .children(items)
                .child(form)
                .children(self.web_ui_error.clone().map(|error| field_error(error, cx)))
                .child(
                    kit::row().justify_end().child(
                        reset_button("web-ui-reset")
                            .disabled(!self.loaded)
                            .on_click(cx.listener(|this, _, _, cx| this.reset_web_uis(cx))),
                    ),
                ),
        )
    }
}

fn delete_button(id: (&'static str, usize), cx: &gpui::App) -> Button {
    kit::icon_button(id, IconName::Delete, t!("shared.actions.delete"), cx)
}

/// Up and down buttons of entry `ix`, disabled at the ends of the list.
pub(super) fn move_buttons(list: &'static str, ix: usize, len: usize, cx: &gpui::App) -> [Button; 2] {
    [
        (true, IconName::ArrowUp, t!("home.page.settings.moveUp")),
        (false, IconName::ArrowDown, t!("home.page.settings.moveDown")),
    ]
    .map(|(up, icon, label)| {
        kit::icon_button(gpui::SharedString::from(format!("{list}-{ix}-{up}")), icon, label, cx)
            .disabled(model::neighbour(ix, up, len).is_none())
    })
}
