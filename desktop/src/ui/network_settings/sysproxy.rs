use gpui::{Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window};
use gpui_component::{Disableable as _, Sizable as _, button::ButtonVariants as _, switch::Switch};

use super::form::{Editable, SectionForm, TextInput};
use super::model::{SysproxyDraft, build_host_options, compute_sysproxy_indicator, default_pac, proxy_server};
use super::validation::{
    DEFAULT_BYPASS, DEFAULT_PROXY_HOST, bypass_separator, format_proxy_host_for_save, is_valid_bypass,
    is_valid_proxy_host, normalize_bypass, split_delimited_list,
};
use super::widgets::{active_pill, card_title, chip_wrap, copy_button, field_block, mono_badge, reset_button, setting};
use super::{NetworkSettings, Snapshot};
use crate::config::IVerge;
use crate::ui::{kit, locale::t, preferences::interaction::mark};

pub(super) struct State {
    pub(super) form: SectionForm<SysproxyDraft>,
    host: TextInput,
    duration: TextInput,
    bypass: TextInput,
    pac: TextInput,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut form = SectionForm::new("sysproxy", SysproxyDraft::default(), |view| &mut view.sysproxy.form);
        Self {
            host: form.line(DEFAULT_PROXY_HOST, |proxy| &mut proxy.proxy_host, window, cx),
            duration: form.line("30", |proxy| &mut proxy.guard_duration, window, cx),
            bypass: form.area("localhost", 3, |proxy| &mut proxy.bypass, window, cx),
            pac: form.code("javascript", |proxy| &mut proxy.pac_content, window, cx),
            form,
        }
    }
}

/// A custom list starts from the defaults, which an empty one would silently fall back to.
fn set_default_bypass(proxy: &mut SysproxyDraft, on: bool, saved: &str) {
    proxy.use_default_bypass = on;
    let bypass = proxy.bypass.trim();
    if !on && bypass.is_empty() {
        DEFAULT_BYPASS.clone_into(&mut proxy.bypass);
    } else if on && bypass == DEFAULT_BYPASS {
        saved.clone_into(&mut proxy.bypass);
    }
}

impl Editable for SysproxyDraft {
    fn load(snap: &Snapshot) -> Self {
        Self::from_verge(&snap.verge)
    }

