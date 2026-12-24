use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
};

use crate::{cmd, ui::kit};

use super::{
    Preferences,
    fields::{Choice, InputKey, Toggle},
    model::{
        HOTKEY_FUNCTIONS, MAX_DELAY_INTERVAL_MINUTES, MAX_HOVER_DELAY_MS, MAX_LIGHTWEIGHT_MINUTES,
        MIN_DELAY_INTERVAL_MINUTES, MIN_LIGHTWEIGHT_MINUTES, display_file_name, split_web_ui_segments,
    },
    widgets::{list_item, mono, row, section, stacked},
};

impl Preferences {
    pub(in crate::ui) fn controls(&self, window: &gpui::Window, cx: &mut Context<Self>) -> super::Controls {
        if self.needs_sync {
            cx.defer_in(window, |this, window, cx| this.sync_widgets(window, cx));
        }
        let script = self.draft.startup_script.clone();
        let picking = self.busy.contains("startup_script_pick");
        let accent = cx.theme().primary;
        let script = kit::row()
            .gap_0()
            .min_w_0()
            .max_w(px(230.))
            .when(!script.is_empty(), |row| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(display_file_name(&script)),
                )
            })
            .child(
                kit::button(
                    "startup-script-browse",
                    kit::tr("settings.components.verge.basic.actions.browse", "Browse").to_uppercase(),
                )
                .ghost()
                .text_color(accent)
                .text_size(px(14.))
                .min_w(px(64.))
                .px(px(2.))
                .loading(picking)
                .disabled(!self.loaded || picking || self.is_pending("startup_script"))
                .on_click(cx.listener(|this, _, _, cx| this.browse_startup_script(cx))),
            )
            .when(!script.is_empty(), |row| {
                row.child(
                    kit::button(
                        "startup-script-clear",
                        kit::tr("shared.actions.clear", "Clear").to_uppercase(),
                    )
                    .ghost()
                    .text_color(accent)
                    .disabled(picking || self.is_pending("startup_script"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_startup_script(String::new(), cx))),
                )
            });
        let copy = Button::new("copy-env")
            .small()
            .ghost()
            .size(px(28.))
            .rounded_full()
            .p_0()
            .loading(self.busy.contains("copy_env"))
            .tooltip(kit::tr("shared.actions.copy", "Copy"))
            .child(kit::material(
                "ContentCopyRounded",
                18.,
                cx.theme().foreground.opacity(0.75),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.run_action(
                    "copy_env",
                    async { Ok(cmd::copy_clash_env().await?) },
                    Some(kit::tr("shared.feedback.notifications.common.copySuccess", "Copied")),
                    cx,
                );
            }));
        let select = |choice: Choice, width: f32| {
            let Some(state) = self.select_state(choice) else {
                return div().into_any_element();
            };
            crate::ui::settings::select(state, width, self.loaded && !self.is_pending(choice.key()), cx)
                .into_any_element()
        };
        super::Controls {
            language: select(Choice::Language, 110.),
            start_page: select(Choice::StartPage, 140.),
            logo: select(Choice::LogoAction, 140.),
            env: select(Choice::EnvType, 140.),
            #[cfg(not(target_os = "linux"))]
            tray: Some(select(Choice::TrayEvent, 140.)),
            #[cfg(target_os = "linux")]
            tray: None,
            auto_launch: self.switch(Toggle::AutoLaunch, cx),
            silent_start: self.switch(Toggle::SilentStart, cx),
            start_without_proxy: self.switch(Toggle::StartWithoutProxy, cx),
            theme: self.scheme_name(),
            copy,
            script,
        }
    }

    pub(super) fn render_misc(&self, cx: &Context<Self>) -> Div {
        kit::column()
            .gap(px(12.))
            .child(self.logging_section(cx))
            .child(self.behavior_section(cx))
            .child(self.latency_section(cx))
            .child(self.speed_section(cx))
            .child(self.tests_section(cx))
    }

    pub(super) fn lightweight_section(&self, cx: &Context<Self>) -> Div {
        let entering = self.busy.contains("enter_lightweight");
        let minutes = kit::tr("shared.units.minutes", "mins");
        section(
            kit::tr("settings.modals.liteMode.title", "LightWeight Mode Settings"),
            Some(kit::tr(
                "settings.components.verge.advanced.tooltips.liteMode",
                "Close the GUI and keep only the kernel running",
            )),
            cx,
        )
        .child(row(
            kit::tr(
                "settings.modals.liteMode.toggles.autoEnter",
                "Auto Enter LightWeight Mode",
            ),
            Some(kit::tr(
                "settings.modals.liteMode.tooltips.autoEnter",
                "Enable to automatically activate LightWeight Mode after the window is closed for a period of time",
            )),
            self.switch(Toggle::AutoLightweight, cx),
            cx,
        ))
        .when(self.draft.enable_auto_light_weight_mode, |el| {
            el.child(row(
                kit::tr(
                    "settings.modals.liteMode.fields.delay",
                    "Auto Enter LightWeight Mode Delay",
                ),
                Some(format!("{MIN_LIGHTWEIGHT_MINUTES}–{MAX_LIGHTWEIGHT_MINUTES} {minutes}")),
                self.text_input(InputKey::LightweightMinutes, Some(90.), Some(minutes.clone()), cx),
                cx,
            ))
        })
        .child(row(
            kit::tr(
                "settings.modals.liteMode.actions.enterNow",
                "Enter LightWeight Mode Now",
            ),
            None,
            kit::button(
                "enter-lightweight",
                kit::tr("settings.modals.liteMode.actions.enter", "Enter"),
            )
            .loading(entering)
            .disabled(entering)
            .on_click(cx.listener(|this, _, _, cx| {
                this.run_action(
                    "enter_lightweight",
                    async {
                        cmd::entry_lightweight_mode().await?;
                        Ok(())
                    },
                    None,
                    cx,
                );
            })),
            cx,
        ))
    }

    fn behavior_section(&self, cx: &Context<Self>) -> Div {
        section(kit::tr("settings.modals.misc.title", "Miscellaneous"), None, cx)
            .child(row(
                kit::tr("settings.modals.misc.fields.trafficHistory", "Record traffic history"),
                Some(kit::tr("connections.usage.privacy", "History lists visited sites and apps and stays on this PC for 30 days.")),
                self.switch(Toggle::TrafficHistory, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.modals.misc.fields.autoCloseConnections", "Auto Close Connections"),
                Some(kit::tr(
                    "settings.modals.misc.tooltips.autoCloseConnections",
                    "Terminate established connections when the proxy group selection changes",
                )),
                self.switch(Toggle::AutoCloseConnection, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.modals.misc.fields.autoSwitchSelectorGroup", "Auto Switch Select Group"),
                Some(kit::tr(
                    "settings.modals.misc.tooltips.autoSwitchSelectorGroup",
                    "In rule mode, selecting a node in a group that rule traffic flows through also switches the selector",
                )),
                self.switch(Toggle::AutoSwitchSelector, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.modals.misc.fields.enableBuiltinEnhanced", "Enable Builtin Enhanced"),
                Some(kit::tr(
                    "settings.modals.misc.tooltips.enableBuiltinEnhanced",
                    "Compatibility handling for the configuration file",
                )),
                self.switch(Toggle::BuiltinEnhanced, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.modals.misc.fields.autoCheckUpdate", "Auto Check Update"),
                None,
                self.switch(Toggle::AutoCheckUpdate, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.modals.misc.fields.proxyLayoutColumns", "Proxy Layout Columns"),
                None,
                self.select(Choice::ProxyColumns, 140.),
                cx,
            ))
    }

    pub(super) fn hover_settings(&self, cx: &Context<Self>) -> Div {
        let ms = kit::tr("shared.units.milliseconds", "ms");
        kit::column()
            .gap_0()
            .child(row(
                kit::tr(
                    "settings.components.verge.layout.fields.hoverNavigator",
                    "Hover Jump Navigator",
                ),
                Some(kit::tr(
                    "settings.components.verge.layout.tooltips.hoverNavigator",
                    "Automatically switch pages when hovering over the navigation",
                )),
                self.switch(Toggle::HoverJump, cx),
                cx,
            ))
            .when(self.draft.enable_hover_jump_navigator, |el| {
                el.child(row(
                    kit::tr(
                        "settings.components.verge.layout.fields.hoverNavigatorDelay",
                        "Hover Jump Navigator Delay",
                    ),
                    Some(format!("0–{MAX_HOVER_DELAY_MS} {ms}")),
                    self.text_input(InputKey::HoverDelay, Some(90.), Some(ms.clone()), cx),
                    cx,
                ))
            })
    }

    fn latency_section(&self, cx: &Context<Self>) -> Div {
        let ms = kit::tr("shared.units.milliseconds", "ms");
        let minutes = kit::tr("shared.units.minutes", "mins");
        section(
            kit::tr("settings.modals.misc.fields.defaultLatencyTest", "Latency Test"),
            None,
            cx,
        )
        .child(stacked(
            kit::tr("settings.modals.misc.fields.defaultLatencyTest", "Default Latency Test"),
            Some(kit::tr(
                "settings.modals.misc.tooltips.defaultLatencyTest",
                "Used for HTTP client request testing only and won't make a difference to config file",
            )),
            self.text_input(InputKey::LatencyUrl, None, None, cx),
            cx,
        ))
        .child(row(
            kit::tr(
                "settings.modals.misc.fields.defaultLatencyTimeout",
                "Default Latency Timeout",
            ),
            None,
            self.text_input(InputKey::LatencyTimeout, Some(90.), Some(ms), cx),
            cx,
        ))
        .child(row(
            kit::tr("settings.modals.misc.fields.latencyConcurrency", "Nodes Tested at Once"),
            Some(kit::tr(
                "settings.modals.misc.tooltips.latencyConcurrency",
                "Higher is faster. Lower it if good nodes time out when you test a whole group.",
            )),
            self.text_input(InputKey::LatencyConcurrency, Some(90.), None, cx),
            cx,
        ))
        .child(row(
            kit::tr("settings.modals.misc.fields.autoDelayDetection", "Auto Delay Detection"),
            Some(kit::tr(
                "settings.modals.misc.tooltips.autoDelayDetection",
                "Periodically test the current node latency in the background",
            )),
            self.switch(Toggle::AutoDelay, cx),
            cx,
        ))
        .when(self.draft.enable_auto_delay_detection, |el| {
            el.child(row(
                kit::tr(
                    "settings.modals.misc.fields.autoDelayDetectionInterval",
                    "Auto Delay Detection Interval",
                ),
                Some(format!(
                    "{MIN_DELAY_INTERVAL_MINUTES}–{MAX_DELAY_INTERVAL_MINUTES} {minutes}"
                )),
                self.text_input(InputKey::DelayInterval, Some(90.), Some(minutes.clone()), cx),
                cx,
            ))
        })
    }

    fn speed_section(&self, cx: &Context<Self>) -> Div {
        section(
            kit::tr("settings.modals.misc.fields.speedTest", "Node Speed Test"),
            None,
            cx,
        )
        .child(row(
            kit::tr(
                "settings.modals.misc.fields.enableSpeedTest",
                "Show Speed Test on Nodes",
            ),
            Some(kit::tr(
                "settings.modals.misc.tooltips.enableSpeedTest",
                "Adds a button to each node on the Proxies page. One test downloads up to 50 MB through that node.",
            )),
            self.switch(Toggle::SpeedTest, cx),
            cx,
        ))
        .when(self.draft.enable_speed_test, |el| {
            el.child(stacked(
                kit::tr("settings.modals.misc.fields.speedTestUrl", "Speed Test File"),
                Some(kit::tr(
                    "settings.modals.misc.tooltips.speedTestUrl",
                    "Address of a large file to download. Leave it empty for the default.",
                )),
                self.text_input(InputKey::SpeedTestUrl, None, None, cx),
                cx,
            ))
        })
    }

    fn tests_section(&self, cx: &Context<Self>) -> Div {
        let len = self.draft.test_list.len();
        let items: Vec<_> = self
            .draft
            .test_list
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                list_item(
                    vec![
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(item.name.clone()),
                            )
                            .child(kit::muted(item.url.clone(), cx).truncate())
                            .into_any_element(),
                        icon_button(("test-up", ix), IconName::ArrowUp, ix == 0)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_test(ix, true, cx)))
                            .into_any_element(),
                        icon_button(("test-down", ix), IconName::ArrowDown, ix + 1 == len)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_test(ix, false, cx)))
                            .into_any_element(),
                        kit::button(("test-edit", ix), kit::tr("shared.actions.edit", "Edit"))
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_test_form(Some(ix), window, cx);
                            }))
                            .into_any_element(),
                        icon_button(("test-delete", ix), IconName::Delete, false)
                            .on_click(cx.listener(move |this, _, _, cx| this.delete_test(ix, cx)))
                            .into_any_element(),
                    ],
                    cx,
                )
            })
            .collect();

        let header_actions = kit::row()
            .child(
                kit::button("test-new", kit::tr("shared.actions.new", "New"))
                    .icon(IconName::Plus)
                    .disabled(!self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.open_test_form(None, window, cx))),
            )
            .child(
                kit::button(
                    "test-reset",
                    kit::tr("shared.actions.resetToDefault", "Reset to Default"),
                )
                .ghost()
                .disabled(!self.loaded)
                .on_click(cx.listener(|this, _, _, cx| this.reset_tests(cx))),
            );

        section(
            kit::tr("home.page.settings.cards.tests", "Website Tests"),
            Some(kit::tr(
                "tests.page.description",
                "Sites probed by the Test page and the home test card",
            )),
            cx,
        )
        .child(
            kit::column()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().border.opacity(0.7))
                .child(header_actions)
                .when(self.test_form_open, |el| el.child(self.test_form(cx)))
                .children(items),
        )
    }

    fn test_form(&self, cx: &Context<Self>) -> Div {
        let title = if self.test_editing.is_some() {
            kit::tr("tests.modals.test.title.edit", "Edit Test")
        } else {
            kit::tr("tests.modals.test.title.create", "Create Test")
        };
        kit::column()
            .gap_2()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().primary.opacity(0.4))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .child(self.text_input(InputKey::TestName, None, None, cx))
            .child(self.text_input(InputKey::TestUrl, None, None, cx))
            .child(self.text_input(InputKey::TestIcon, None, None, cx))
            .when_some(self.test_error.clone(), |el, err| {
                el.child(super::widgets::field_error(err, cx))
            })
            .child(
                kit::row()
                    .justify_end()
                    .child(
                        kit::button("test-cancel", kit::tr("shared.actions.cancel", "Cancel"))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.close_test_form(cx))),
                    )
                    .child(
                        kit::button("test-save", kit::tr("shared.actions.save", "Save"))
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.submit_test(window, cx))),
                    ),
            )
    }

    fn logging_section(&self, cx: &Context<Self>) -> Div {
        let opening = self.busy.contains("open_logs");
        section(
            kit::tr("settings.page.sections.logging", "Application Logging"),
            None,
            cx,
        )
        .child(row(
            kit::tr("settings.modals.misc.fields.appLogLevel", "App Log Level"),
            None,
            self.select(Choice::AppLogLevel, 140.),
            cx,
        ))
        .child(row(
            kit::tr("settings.modals.misc.fields.appLogMaxSize", "App Log Max Size"),
            None,
            self.text_input(
                InputKey::LogMaxSize,
                Some(100.),
                Some(kit::tr("shared.units.kilobytes", "KB")),
                cx,
            ),
            cx,
        ))
        .child(row(
            kit::tr("settings.modals.misc.fields.appLogMaxCount", "App Log Max Count"),
            None,
            self.text_input(
                InputKey::LogMaxCount,
                Some(100.),
                Some(kit::tr("shared.units.files", "Files")),
                cx,
            ),
            cx,
        ))
        .child(row(
            kit::tr("settings.modals.misc.fields.autoLogClean", "Auto Log Clean"),
            None,
            self.select(Choice::AutoLogClean, 160.),
            cx,
        ))
        .child(row(
            kit::tr("settings.components.verge.advanced.fields.openLogsDir", "Open Logs Dir"),
            None,
            kit::button("open-logs", kit::tr("settings.modals.webUI.actions.openUrl", "Open"))
                .icon(IconName::ExternalLink)
                .loading(opening)
                .disabled(opening)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.run_action(
                        "open_logs",
                        async {
                            cmd::open_logs_dir()?;
                            Ok(())
                        },
                        None,
                        cx,
                    );
                })),
            cx,
        ))
    }

    pub(super) fn hotkey_section(&self, cx: &Context<Self>) -> Div {
        let enabled = self.draft.enable_global_hotkey;
        let pending = self.is_pending("hotkeys");
        let rows: Vec<_> = HOTKEY_FUNCTIONS
            .iter()
            .enumerate()
            .map(|(ix, def)| {
                let func = def.id;
                let recording = self.recording == Some(func);
                let combo = self.draft.hotkeys.get(func).cloned().unwrap_or_default();
                let accent = cx.theme().primary;
                let border = if recording { accent } else { cx.theme().border };
                let text = if recording {
                    kit::tr(
                        "settings.modals.hotkey.messages.recording",
                        "Press keys… (Esc cancels, Backspace clears)",
                    )
                } else if combo.is_empty() {
                    kit::tr("settings.modals.hotkey.messages.unset", "Click to set")
                } else {
                    combo.replace('+', " + ")
                };
                let recorder = div()
                    .id(("hotkey", ix))
                    .w(px(250.))
                    .h(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .when(recording, |el| el.bg(accent.opacity(0.08)))
                    .when(enabled && self.loaded && !pending, |el| {
                        el.cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(move |s| s.border_color(accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_recording(func, window, cx);
                            }))
                    })
                    .text_color(if combo.is_empty() || recording {
                        cx.theme().muted_foreground
                    } else {
                        cx.theme().foreground
                    })
                    .child(mono(text, cx).truncate());
                let clear = icon_button(
                    ("hotkey-clear", ix),
                    IconName::Close,
                    combo.is_empty() || !enabled || pending,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_hotkey(func, String::new(), cx)));
                row(
                    kit::tr(def.label_key, def.fallback),
                    None,
                    kit::row().child(recorder).child(clear),
                    cx,
                )
            })
            .collect();

        section(kit::tr("settings.modals.hotkey.title", "Hotkey Setting"), None, cx)
            .child(row(
                kit::tr("settings.modals.hotkey.toggles.enableGlobal", "Enable Global Hotkey"),
                None,
                kit::row()
                    .child(
                        kit::button("hotkeys-clear-all", kit::tr("shared.actions.clear", "Clear"))
                            .ghost()
                            .disabled(!self.loaded || self.draft.hotkeys.is_empty() || pending)
                            .on_click(cx.listener(|this, _, _, cx| this.clear_all_hotkeys(cx))),
                    )
                    .child(self.switch(Toggle::GlobalHotkey, cx)),
                cx,
            ))
            .child(row(
                kit::tr(
                    "settings.modals.hotkey.toggles.notification",
                    "Notify When a Hotkey Is Used",
                ),
                None,
                self.switch(Toggle::HotkeyNotification, cx),
                cx,
            ))
            .children(rows)
    }

    pub(super) fn web_ui_section(&self, cx: &Context<Self>) -> Div {
        let opening = self.busy.contains("web_ui_open");
        let accent = cx.theme().primary;
        let items: Vec<_> = self
            .draft
            .web_ui_list
            .iter()
            .enumerate()
            .map(|(ix, url)| {
                let segments = split_web_ui_segments(url)
                    .into_iter()
                    .map(|(text, placeholder)| div().when(placeholder, |el| el.text_color(accent)).child(text));
                let editing = self.web_ui_editing == Some(ix);
                list_item(
                    vec![
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(12.))
                            .whitespace_nowrap()
                            .children(segments)
                            .into_any_element(),
                        icon_button(("web-ui-open", ix), IconName::ExternalLink, opening)
                            .tooltip(kit::tr("settings.modals.webUI.actions.openUrl", "Open URL"))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_web_ui(ix, cx)))
                            .into_any_element(),
                        kit::button(("web-ui-edit", ix), kit::tr("shared.actions.edit", "Edit"))
                            .ghost()
                            .disabled(editing)
                            .on_click(cx.listener(move |this, _, window, cx| this.edit_web_ui(ix, window, cx)))
                            .into_any_element(),
                        icon_button(("web-ui-delete", ix), IconName::Delete, false)
                            .on_click(cx.listener(move |this, _, _, cx| this.delete_web_ui(ix, cx)))
                            .into_any_element(),
                    ],
                    cx,
                )
            })
            .collect();

        let submit_label = if self.web_ui_editing.is_some() {
            kit::tr("shared.actions.save", "Save")
        } else {
            kit::tr("shared.actions.new", "Add")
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
                kit::button("web-ui-submit", submit_label)
                    .primary()
                    .disabled(!self.loaded)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_web_ui(window, cx))),
            )
            .when(self.web_ui_editing.is_some(), |el| {
                el.child(
                    kit::button("web-ui-cancel", kit::tr("shared.actions.cancel", "Cancel"))
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.cancel_web_ui_edit(window, cx))),
                )
            });

        section(
            kit::tr("settings.modals.webUI.title", "Web UI"),
            Some(kit::tr(
                "settings.modals.webUI.messages.supportedPlaceholders",
                "Support %host, %port, %secret",
            )),
            cx,
        )
        .child(
            kit::column()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().border.opacity(0.7))
                .children(items)
                .child(form)
                .when_some(self.web_ui_error.clone(), |el, err| {
                    el.child(super::widgets::field_error(err, cx))
                })
                .child(
                    kit::row().justify_end().child(
                        kit::button(
                            "web-ui-reset",
                            kit::tr("shared.actions.resetToDefault", "Reset to Default"),
                        )
                        .ghost()
                        .disabled(!self.loaded)
                        .on_click(cx.listener(|this, _, _, cx| this.reset_web_ui(cx))),
                    ),
                ),
        )
    }
}

pub(super) fn icon_button(id: impl Into<gpui::ElementId>, icon: IconName, disabled: bool) -> Button {
    Button::new(id).small().ghost().icon(icon).disabled(disabled)
}
