use gpui::{App, ClipboardItem, Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{
    Disableable as _, Sizable as _,
    input::{Editor, EditorState, Input, Textarea, TextareaState},
    switch::Switch,
};

use crate::config::IVerge;
use crate::core::handle::Handle;
use crate::ui::{
    kit::{self, tr},
    preferences::interaction::mark,
};

use super::fields::{self, Draft, Field, Queue};
use super::model::{SysproxyDraft, build_host_options, compute_sysproxy_indicator, default_pac};
use super::validation::{
    DEFAULT_BYPASS, bypass_separator, format_proxy_host_for_save, is_valid_bypass, is_valid_proxy_host,
    normalize_bypass, split_delimited_list,
};
use super::widgets::{Tone, card_title, chip_wrap, field_block, ghost_button, mono_badge, setting_row, status_pill};
use super::{NetworkSettings, SaveState, Snapshot};

pub(super) struct State {
    host: Field,
    duration: Field,
    bypass: Field<TextareaState>,
    pac: Field<EditorState>,
    use_pac: Draft<bool>,
    guard: Draft<bool>,
    default_bypass: Draft<bool>,
    bypass_check: Draft<bool>,
    saving: bool,
    /// Requested switch position while the write is in flight.
    pub(super) toggling: Option<bool>,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            host: fields::input(queue, "127.0.0.1", window, cx),
            duration: fields::input(queue, "30", window, cx),
            bypass: fields::textarea(queue, "localhost", 3, window, cx),
            pac: fields::editor(queue, "javascript", window, cx),
            use_pac: Draft::default(),
            guard: Draft::default(),
            default_bypass: Draft::default(),
            bypass_check: Draft::default(),
            saving: false,
            toggling: None,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        let draft = SysproxyDraft::from_verge(&snap.verge);
        self.host.sync(draft.proxy_host, cx);
        self.duration.sync(draft.guard_duration, cx);
        self.bypass.sync(draft.bypass, cx);
        self.pac.sync(draft.pac_content, cx);
        self.use_pac.sync(draft.use_pac);
        self.guard.sync(draft.enable_guard);
        self.default_bypass.sync(draft.use_default_bypass);
        self.bypass_check.sync(draft.enable_bypass_check);
    }

    fn read(&self, cx: &App) -> SysproxyDraft {
        SysproxyDraft {
            proxy_host: self.host.trimmed(cx),
            use_pac: self.use_pac.value,
            enable_guard: self.guard.value,
            guard_duration: self.duration.trimmed(cx),
            use_default_bypass: self.default_bypass.value,
            enable_bypass_check: self.bypass_check.value,
            bypass: self.bypass.value(cx),
            pac_content: self.pac.value(cx),
        }
    }

    /// Show a draft in the controls without touching the persisted baseline.
    fn show(&mut self, draft: SysproxyDraft, cx: &App) {
        self.host.set(draft.proxy_host, cx);
        self.duration.set(draft.guard_duration, cx);
        self.bypass.set(draft.bypass, cx);
        self.pac.set(draft.pac_content, cx);
        self.use_pac.value = draft.use_pac;
        self.guard.value = draft.enable_guard;
        self.default_bypass.value = draft.use_default_bypass;
        self.bypass_check.value = draft.enable_bypass_check;
    }

    /// A custom list starts from the defaults, which an empty one would silently fall back to.
    fn use_default_bypass(&mut self, enabled: bool, cx: &App) {
        self.default_bypass.value = enabled;
        let bypass = self.bypass.trimmed(cx);
        if !enabled && bypass.is_empty() {
            self.bypass.set(DEFAULT_BYPASS, cx);
        } else if enabled && bypass == DEFAULT_BYPASS {
            self.bypass.reset(cx);
        }
    }

    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        SaveState {
            id: "sysproxy-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            error: invalid(&self.read(cx)),
            discard: |this, cx| this.sysproxy.discard(cx),
            save: NetworkSettings::save_sysproxy,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.host.dirty(cx)
            || self.duration.dirty(cx)
            || self.bypass.dirty(cx)
            || self.pac.dirty(cx)
            || self.use_pac.dirty()
            || self.guard.dirty()
            || self.default_bypass.dirty()
            || self.bypass_check.dirty()
    }

    fn discard(&mut self, cx: &App) {
        for field in [&self.host, &self.duration] {
            field.reset(cx);
        }
        self.bypass.reset(cx);
        self.pac.reset(cx);
        self.use_pac.reset();
        self.guard.reset();
        self.default_bypass.reset();
        self.bypass_check.reset();
    }
}

