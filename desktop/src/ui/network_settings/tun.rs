use gpui::{
    App, Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    input::{Input, Textarea, TextareaState},
    switch::Switch,
};
use serde_yaml_ng::Mapping;

use crate::config::IVerge;
use crate::core::validate::ValidationOutcome;
use crate::ui::kit::{self, tr};

use super::fields::{self, Draft, Field, Queue};
use super::model::TunDraft;
use super::validation::{DEFAULT_TUN_MTU, are_valid_ip_cidrs, default_tun_device, split_delimited_list};
use super::widgets::{
    Tone, banner, card_title, chip_wrap, divider, field_block, ghost_button, segmented_frame, segmented_item,
    setting_row, status_pill,
};
use super::{NetworkSettings, SaveState, Snapshot};

const STACKS: [(&str, &str); 4] = [
    ("system", "System"),
    ("gvisor", "gVisor"),
    ("mixed", "Mixed"),
    ("mips", "Mips"),
];
const DNS_MODES: [(&str, &str); 4] = [
    ("", "Auto"),
    ("disabled", "Disabled"),
    ("native", "Native"),
    ("hijack", "Hijack"),
];

pub(super) struct State {
    device: Field,
    dns_hijack: Field,
    mtu: Field,
    route_exclude: Field<TextareaState>,
    stack: Draft<String>,
    dns_mode: Draft<String>,
    auto_route: Draft<bool>,
    auto_redirect: Draft<bool>,
    strict_route: Draft<bool>,
    auto_detect: Draft<bool>,
    saving: bool,
    /// Requested switch position while the write is in flight.
    pub(super) toggling: Option<bool>,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            device: fields::input(queue, default_tun_device(), window, cx),
            dns_hijack: fields::input(queue, super::validation::DEFAULT_DNS_HIJACK, window, cx),
            mtu: fields::input(queue, "1500", window, cx),
            route_exclude: fields::textarea(queue, "192.168.0.0/16, fd00::/8", 2, window, cx),
            stack: Draft::default(),
            dns_mode: Draft::default(),
            auto_route: Draft::default(),
            auto_redirect: Draft::default(),
            strict_route: Draft::default(),
            auto_detect: Draft::default(),
            saving: false,
            toggling: None,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        let draft = TunDraft::from_mapping(snap.effective("tun"));
        self.device.sync(draft.device, cx);
        self.dns_hijack.sync(draft.dns_hijack, cx);
        self.mtu.sync(draft.mtu, cx);
        self.route_exclude.sync(draft.route_exclude_address, cx);
        self.stack.sync(draft.stack.to_ascii_lowercase());
        self.dns_mode.sync(draft.dns_mode);
        self.auto_route.sync(draft.auto_route);
        self.auto_redirect.sync(draft.auto_redirect);
        self.strict_route.sync(draft.strict_route);
        self.auto_detect.sync(draft.auto_detect_interface);
    }

    fn read(&self, cx: &App) -> TunDraft {
        TunDraft {
            stack: self.stack.value.clone(),
            dns_mode: self.dns_mode.value.clone(),
            device: self.device.trimmed(cx),
            auto_route: self.auto_route.value,
            auto_redirect: self.auto_route.value && self.auto_redirect.value,
            strict_route: self.strict_route.value,
            auto_detect_interface: self.auto_detect.value,
            dns_hijack: self.dns_hijack.trimmed(cx),
            mtu: self.mtu.trimmed(cx),
            route_exclude_address: self.route_exclude.value(cx),
        }
    }

    /// Show a draft in the controls without touching the persisted baseline.
    fn show(&mut self, draft: TunDraft, cx: &App) {
        self.device.set(draft.device, cx);
        self.dns_hijack.set(draft.dns_hijack, cx);
        self.mtu.set(draft.mtu, cx);
        self.route_exclude.set(draft.route_exclude_address, cx);
        self.stack.value = draft.stack;
        self.dns_mode.value = draft.dns_mode;
        self.auto_route.value = draft.auto_route;
        self.auto_redirect.value = draft.auto_redirect;
        self.strict_route.value = draft.strict_route;
        self.auto_detect.value = draft.auto_detect_interface;
    }

    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        SaveState {
            id: "tun-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            error: invalid(&self.read(cx)),
            discard: |this, cx| this.tun.discard(cx),
            save: NetworkSettings::save_tun,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.device.dirty(cx)
            || self.dns_hijack.dirty(cx)
            || self.mtu.dirty(cx)
            || self.route_exclude.dirty(cx)
            || self.stack.dirty()
            || self.dns_mode.dirty()
            || self.auto_route.dirty()
            || self.auto_redirect.dirty()
            || self.strict_route.dirty()
            || self.auto_detect.dirty()
    }

    fn discard(&mut self, cx: &App) {
        for field in [&self.device, &self.dns_hijack, &self.mtu] {
            field.reset(cx);
        }
        self.route_exclude.reset(cx);
        for draft in [&mut self.stack, &mut self.dns_mode] {
            draft.reset();
        }
        for draft in [
            &mut self.auto_route,
            &mut self.auto_redirect,
            &mut self.strict_route,
            &mut self.auto_detect,
        ] {
            draft.reset();
        }
    }
}