    fn invalid(&self, _: &Self) -> Option<SharedString> {
        if !self.guard_duration.parse::<u64>().is_ok_and(|duration| duration >= 1) {
            return Some(t!("settings.modals.sysproxy.messages.durationTooShort"));
        }
        let custom_bypass = self.enable_bypass_check && !self.use_pac && !self.use_default_bypass;
        if custom_bypass && !is_valid_bypass(&normalize_bypass(&self.bypass)) {
            return Some(t!("settings.modals.sysproxy.messages.invalidBypass"));
        }
        (!is_valid_proxy_host(&self.proxy_host)).then(|| t!("settings.modals.sysproxy.messages.invalidProxyHost"))
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &mut view.sysproxy.form;
        let verge = &view.snap.verge;
        let duration = form.value().guard_duration.parse().unwrap_or(1);
        let Some(patch) = form.value().build_verge_patch(verge, duration) else {
            // The edit reads the same once normalized, such as a duration of `030`.
            form.show(Self::from_verge(verge));
            return cx.notify();
        };
        // Saving normalizes the host, bypass list and script; show what a reload reads back.
        let mut stored = IVerge::clone(verge);
        stored.patch_config(&patch);
        form.write_as(
            Self::from_verge(&stored),
            async move { Ok(crate::feat::patch_verge_config(patch).await?) },
            cx,
        );
    }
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
        kit::column()
            .child(self.sysproxy_status(cx))
            .child(self.sysproxy_options(cx))
            .child(if self.sysproxy.form.value().use_pac {
                self.pac_card(cx)
            } else {
                self.bypass_card(cx)
            })
    }

    fn sysproxy_status(&self, cx: &Context<Self>) -> Div {
        let draft = self.sysproxy.form.value();
        let active = self.system_proxy_active();
        let (label, address) = if draft.use_pac {
            let url = self.snap.embedded_port.map(crate::utils::server::pac_url);
            (t!("settings.modals.sysproxy.fields.pacUrl"), url.unwrap_or_default())
        } else {
            let current = self.snap.sys_proxy.as_ref().filter(|proxy| proxy.enable);
            let address = current.map_or_else(
                || {
                    let host = if draft.proxy_host.is_empty() {
                        DEFAULT_PROXY_HOST.to_owned()
                    } else {
                        format_proxy_host_for_save(&draft.proxy_host)
                    };
                    format!("{host}:{}", self.snap.mixed_port())
                },
                proxy_server,
            );
            (t!("settings.modals.sysproxy.fields.serverAddr"), address)
        };
        let shown = if address.is_empty() { "-" } else { &address };
        let copied = t!("shared.feedback.notifications.common.copySuccess");
        let toggle = Switch::new("sysproxy-enable")
            .checked(self.switching[0].unwrap_or(active))
            .disabled(self.switching[0].is_some())
            .on_click(cx.listener(|this, on: &bool, _, cx| this.toggle_system(false, *on, cx)));
        kit::card(cx)
            .child(card_title(
                t!("settings.modals.sysproxy.fieldsets.currentStatus"),
                None,
                Some(active_pill(active, cx).into_any_element()),
                cx,
            ))
            .child(setting(
                t!("settings.sections.system.toggles.systemProxy"),
                Some(t!("settings.sections.proxyControl.tooltips.systemProxy")),
                toggle,
                cx,
            ))
            .child(setting(
                label,
                None,
                kit::row()
                    .child(mono_badge(shown.to_owned(), cx))
                    .child(copy_button("sysproxy-copy", address, copied)),
                cx,
            ))
    }

    fn sysproxy_options(&self, cx: &Context<Self>) -> Div {
        let state = &self.sysproxy;
        let (form, draft) = (&state.form, state.form.value());
        let saving = form.busy();
        let picks = build_host_options(&self.snap.interfaces, &self.snap.hostname)
            .into_iter()
            .enumerate()
            .map(|(index, option)| {
                kit::button(("sysproxy-host", index), option.clone())
                    .ghost()
                    .xsmall()
                    .disabled(saving || option == draft.proxy_host)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sysproxy.form.edit(|proxy| proxy.proxy_host.clone_from(&option));
                        cx.notify();
                    }))
            });
        kit::card(cx)
            .child(field_block(
                t!("settings.modals.sysproxy.fields.proxyHost"),
                None,
                kit::column()
                    .gap_2()
                    .child(state.host.sized(280., saving))
                    .child(kit::row().flex_wrap().gap_1().children(picks)),
                cx,
            ))
            .child(setting(
                t!("settings.modals.sysproxy.fields.usePacMode"),
                None,
                form.switch("sysproxy-pac", draft.use_pac, false, |proxy, on| proxy.use_pac = on, cx),
                cx,
            ))
            .child(setting(
                t!("settings.modals.sysproxy.fields.proxyGuard"),
                Some(t!("settings.modals.sysproxy.tooltips.proxyGuard")),
                form.switch(
                    "sysproxy-guard",
                    draft.enable_guard,
                    false,
                    |proxy, on| proxy.enable_guard = on,
                    cx,
                ),
                cx,
            ))
            .child(setting(
                t!("settings.modals.sysproxy.fields.guardDuration"),
                None,
                kit::row()
                    .child(state.duration.sized(90., saving))
                    .child(kit::muted(t!("shared.units.seconds"), cx)),
                cx,
            ))
    }

    fn pac_card(&self, cx: &Context<Self>) -> Div {
        let saving = self.sysproxy.form.busy();
        let title = t!("settings.modals.sysproxy.fields.pacScriptContent");
        let reset = reset_button("sysproxy-pac-reset")
            .disabled(saving)
            .on_click(cx.listener(|this, _, _, cx| {
                this.sysproxy.form.edit(|proxy| proxy.pac_content = default_pac());
                cx.notify();
            }));
        let heading = card_title(
            title.clone(),
            Some("%proxy_host% and %mixed-port% are substituted.".into()),
            Some(reset.into_any_element()),
            cx,
        );
        kit::card(cx)
            .child(mark(heading, &title, cx))
            .child(self.sysproxy.pac.sized(220., saving))
    }

    fn bypass_card(&self, cx: &Context<Self>) -> Div {
        let (form, draft) = (&self.sysproxy.form, self.sysproxy.form.value());
        let title = t!("settings.modals.sysproxy.fields.proxyBypass");
        let saved = form.saved().bypass.clone();
        let custom = (!draft.use_default_bypass).then(|| {
            let reset = reset_button("sysproxy-bypass-reset")
                .disabled(form.busy())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sysproxy
                        .form
                        .edit(|proxy| DEFAULT_BYPASS.clone_into(&mut proxy.bypass));
                    cx.notify();
                }));
            field_block(
                title.clone(),
                Some(format!("Separator: '{}'", bypass_separator()).into()),
                kit::column()
                    .gap_2()
                    .child(self.sysproxy.bypass.sized(76., form.busy()))
                    .child(kit::row().child(reset)),
                cx,
            )
        });
        let entries = if draft.use_default_bypass {
            DEFAULT_BYPASS
        } else {
            &draft.bypass
        };
        kit::card(cx)
            .child(mark(card_title(title.clone(), None, None, cx), &title, cx))
            .child(setting(
                t!("settings.modals.sysproxy.fields.alwaysUseDefaultBypass"),
                None,
                form.switch(
                    "sysproxy-default-bypass",
                    draft.use_default_bypass,
                    false,
                    move |proxy, on| set_default_bypass(proxy, on, &saved),
                    cx,
                ),
                cx,
            ))
            .child(setting(
                t!("settings.modals.sysproxy.fields.enableBypassCheck"),
                None,
                form.switch(
                    "sysproxy-bypass-check",
                    draft.enable_bypass_check,
                    false,
                    |proxy, on| proxy.enable_bypass_check = on,
                    cx,
                ),
                cx,
            ))
            .children(custom)
            .child(kit::muted(t!("settings.modals.sysproxy.fields.bypass"), cx))
            .child(chip_wrap(split_delimited_list(entries), cx))
    }
}