/// Validation failure for a draft, as a translated message.
fn invalid(draft: &SysproxyDraft) -> Option<String> {
    if !draft.guard_duration.parse::<u64>().is_ok_and(|duration| duration >= 1) {
        return Some(tr(
            "settings.modals.sysproxy.messages.durationTooShort",
            "Proxy Daemon Duration Cannot be Less than 1 Second",
        ));
    }
    if draft.enable_bypass_check
        && !draft.use_pac
        && !draft.use_default_bypass
        && !is_valid_bypass(&normalize_bypass(&draft.bypass))
    {
        return Some(tr(
            "settings.modals.sysproxy.messages.invalidBypass",
            "Invalid Bypass Format",
        ));
    }
    (!is_valid_proxy_host(&draft.proxy_host)).then(|| {
        tr(
            "settings.modals.sysproxy.messages.invalidProxyHost",
            "Invalid Proxy Host Format",
        )
    })
}

fn copy_button(id: &'static str, text: Option<String>) -> gpui_component::button::Button {
    ghost_button(id, tr("shared.actions.copy", "Copy"))
        .disabled(text.is_none())
        .on_click(move |_, _, cx| {
            if let Some(text) = &text {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
            }
        })
}

impl NetworkSettings {
    pub(super) fn system_proxy_active(&self) -> bool {
        let snap = &self.snap;
        compute_sysproxy_indicator(
            &snap.verge,
            snap.sys_proxy.as_ref(),
            snap.auto_proxy.as_ref(),
            snap.embedded_port,
            snap.mixed_port(),
        )
    }