fn parse_mtu(raw: &str) -> Result<u32, String> {
    if raw.is_empty() {
        return Ok(DEFAULT_TUN_MTU);
    }
    raw.parse::<u32>()
        .ok()
        .filter(|mtu| (576..=65535).contains(mtu))
        .ok_or_else(|| "MTU must be an integer between 576 and 65535".to_owned())
}

/// Validation failure for a draft, as a display message.
fn invalid(draft: &TunDraft) -> Option<String> {
    let routes = split_delimited_list(&draft.route_exclude_address);
    if draft.auto_route && !routes.is_empty() && !are_valid_ip_cidrs(&routes) {
        return Some(tr(
            "settings.modals.tun.messages.invalidRouteExcludeAddress",
            "Please enter a valid CIDR block",
        ));
    }
    parse_mtu(&draft.mtu).err()
}

impl NetworkSettings {
    pub(super) fn render_tun(&self, cx: &Context<Self>) -> Div {
        let state = &self.tun;
        let run_state = self.snap.run_state.as_ref();
        let capable = run_state.is_some_and(|state| state.tun_capable);
        let enabled = state
            .toggling
            .unwrap_or_else(|| self.snap.verge.enable_tun_mode.unwrap_or(false));
        let active = self.snap.verge.enable_tun_mode.unwrap_or(false) && capable;
        let draft = state.read(cx);
        let saving = state.saving;

        let capability = match run_state {
            Some(state) if state.service_usable => status_pill("Service Mode", Tone::Success, cx),
            Some(state) if state.is_admin => status_pill("Admin Mode", Tone::Primary, cx),
            _ => status_pill("Service / Admin Required", Tone::Warning, cx),
        };
        let mut status = kit::card(cx)
            .child(card_title(
                tr("settings.modals.tun.title", "Tun Mode"),
                None,
                Some(
                    kit::row()
                        .child(status_pill(
                            if active { tr("shared.statuses.enabled", "Enabled") } else { tr("shared.statuses.disabled", "Disabled") },
                            if active { Tone::Success } else { Tone::Neutral },
                            cx,
                        ))
                        .child(capability)
                        .into_any_element(),
                ),
                cx,
            ))
            .child(setting_row(
                tr("settings.sections.system.toggles.tunMode", "Tun Mode"),
                Some(
                    tr(
                        "settings.sections.proxyControl.tooltips.tunMode",
                        "Tun (Virtual NIC) mode: Captures all system traffic, when enabled, there is no need to enable system proxy.",
                    )
                    .into(),
                ),
                Switch::new("tun-enable")
                    .checked(enabled)
                    .disabled(state.toggling.is_some() || (!capable && !enabled))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| this.toggle_tun(*checked, cx))),
                cx,
            ));
        if !capable {
            let hint = tr(
                "settings.sections.proxyControl.tooltips.tunUnavailable",
                "TUN requires Service Mode or Admin Mode",
            );
            let reason = run_state
                .and_then(|state| state.service_unavailable_reason.as_deref())
                .filter(|reason| !reason.is_empty());
            status = status.child(banner(
                Tone::Warning,
                None,
                reason.map_or_else(|| hint.clone(), |reason| format!("{hint} ({reason})")),
                None,
                cx,
            ));
        }

        let stacks = segmented_frame(cx).children(STACKS.into_iter().enumerate().map(|(index, (value, label))| {
            segmented_item(("tun-stack", index), label, draft.stack == value, saving).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.tun.stack.value = value.to_owned();
                    cx.notify();
                },
            ))
        }));
        let dns_modes =
            segmented_frame(cx).children(DNS_MODES.into_iter().enumerate().map(|(index, (value, label))| {
                segmented_item(("tun-dns-mode", index), label, draft.dns_mode == value, saving).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.tun.dns_mode.value = value.to_owned();
                        cx.notify();
                    },
                ))
            }));

        let mut config = kit::card(cx)
            .child(card_title(
                tr("settings.modals.tun.title", "Tun Mode"),
                Some("Saved to the Mihomo TUN settings and applied to the active profile.".into()),
                Some(
                    ghost_button("tun-defaults", tr("shared.actions.resetToDefault", "Reset to Default"))
                        .disabled(saving)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tun.show(TunDraft::default(), cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .child(setting_row(tr("settings.modals.tun.fields.stack", "Tun Stack"), None, stacks, cx))
            .child(setting_row(
                tr("settings.modals.tun.fields.dnsMode", "DNS Mode"),
                Some(
                    tr(
                        "settings.modals.tun.tooltips.dnsMode",
                        "Auto keeps the legacy behavior; hijack requires Strict Route on Windows or Auto Redirect on Linux",
                    )
                    .into(),
                ),
                dns_modes,
                cx,
            ))
            .child(setting_row(
                tr("settings.modals.tun.fields.device", "Device Name"),
                Some(SharedString::from(format!("Default: {}", default_tun_device()))),
                div().w(px(220.)).child(Input::new(&state.device.input).small().disabled(saving)),
                cx,
            ))
            .child(divider(cx))
            .child(Self::flag_row(
                "tun-auto-route",
                tr("settings.modals.tun.fields.autoRoute", "Auto Route"),
                None,
                draft.auto_route,
                saving,
                |this| &mut this.tun.auto_route,
                cx,
            ));
        if cfg!(target_os = "linux") {
            config = config.child(Self::flag_row(
                "tun-auto-redirect",
                tr("settings.modals.tun.fields.autoRedirect", "Auto Redirect"),
                Some(tr(
                    "settings.modals.tun.tooltips.autoRedirect",
                    "Automatically configures nftables/iptables TCP redirects",
                )),
                draft.auto_redirect,
                saving || !draft.auto_route,
                |this| &mut this.tun.auto_redirect,
                cx,
            ));
        }
        let routes = split_delimited_list(&draft.route_exclude_address);
        config = config
            .child(Self::flag_row(
                "tun-strict-route",
                tr("settings.modals.tun.fields.strictRoute", "Strict Route"),
                None,
                draft.strict_route,
                saving,
                |this| &mut this.tun.strict_route,
                cx,
            ))
            .child(Self::flag_row(
                "tun-auto-detect",
                tr(
                    "settings.modals.tun.fields.autoDetectInterface",
                    "Auto Detect Interface",
                ),
                None,
                draft.auto_detect_interface,
                saving,
                |this| &mut this.tun.auto_detect,
                cx,
            ))
            .child(divider(cx))
            .child(setting_row(
                tr("settings.modals.tun.fields.dnsHijack", "DNS Hijack"),
                Some(
                    tr(
                        "settings.modals.tun.tooltips.dnsHijack",
                        "Please use , to separate multiple DNS servers",
                    )
                    .into(),
                ),
                div()
                    .w(px(240.))
                    .child(Input::new(&state.dns_hijack.input).small().disabled(saving)),
                cx,
            ))
            .child(setting_row(
                tr("settings.modals.tun.fields.mtu", "Max Transmission Unit"),
                Some("576 - 65535, blank uses 1500".into()),
                div()
                    .w(px(120.))
                    .child(Input::new(&state.mtu.input).small().disabled(saving)),
                cx,
            ))
            .child(field_block(
                tr(
                    "settings.modals.tun.fields.routeExcludeAddress",
                    "Route Exclude Address",
                ),
                Some(
                    tr(
                        "settings.modals.tun.messages.routeExcludeAddressHint",
                        "Only IPv4/IPv6 CIDR is supported, such as 192.168.0.0/16 or fd00::/8",
                    )
                    .into(),
                ),
                Textarea::new(&state.route_exclude.input)
                    .small()
                    .h(px(64.))
                    .disabled(saving || !draft.auto_route),
                cx,
            ))
            .when(!routes.is_empty(), |card| card.child(chip_wrap(&routes, cx)));

        kit::column().child(status).child(config)
    }

    pub(super) fn toggle_tun(&mut self, enable: bool, cx: &mut Context<Self>) {
        if self.tun.toggling.is_some() {
            return;
        }
        if enable && !self.snap.run_state.as_ref().is_some_and(|state| state.tun_capable) {
            kit::error(tr(
                "settings.sections.proxyControl.tooltips.tunUnavailable",
                "TUN requires Service Mode or Admin Mode",
            ));
            return;
        }
        self.tun.toggling = Some(enable);
        kit::run(
            cx,
            async move {
                Ok(crate::cmd::patch_verge_config(IVerge {
                    enable_tun_mode: Some(enable),
                    ..IVerge::default()
                })
                .await?)
            },
            |this, result, cx| {
                this.tun.toggling = None;
                if let Err(err) = result {
                    kit::error(err);
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    fn save_tun(&mut self, cx: &mut Context<Self>) {
        let draft = self.tun.read(cx);
        if let Some(error) = invalid(&draft) {
            kit::error(error);
            return;
        }
        let tun = draft.to_mapping(parse_mtu(&draft.mtu).unwrap_or(DEFAULT_TUN_MTU));
        let mut patch = Mapping::new();
        patch.insert("tun".into(), tun.into());
        // What the runtime will report back, so the saved draft reads as clean.
        let stored = TunDraft::from_mapping(&patch);
        self.tun.saving = true;
        kit::run(
            cx,
            async move {
                crate::cmd::patch_clash_config(patch).await?;
                // The patch is persisted; a failed reload is reported separately.
                Ok(crate::cmd::enhance_profiles().await)
            },
            move |this, result, cx| {
                this.tun.saving = false;
                match result {
                    Ok(reload) => {
                        this.tun.show(stored, cx);
                        match reload {
                            Ok(ValidationOutcome::Valid) => {
                                kit::notice(tr("settings.modals.tun.messages.applied", "Settings Applied"));
                            }
                            Ok(outcome) => kit::error(outcome),
                            Err(err) => kit::error(err),
                        }
                    }
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
