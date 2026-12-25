use gpui::{Context, Div, IntoElement as _, ParentElement as _, SharedString, Window};
use gpui_component::{Disableable as _, switch::Switch};

use super::form::{Control, Editable, Label, Row, SectionForm};
use super::model::TunDraft;
use super::validation::{DEFAULT_DNS_HIJACK, are_valid_ip_cidrs, parse_mtu, split_delimited_list};
use super::widgets::{active_pill, card_title, chip_wrap, reset_button, setting, status_pill};
use super::{NetworkSettings, Snapshot};
use crate::core::validate::ValidationOutcome;
use crate::ui::{
    kit::{self, Tone},
    locale::{t, validate_key},
};

const fn key(key: &'static str) -> Label {
    Label::Key(validate_key(key))
}

const fn row(label: &'static str, control: Control<TunDraft>) -> Row<TunDraft> {
    Row::new(key(label), control)
}

const ROWS: &[Row<TunDraft>] = &[
    row(
        "settings.modals.tun.fields.stack",
        Control::Choice(
            &[
                ("system", "System"),
                ("gvisor", "gVisor"),
                ("mixed", "Mixed"),
                ("mips", "Mips"),
            ],
            |tun| &mut tun.stack,
        ),
    ),
    row(
        "settings.modals.tun.fields.dnsMode",
        Control::Choice(
            &[
                ("", "Auto"),
                ("disabled", "Disabled"),
                ("native", "Native"),
                ("hijack", "Hijack"),
            ],
            |tun| &mut tun.dns_mode,
        ),
    )
    .hint(key("settings.modals.tun.tooltips.dnsMode")),
    row(
        "settings.modals.tun.fields.device",
        Control::Line(220., super::validation::default_tun_device(), |tun| &mut tun.device),
    )
    .hint(Label::Text(if cfg!(target_os = "macos") {
        "Default: utun1024"
    } else {
        "Default: Mihomo"
    })),
    Row::DIVIDER,
    row(
        "settings.modals.tun.fields.autoRoute",
        Control::Switch(|tun| tun.auto_route, |tun, on| tun.auto_route = on),
    ),
    #[cfg(target_os = "linux")]
    row(
        "settings.modals.tun.fields.autoRedirect",
        Control::Switch(
            |tun| tun.auto_route && tun.auto_redirect,
            |tun, on| tun.auto_redirect = on,
        ),
    )
    .hint(key("settings.modals.tun.tooltips.autoRedirect"))
    .needs(|tun| tun.auto_route),
    row(
        "settings.modals.tun.fields.strictRoute",
        Control::Switch(|tun| tun.strict_route, |tun, on| tun.strict_route = on),
    ),
    row(
        "settings.modals.tun.fields.autoDetectInterface",
        Control::Switch(
            |tun| tun.auto_detect_interface,
            |tun, on| tun.auto_detect_interface = on,
        ),
    ),
    Row::DIVIDER,
    row(
        "settings.modals.tun.fields.dnsHijack",
        Control::Line(240., DEFAULT_DNS_HIJACK, |tun| &mut tun.dns_hijack),
    )
    .hint(key("settings.modals.tun.tooltips.dnsHijack")),
    row(
        "settings.modals.tun.fields.mtu",
        Control::Line(120., "1500", |tun| &mut tun.mtu),
    )
    .hint(Label::Text("576 - 65535, blank uses 1500")),
    row(
        "settings.modals.tun.fields.routeExcludeAddress",
        Control::Area(64., "192.168.0.0/16, fd00::/8", |tun| &mut tun.route_exclude_address),
    )
    .hint(key("settings.modals.tun.messages.routeExcludeAddressHint"))
    .needs(|tun| tun.auto_route),
];

pub(super) fn form(window: &mut Window, cx: &mut Context<NetworkSettings>) -> SectionForm<TunDraft> {
    SectionForm::new("tun", TunDraft::default(), |view| &mut view.tun).with_rows(ROWS, window, cx)
}

impl Editable for TunDraft {
    fn load(snap: &Snapshot) -> Self {
        Self::from_mapping(snap.effective("tun"))
    }

    fn invalid(&self, _: &Self) -> Option<SharedString> {
        let routes = split_delimited_list(&self.route_exclude_address);
        if self.auto_route && !are_valid_ip_cidrs(&routes) {
            return Some(t!("settings.modals.tun.messages.invalidRouteExcludeAddress"));
        }
        parse_mtu(&self.mtu).err()
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let patch = view.tun.value().to_patch();
        // What the runtime will report back, so the saved draft reads as clean.
        let stored = Self::from_mapping(&patch);
        view.tun.write(
            async move {
                crate::feat::patch_clash(&patch).await?;
                // The patch is persisted; a failed reload is reported separately.
                Ok(crate::feat::enhance_profiles().await)
            },
            move |view, result, _| match result {
                Ok(reload) => {
                    view.tun.show(stored);
                    match reload {
                        Ok(ValidationOutcome::Valid) => kit::notice(t!("settings.modals.tun.messages.applied")),
                        Ok(outcome) => kit::error(outcome),
                        Err(err) => kit::error(err),
                    }
                }
                Err(err) => kit::error(err),
            },
            cx,
        );
    }
}

impl NetworkSettings {
    pub(super) fn render_tun(&self, cx: &Context<Self>) -> Div {
        let run = self.snap.run_state.as_ref();
        let status = self.system_status(true);
        let requested = self.switching[1].unwrap_or_else(|| self.snap.verge.enable_tun_mode.unwrap_or(false));
        let capability = match run {
            Some(run) if run.service_usable => status_pill("Service Mode", Tone::Success, cx),
            Some(run) if run.is_admin => status_pill("Admin Mode", Tone::Primary, cx),
            _ => status_pill("Service / Admin Required", Tone::Warning, cx),
        };
        let pills = kit::row().child(active_pill(status.active, cx)).child(capability);
        let toggle = Switch::new("tun-enable")
            .checked(requested)
            .disabled(self.switching[1].is_some() || (!status.capable && !requested))
            .on_click(cx.listener(|this, on: &bool, _, cx| this.toggle_system(true, *on, cx)));
        let unavailable = (!status.capable).then(|| {
            let hint = t!("settings.sections.proxyControl.tooltips.tunUnavailable");
            let reason = run
                .and_then(|run| run.service_unavailable_reason.as_deref())
                .filter(|reason| !reason.is_empty());
            let message = reason.map_or_else(|| hint.clone(), |reason| format!("{hint} ({reason})").into());
            kit::banner(Tone::Warning, None, message, None, cx)
        });
        let overview = kit::card(cx)
            .child(card_title(
                t!("settings.modals.tun.title"),
                None,
                Some(pills.into_any_element()),
                cx,
            ))
            .child(setting(
                t!("settings.sections.system.toggles.tunMode"),
                Some(t!("settings.sections.proxyControl.tooltips.tunMode")),
                toggle,
                cx,
            ))
            .children(unavailable);

        let reset = reset_button("tun-defaults")
            .disabled(self.tun.busy())
            .on_click(cx.listener(|this, _, _, cx| {
                this.tun.show(TunDraft::default());
                cx.notify();
            }));
        let routes = split_delimited_list(&self.tun.value().route_exclude_address);
        let config = kit::card(cx)
            .child(card_title(
                t!("settings.modals.tun.title"),
                Some("Saved to the Mihomo TUN settings and applied to the active profile.".into()),
                Some(reset.into_any_element()),
                cx,
            ))
            .children(self.tun.rows(cx))
            .children((!routes.is_empty()).then(|| chip_wrap(routes, cx)));
        kit::column().child(overview).child(config)
    }
}