    pub(super) fn render_sysproxy(&self, cx: &Context<Self>) -> Div {
        let state = &self.sysproxy;
        let snap = &self.snap;
        let draft = state.read(cx);
        let saving = state.saving;
        let mixed_port = snap.mixed_port();
        let active = self.system_proxy_active();
        let enabled = state.toggling.unwrap_or(active);
        let host = if draft.proxy_host.is_empty() {
            "127.0.0.1".to_owned()
        } else {
            format_proxy_host_for_save(&draft.proxy_host)
        };

        let address = if draft.use_pac {
            let url = snap.embedded_port.map(crate::utils::server::pac_url);
            setting_row(
                tr("settings.modals.sysproxy.fields.pacUrl", "PAC URL:"),
                None,
                kit::row()
                    .child(mono_badge(url.clone().unwrap_or_else(|| "-".into()), cx))
                    .child(copy_button("sysproxy-copy", url)),
                cx,
            )
        } else {
            let server = snap
                .sys_proxy
                .as_ref()
                .filter(|proxy| proxy.enable && !proxy.server.is_empty())
                .map_or_else(|| format!("{host}:{mixed_port}"), |proxy| proxy.server.clone());
            setting_row(
                tr("settings.modals.sysproxy.fields.serverAddr", "Server Addr:"),
                None,
                kit::row()
                    .child(mono_badge(server.clone(), cx))
                    .child(copy_button("sysproxy-copy", Some(server))),
                cx,
            )
        };

        let status = kit::card(cx)
            .child(card_title(
                tr("settings.modals.sysproxy.fieldsets.currentStatus", "Current Status"),
                None,
                Some(
                    status_pill(
                        if active {
                            tr("shared.statuses.enabled", "Enabled")
                        } else {
                            tr("shared.statuses.disabled", "Disabled")
                        },
                        if active { Tone::Success } else { Tone::Neutral },
                        cx,
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .child(setting_row(
                tr("settings.sections.system.toggles.systemProxy", "System Proxy"),
                Some(
                    tr(
                        "settings.sections.proxyControl.tooltips.systemProxy",
                        "Enable to modify the operating system's proxy settings.",
                    )
                    .into(),
                ),
                Switch::new("sysproxy-enable")
                    .checked(enabled)
                    .disabled(state.toggling.is_some())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| this.toggle_system_proxy(*checked, cx))),
                cx,
            ))
            .child(address);

        let picks = build_host_options(&snap.interfaces, &snap.hostname)
            .into_iter()
            .enumerate()
            .map(|(index, option)| {
                let selected = option == draft.proxy_host;
                ghost_button(("sysproxy-host", index), option.clone())
                    .xsmall()
                    .disabled(saving || selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sysproxy.host.set(option.clone(), cx);
                        cx.notify();
                    }))
            });

        let options = kit::card(cx)
            .child(field_block(
                tr("settings.modals.sysproxy.fields.proxyHost", "Proxy Host"),
                None,
                kit::column()
                    .gap_2()
                    .child(
                        div()
                            .w(px(280.))
                            .max_w_full()
                            .child(Input::new(&state.host.input).small().disabled(saving)),
                    )
                    .child(div().flex().flex_wrap().gap_1().children(picks)),
                cx,
            ))
            .child(Self::flag_row(
                "sysproxy-pac",
                tr("settings.modals.sysproxy.fields.usePacMode", "Use PAC Mode"),
                None,
                state.use_pac.value,
                saving,
                |this| &mut this.sysproxy.use_pac,
                cx,
            ))
            .child(Self::flag_row(
                "sysproxy-guard",
                tr("settings.modals.sysproxy.fields.proxyGuard", "Proxy Guard"),
                Some(tr(
                    "settings.modals.sysproxy.tooltips.proxyGuard",
                    "Enable to prevent other software from modifying the operating system's proxy settings",
                )),
                state.guard.value,
                saving,
                |this| &mut this.sysproxy.guard,
                cx,
            ))
            .child(setting_row(
                tr("settings.modals.sysproxy.fields.guardDuration", "Guard Duration"),
                None,
                kit::row()
                    .child(
                        div()
                            .w(px(90.))
                            .child(Input::new(&state.duration.input).small().disabled(saving)),
                    )
                    .child(kit::muted(tr("shared.units.seconds", "seconds"), cx)),
                cx,
            ));

        let detail = if draft.use_pac {
            let title = tr("settings.modals.sysproxy.fields.pacScriptContent", "PAC Script Content");
            let heading = card_title(
                title.clone(),
                Some("%proxy_host% and %mixed-port% are substituted.".into()),
                Some(
                    ghost_button(
                        "sysproxy-pac-reset",
                        tr("shared.actions.resetToDefault", "Reset to Default"),
                    )
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sysproxy.pac.set(default_pac(), cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                ),
                cx,
            );
            kit::card(cx)
                .child(mark(heading, &title, cx))
                .child(Editor::new(&state.pac.input).small().h(px(220.)).disabled(saving))
        } else {
            let title = tr("settings.modals.sysproxy.fields.proxyBypass", "Proxy Bypass Settings");
            let mut card = kit::card(cx)
                .child(mark(card_title(title.clone(), None, None, cx), &title, cx))
                .child(setting_row(
                    tr(
                        "settings.modals.sysproxy.fields.alwaysUseDefaultBypass",
                        "Always use Default Bypass",
                    ),
                    None,
                    Switch::new("sysproxy-default-bypass")
                        .checked(state.default_bypass.value)
                        .disabled(saving)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.sysproxy.use_default_bypass(*checked, cx);
                            cx.notify();
                        })),
                    cx,
                ))
                .child(Self::flag_row(
                    "sysproxy-bypass-check",
                    tr(
                        "settings.modals.sysproxy.fields.enableBypassCheck",
                        "Validate Proxy Bypass Format",
                    ),
                    None,
                    state.bypass_check.value,
                    saving,
                    |this| &mut this.sysproxy.bypass_check,
                    cx,
                ));
            if !draft.use_default_bypass {
                card = card.child(field_block(
                    title,
                    Some(format!("Separator: '{}'", bypass_separator()).into()),
                    kit::column()
                        .gap_2()
                        .child(Textarea::new(&state.bypass.input).small().h(px(76.)).disabled(saving))
                        .child(
                            kit::row().child(
                                ghost_button(
                                    "sysproxy-bypass-reset",
                                    tr("shared.actions.resetToDefault", "Reset to Default"),
                                )
                                .disabled(saving)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sysproxy.bypass.set(DEFAULT_BYPASS, cx);
                                    cx.notify();
                                })),
                            ),
                        ),
                    cx,
                ));
            }
            card.child(kit::muted(tr("settings.modals.sysproxy.fields.bypass", "Bypass:"), cx))
                .child(chip_wrap(
                    &split_delimited_list(if draft.use_default_bypass {
                        DEFAULT_BYPASS
                    } else {
                        &draft.bypass
                    }),
                    cx,
                ))
        };

        kit::column().child(status).child(options).child(detail)
    }

    /// A switch bound to a section draft.
    pub(super) fn flag_row(
        id: &'static str,
        label: String,
        description: Option<String>,
        checked: bool,
        disabled: bool,
        draft: fn(&mut Self) -> &mut Draft<bool>,
        cx: &Context<Self>,
    ) -> Div {
        setting_row(
            label,
            description.map(Into::into),
            Switch::new(id)
                .checked(checked)
                .disabled(disabled)
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    draft(this).value = *checked;
                    cx.notify();
                })),
            cx,
        )
    }

    pub(super) fn toggle_system_proxy(&mut self, enable: bool, cx: &mut Context<Self>) {
        if self.sysproxy.toggling.is_some() {
            return;
        }
        // Enabling needs a running core; disabling only writes OS state and must stay available.
        if enable && !self.snap.core_running() {
            kit::error(tr(
                "settings.feedback.errors.sysproxy.coreNotReady",
                "The system proxy could not be enabled because the core is not running.",
            ));
            return;
        }
        let close_connections = !enable && self.snap.verge.auto_close_connection.unwrap_or(false);
        self.sysproxy.toggling = Some(enable);
        kit::run(
            cx,
            async move {
                crate::cmd::patch_verge_config(IVerge {
                    enable_system_proxy: Some(enable),
                    ..IVerge::default()
                })
                .await?;
                if close_connections {
                    let _ = Handle::mihomo().close_all_connections().await;
                }
                Ok(())
            },
            |this, result, cx| {
                this.sysproxy.toggling = None;
                if let Err(err) = result {
                    kit::error(err);
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    fn save_sysproxy(&mut self, cx: &mut Context<Self>) {
        let draft = self.sysproxy.read(cx);
        if let Some(error) = invalid(&draft) {
            kit::error(error);
            return;
        }
        let duration = draft.guard_duration.parse().unwrap_or(1);
        let Some(patch) = draft.build_verge_patch(&self.snap.verge, duration) else {
            // The edit reads the same once normalized, such as a duration of `030`.
            self.sysproxy.show(SysproxyDraft::from_verge(&self.snap.verge), cx);
            cx.notify();
            return;
        };
        // Saving normalizes the host, bypass list and script; show what a reload reads back.
        let mut stored = IVerge::clone(&self.snap.verge);
        stored.patch_config(&patch);
        let stored = SysproxyDraft::from_verge(&stored);
        self.sysproxy.saving = true;
        kit::run(
            cx,
            async move { Ok(crate::cmd::patch_verge_config(patch).await?) },
            move |this, result, cx| {
                this.sysproxy.saving = false;
                match result {
                    Ok(()) => {
                        this.sysproxy.show(stored, cx);
                        kit::notice(tr(
                            "shared.feedback.notifications.common.saveSuccess",
                            "Saved Successfully",
                        ));
                    }
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
