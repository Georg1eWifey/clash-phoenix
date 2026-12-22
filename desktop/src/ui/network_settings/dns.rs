use gpui::{App, Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{
    Disableable as _, Sizable as _, WindowExt as _,
    input::{Editor, EditorState, Input, Textarea, TextareaState},
    switch::Switch,
};
use serde_yaml_ng::Mapping;

use crate::core::{handle::Handle, validate::ValidationOutcome};
use crate::feat::DnsOverrideOutcome;
use crate::ui::{
    kit::{self, tr},
    preferences::interaction,
};

use super::fields::{self, Draft, Field, Queue};
use super::model::{
    DnsConfirmationPending, DnsFormValues, build_visual_dns_config, clean_validation_error, default_dns_config_mapping,
    default_dns_yaml, dns_form_from_mapping, malformed_assignment, parse_dns_yaml, serialize_mapping_yaml,
};
use super::widgets::{
    Tone, banner, card_title, divider, field_block, ghost_button, segmented_frame, segmented_item, setting_row,
    status_pill,
};
use super::{NetworkSettings, SaveState, Snapshot};

/// Single-line inputs: label key, fallback, placeholder.
const TEXTS: [(&str, &str, &str); 4] = [
    ("settings.modals.dns.fields.listen", "DNS Listen", ":53"),
    (
        "settings.modals.dns.fields.fakeIpRange",
        "Fake IP Range",
        "198.18.0.1/16",
    ),
    (
        "settings.modals.dns.fields.fakeIpRange6",
        "Fake IP Range (IPv6)",
        "fdfe:dcba:9876::1/64",
    ),
    ("settings.modals.dns.fields.geoipCode", "GeoIP Code", "CN"),
];

/// Multi-value inputs: key prefix, fallback label, placeholder.
const LISTS: [(&str, &str, &str); 10] = [
    ("defaultNameserver", "Default Nameserver", "system, 223.6.6.6, 8.8.8.8"),
    ("nameserver", "Nameserver", "8.8.8.8, https://doh.pub/dns-query"),
    ("fallback", "Fallback", "https://dns.google/dns-query"),
    ("proxy", "Proxy Server Nameserver", "https://doh.pub/dns-query"),
    ("directNameserver", "Direct Nameserver", "system, 223.6.6.6"),
    ("fakeIpFilter", "Fake IP Filter", "*.lan, *.local"),
    (
        "nameserverPolicy",
        "Nameserver Policy",
        "+.arpa=10.0.0.1, rule-set:cn=https://doh.pub/dns-query",
    ),
    ("fallbackIpCidr", "Fallback IP CIDR", "240.0.0.0/4, 0.0.0.0/32"),
    ("fallbackDomain", "Fallback Domain", "+.google.com, +.facebook.com"),
    ("hosts", "Hosts", "*.clash.dev=127.0.0.1, test.com=1.1.1.1;2.2.2.2"),
];

/// Switches: key prefix (empty for the plain `enable` label) and fallback label.
const FLAGS: [(&str, &str); 8] = [
    ("", "Enable DNS"),
    ("ipv6", "IPv6"),
    ("preferH3", "Prefer H3"),
    ("respectRules", "Respect Rules"),
    ("useHosts", "Use Hosts"),
    ("useSystemHosts", "Use System Hosts"),
    ("directPolicy", "Direct Nameserver Follow Policy"),
    ("geoipFiltering", "GeoIP Filtering"),
];

/// Indexes into [`LISTS`] of the `key=value` lists.
const POLICY: usize = 6;
const HOSTS: usize = 9;

const ENHANCED_MODES: [&str; 2] = ["fake-ip", "redir-host"];
const FILTER_MODES: [&str; 2] = ["blacklist", "whitelist"];

fn texts(values: &DnsFormValues) -> [String; 4] {
    [
        values.listen.clone(),
        values.fake_ip_range.clone(),
        values.fake_ip_range6.clone(),
        values.fallback_geoip_code.clone(),
    ]
}

fn lists(values: &DnsFormValues) -> [String; 10] {
    [
        values.default_nameserver.clone(),
        values.nameserver.clone(),
        values.fallback.clone(),
        values.proxy_server_nameserver.clone(),
        values.direct_nameserver.clone(),
        values.fake_ip_filter.clone(),
        values.nameserver_policy.clone(),
        values.fallback_ipcidr.clone(),
        values.fallback_domain.clone(),
        values.hosts.clone(),
    ]
}

const fn flags(values: &DnsFormValues) -> [bool; 8] {
    [
        values.enable,
        values.ipv6,
        values.prefer_h3,
        values.respect_rules,
        values.use_hosts,
        values.use_system_hosts,
        values.direct_nameserver_follow_policy,
        values.fallback_geoip,
    ]
}

fn compose(
    texts: [String; 4],
    lists: [String; 10],
    flags: [bool; 8],
    enhanced_mode: String,
    filter_mode: String,
) -> DnsFormValues {
    let [listen, fake_ip_range, fake_ip_range6, fallback_geoip_code] = texts;
    let [
        default_nameserver,
        nameserver,
        fallback,
        proxy_server_nameserver,
        direct_nameserver,
        fake_ip_filter,
        nameserver_policy,
        fallback_ipcidr,
        fallback_domain,
        hosts,
    ] = lists;
    let [
        enable,
        ipv6,
        prefer_h3,
        respect_rules,
        use_hosts,
        use_system_hosts,
        direct_nameserver_follow_policy,
        fallback_geoip,
    ] = flags;
    DnsFormValues {
        enable,
        listen,
        enhanced_mode,
        fake_ip_range,
        fake_ip_range6,
        fake_ip_filter_mode: filter_mode,
        prefer_h3,
        respect_rules,
        use_hosts,
        use_system_hosts,
        ipv6,
        fake_ip_filter,
        default_nameserver,
        nameserver,
        fallback,
        proxy_server_nameserver,
        direct_nameserver,
        direct_nameserver_follow_policy,
        fallback_geoip,
        fallback_geoip_code,
        fallback_ipcidr,
        fallback_domain,
        nameserver_policy,
        hosts,
    }
}

enum SaveOutcome {
    Saved,
    Invalid(String),
}

pub(super) struct State {
    texts: [Field; 4],
    lists: [Field<TextareaState>; 10],
    flags: [Draft<bool>; 8],
    enhanced_mode: Draft<String>,
    filter_mode: Draft<String>,
    yaml: Field<EditorState>,
    yaml_mode: bool,
    /// Persisted file content as config and form values.
    file: (Mapping, DnsFormValues),
    /// What visual edits are diffed against, so untouched keys and the legacy layout survive.
    origin: (Mapping, DnsFormValues),
    file_exists: bool,
    parse_error: Option<String>,
    saving: bool,
    toggling: bool,
    confirmation: Option<DnsConfirmationPending>,
    flushing: Option<&'static str>,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let defaults = (default_dns_config_mapping(), DnsFormValues::default());
        Self {
            texts: TEXTS.map(|(_, _, placeholder)| fields::input(queue, placeholder, window, cx)),
            lists: LISTS.map(|(_, _, placeholder)| fields::textarea(queue, placeholder, 2, window, cx)),
            flags: Default::default(),
            enhanced_mode: Draft::default(),
            filter_mode: Draft::default(),
            yaml: fields::editor(queue, "yaml", window, cx),
            yaml_mode: false,
            file: defaults.clone(),
            origin: defaults,
            file_exists: false,
            parse_error: None,
            saving: false,
            toggling: false,
            confirmation: None,
            flushing: None,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        let clean = !self.dirty(cx);
        let raw = snap.dns_file.clone().unwrap_or_else(default_dns_yaml);
        let (config, values, parse_error) = match parse_dns_yaml(&raw) {
            Ok(config) => {
                let values = dns_form_from_mapping(&config);
                (config, values, None)
            }
            Err(error) => (default_dns_config_mapping(), DnsFormValues::default(), Some(error)),
        };
        for (field, value) in self.texts.iter_mut().zip(texts(&values)) {
            field.sync(value, cx);
        }
        for (field, value) in self.lists.iter_mut().zip(lists(&values)) {
            field.sync(value, cx);
        }
        for (flag, value) in self.flags.iter_mut().zip(flags(&values)) {
            flag.sync(value);
        }
        self.enhanced_mode.sync(values.enhanced_mode.clone());
        self.filter_mode.sync(values.fake_ip_filter_mode.clone());
        self.yaml.sync(raw, cx);
        self.file = (config, values);
        if clean {
            self.origin = self.file.clone();
            // Unparsable content can only be fixed as text.
            if parse_error.is_some() {
                self.yaml_mode = true;
            }
        }
        self.file_exists = snap.dns_file.is_some();
        self.parse_error = parse_error;
    }

    pub(super) fn reconcile_profile(&mut self, snap: &Snapshot) {
        let profile = snap.profile.as_ref().map(|(uid, _)| uid);
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| profile != Some(&pending.profile_uid))
        {
            self.confirmation = None;
        }
    }

    fn form(&self, cx: &App) -> DnsFormValues {
        compose(
            self.texts.each_ref().map(|field| field.trimmed(cx)),
            self.lists.each_ref().map(|field| field.value(cx)),
            self.flags.each_ref().map(|flag| flag.value),
            self.enhanced_mode.value.clone(),
            self.filter_mode.value.clone(),
        )
    }

    /// Display values without touching the persisted baseline.
    fn show(&mut self, values: &DnsFormValues, cx: &App) {
        for (field, value) in self.texts.iter().zip(texts(values)) {
            field.set(value, cx);
        }
        for (field, value) in self.lists.iter().zip(lists(values)) {
            field.set(value, cx);
        }
        for (flag, value) in self.flags.iter_mut().zip(flags(values)) {
            flag.value = value;
        }
        self.enhanced_mode.value = values.enhanced_mode.clone();
        self.filter_mode.value = values.fake_ip_filter_mode.clone();
    }

    fn dirty(&self, cx: &App) -> bool {
        self.texts.iter().any(|field| field.dirty(cx))
            || self.lists.iter().any(|field| field.dirty(cx))
            || self.flags.iter().any(Draft::dirty)
            || self.enhanced_mode.dirty()
            || self.filter_mode.dirty()
            || self.yaml.dirty(cx)
            || self.origin.0 != self.file.0
    }

    fn discard(&mut self, cx: &App) {
        for field in &self.texts {
            field.reset(cx);
        }
        for field in &self.lists {
            field.reset(cx);
        }
        for flag in &mut self.flags {
            flag.reset();
        }
        self.enhanced_mode.reset();
        self.filter_mode.reset();
        self.yaml.reset(cx);
        self.origin = self.file.clone();
    }

    /// The config the active editor describes.
    fn config(&self, cx: &App) -> Result<Mapping, String> {
        if self.yaml_mode {
            return parse_dns_yaml(&self.yaml.value(cx));
        }
        let form = self.form(cx);
        for (index, raw) in [(POLICY, &form.nameserver_policy), (HOSTS, &form.hosts)] {
            if let Some(entry) = malformed_assignment(raw) {
                let (key, fallback, _) = LISTS[index];
                return Err(format!(
                    "{}: {entry}",
                    tr(&format!("settings.modals.dns.fields.{key}.label"), fallback)
                ));
            }
        }
        Ok(build_visual_dns_config(&self.origin.0, &self.origin.1, &form))
    }

    pub(super) fn save_state(&self, read_error: Option<&String>, cx: &App) -> SaveState {
        SaveState {
            id: "dns-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            // Saving over an unreadable file would discard it.
            error: self.config(cx).err().or_else(|| read_error.cloned()),
            discard: |this, cx| this.dns.discard(cx),
            save: NetworkSettings::save_dns,
        }
    }

    fn set_yaml_mode(&mut self, yaml: bool, cx: &App) {
        if self.yaml_mode == yaml {
            return;
        }
        if yaml {
            // Untouched forms keep the file text, comments included.
            if self.form(cx) != self.origin.1 {
                match self.config(cx) {
                    Ok(config) => self.yaml.set(serialize_mapping_yaml(&config), cx),
                    Err(error) => {
                        kit::error(error);
                        return;
                    }
                }
            }
        } else {
            match parse_dns_yaml(&self.yaml.value(cx)) {
                Ok(config) => {
                    let values = dns_form_from_mapping(&config);
                    self.show(&values, cx);
                    self.origin = (config, values);
                }
                Err(error) => {
                    kit::error(format!(
                        "{}: {error}",
                        tr("settings.modals.dns.errors.invalidYaml", "Invalid YAML format")
                    ));
                    return;
                }
            }
        }
        self.yaml_mode = yaml;
    }

    fn reset_defaults(&mut self, cx: &App) {
        let values = DnsFormValues::default();
        self.show(&values, cx);
        self.yaml.set(default_dns_yaml(), cx);
        self.origin = (default_dns_config_mapping(), values);
    }
}

impl gpui::EventEmitter<DnsConfirmationPending> for NetworkSettings {}

impl NetworkSettings {
    pub(super) fn dns_control(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let enabled =
            self.loaded && self.snap.profile.is_some() && !self.dns.toggling && self.dns.confirmation.is_none();
        interaction::focus_ring(
            kit::toggle(
                "profile-dns",
                self.dns_override_enabled(),
                enabled,
                cx,
                cx.listener(|view, checked: &bool, _, cx| view.set_dns_override(*checked, None, cx)),
            ),
            cx,
        )
    }

    pub(super) fn confirm_dns(
        &mut self,
        owner: &gpui::Entity<Self>,
        pending: &DnsConfirmationPending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = owner.downgrade();
        let pending = pending.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let confirm = owner.clone();
            let cancel = owner.clone();
            let expected = pending.clone();
            let dismissed = pending.clone();
            dialog
                .centered()
                .entrance(gpui_component::dialog::DialogEntrance::Fade)
                .width(px(460.))
                .show_cancel(true)
                .title(tr("settings.modals.dns.protection.title", "Enable DNS Overwrite?"))
                .description(tr(
                    "settings.modals.dns.protection.message",
                    "This subscription contains custom DNS settings. Enable DNS Overwrite anyway?",
                ))
                .ok_text(tr("settings.modals.dns.protection.enableAnyway", "Enable anyway"))
                .cancel_text(tr("settings.modals.dns.protection.keepDisabled", "Keep disabled"))
                .on_ok(move |_, _, cx| {
                    let _ = confirm.update(cx, |view, cx| {
                        if view.dns.confirmation.as_ref() == Some(&expected) {
                            view.dns.confirmation = None;
                            view.set_dns_override(true, Some(expected.source.clone()), cx);
                        }
                    });
                    true
                })
                .on_close(move |_, _, cx| {
                    let _ = cancel.update(cx, |view, cx| {
                        if view.dns.confirmation.as_ref() == Some(&dismissed) {
                            view.dns.confirmation = None;
                            cx.notify();
                        }
                    });
                })
        });
    }

    fn dns_override_enabled(&self) -> bool {
        let verge = &self.snap.verge;
        self.snap.profile.as_ref().is_some_and(|(uid, _)| {
            verge
                .profile_dns_settings
                .get(uid.as_str())
                .map(|settings| settings.enabled)
                .or(verge.enable_dns_settings)
                .unwrap_or(false)
        })
    }

    pub(super) fn render_dns(&self, cx: &mut Context<Self>) -> Div {
        kit::column()
            .child(self.dns_override_card(cx))
            .child(self.dns_editor_card(cx))
    }

    fn dns_override_card(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.dns;
        let enabled = self.dns_override_enabled();
        let profile = self.snap.profile.as_ref();
        let blocked = state.toggling || state.confirmation.is_some() || profile.is_none();
        let profile_label = profile.map_or_else(
            || "No active profile".to_owned(),
            |(uid, name)| if name.is_empty() { uid.clone() } else { name.clone() },
        );
        let mut card = kit::card(cx)
            .child(card_title(
                tr("settings.modals.dns.dialog.title", "DNS Overwrite"),
                Some(
                    tr(
                        "settings.modals.dns.dialog.profileScope",
                        "The DNS override switch is saved separately for each profile and applies only to that profile.",
                    )
                    .into(),
                ),
                Some(status_pill(profile_label, Tone::Neutral, cx).into_any_element()),
                cx,
            ))
            .child(setting_row(
                tr("settings.sections.clash.form.fields.dnsOverwrite", "DNS Overwrite"),
                Some(
                    tr(
                        "settings.modals.dns.dialog.warning",
                        "If you are not familiar with these settings, please do not modify them and keep DNS Overwrite disabled",
                    )
                    .into(),
                ),
                Switch::new("dns-override")
                    .checked(enabled)
                    .disabled(blocked || (!enabled && !state.file_exists))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| this.set_dns_override(*checked, None, cx))),
                cx,
            ));
        if !enabled && !state.file_exists {
            card = card.child(kit::muted(
                "Save the DNS settings below before enabling DNS Overwrite.",
                cx,
            ));
        }
        let running = self.snap.core_running();
        let flush = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            ghost_button(id, label)
                .loading(state.flushing == Some(id))
                .disabled(state.flushing.is_some() || !running)
                .on_click(cx.listener(move |this, _, _, cx| this.flush_dns_cache(id, cx)))
        };
        card.child(divider(cx)).child(setting_row(
            "DNS Cache",
            Some("Clear cached DNS answers and Fake-IP mappings in the running core.".into()),
            kit::row()
                .child(flush("dns-flush", "Flush DNS", cx))
                .child(flush("dns-flush-fakeip", "Flush Fake-IP", cx)),
            cx,
        ))
    }

    fn dns_editor_card(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.dns;
        let saving = state.saving;
        let modes = segmented_frame(cx)
            .child(
                segmented_item(("dns-mode", 0usize), "Visual", !state.yaml_mode, saving).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dns.set_yaml_mode(false, cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                segmented_item(("dns-mode", 1usize), "YAML", state.yaml_mode, saving).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dns.set_yaml_mode(true, cx);
                        cx.notify();
                    },
                )),
            );
        let header = card_title(
            tr("settings.modals.dns.sections.general", "DNS Settings"),
            Some("Stored in dns_config.yaml and applied while DNS Overwrite is enabled.".into()),
            Some(
                kit::row()
                    .child(modes)
                    .child(
                        ghost_button("dns-defaults", tr("shared.actions.resetToDefault", "Reset to Default"))
                            .disabled(saving)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dns.reset_defaults(cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            ),
            cx,
        );
        let mut card = kit::card(cx).child(header);
        if let Some(error) = &self.snap.dns_error {
            card = card.child(banner(
                Tone::Danger,
                None,
                format!("Failed to read the DNS config: {error}"),
                None,
                cx,
            ));
        } else if let Some(error) = &state.parse_error {
            card = card.child(banner(
                Tone::Danger,
                Some(tr("settings.modals.dns.errors.invalidYaml", "Invalid YAML format").into()),
                error.clone(),
                None,
                cx,
            ));
        }
        if state.yaml_mode {
            card.child(Editor::new(&state.yaml.input).small().h(px(360.)).disabled(saving))
        } else {
            card.child(self.dns_form(cx))
        }
    }

    fn dns_form(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.dns;
        let saving = state.saving;
        let flag = |index: usize, cx: &mut Context<Self>| {
            let (key, fallback) = FLAGS[index];
            let (label, description) = if key.is_empty() {
                (tr("settings.modals.dns.fields.enable", fallback), None)
            } else {
                (
                    tr(&format!("settings.modals.dns.fields.{key}.label"), fallback),
                    Some(tr(&format!("settings.modals.dns.fields.{key}.description"), ""))
                        .filter(|text| !text.is_empty()),
                )
            };
            setting_row(
                label,
                description.map(Into::into),
                Switch::new(("dns-flag", index))
                    .checked(state.flags[index].value)
                    .disabled(saving)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.dns.flags[index].value = *checked;
                        cx.notify();
                    })),
                cx,
            )
        };
        let text = |index: usize, cx: &App| {
            let (key, fallback, _) = TEXTS[index];
            setting_row(
                tr(key, fallback),
                None,
                div()
                    .w(px(240.))
                    .child(Input::new(&state.texts[index].input).small().disabled(saving)),
                cx,
            )
        };
        let list = |index: usize, cx: &App| {
            let (key, fallback, _) = LISTS[index];
            field_block(
                tr(&format!("settings.modals.dns.fields.{key}.label"), fallback),
                Some(tr(&format!("settings.modals.dns.fields.{key}.description"), ""))
                    .filter(|text| !text.is_empty())
                    .map(Into::into),
                Textarea::new(&state.lists[index].input)
                    .small()
                    .h(px(56.))
                    .disabled(saving),
                cx,
            )
        };
        let choice = |id: &'static str,
                      options: [&'static str; 2],
                      current: &str,
                      set: fn(&mut Self) -> &mut Draft<String>,
                      cx: &mut Context<Self>| {
            segmented_frame(cx).children(options.into_iter().enumerate().map(|(index, option)| {
                segmented_item((id, index), option, current == option, saving).on_click(cx.listener(
                    move |this, _, _, cx| {
                        set(this).value = option.to_owned();
                        cx.notify();
                    },
                ))
            }))
        };
        let enhanced = choice(
            "dns-enhanced",
            ENHANCED_MODES,
            &state.enhanced_mode.value,
            |this| &mut this.dns.enhanced_mode,
            cx,
        );
        let filter = choice(
            "dns-filter-mode",
            FILTER_MODES,
            &state.filter_mode.value,
            |this| &mut this.dns.filter_mode,
            cx,
        );

        let mut form = kit::column().gap_2();
        for index in 0..6 {
            form = form.child(flag(index, cx));
        }
        form = form
            .child(divider(cx))
            .child(text(0, cx))
            .child(setting_row(
                tr("settings.modals.dns.fields.enhancedMode", "Enhanced Mode"),
                None,
                enhanced,
                cx,
            ))
            .child(text(1, cx))
            .child(text(2, cx))
            .child(setting_row(
                tr("settings.modals.dns.fields.fakeIpFilterMode", "Fake IP Filter Mode"),
                None,
                filter,
                cx,
            ))
            .child(list(5, cx))
            .child(divider(cx));
        for index in 0..5 {
            form = form.child(list(index, cx));
        }
        form = form
            .child(flag(6, cx))
            .child(list(6, cx))
            .child(divider(cx))
            .child(kit::heading(tr(
                "settings.modals.dns.sections.fallbackFilter",
                "Fallback Filter Settings",
            )));
        form.child(flag(7, cx))
            .child(text(3, cx))
            .child(list(7, cx))
            .child(list(8, cx))
            .child(divider(cx))
            .child(kit::heading(tr("settings.modals.dns.sections.hosts", "Hosts Settings")))
            .child(list(9, cx))
    }

    fn set_dns_override(&mut self, enable: bool, confirmation: Option<String>, cx: &mut Context<Self>) {
        let Some((uid, _)) = self.snap.profile.clone() else {
            return;
        };
        if self.dns.toggling {
            return;
        }
        self.dns.toggling = true;
        let profile_uid = uid.clone();
        kit::run(
            cx,
            async move { Ok(crate::cmd::set_dns_override(uid, enable, confirmation).await?) },
            move |this, result, cx| {
                this.dns.toggling = false;
                match result {
                    Ok(DnsOverrideOutcome::Applied) => this.dns.confirmation = None,
                    Ok(DnsOverrideOutcome::ConfirmationRequired { source }) => {
                        if this.snap.profile.as_ref().is_some_and(|(uid, _)| *uid == profile_uid) {
                            let pending = DnsConfirmationPending {
                                profile_uid,
                                source: source.to_string(),
                            };
                            this.dns.confirmation = Some(pending.clone());
                            cx.emit(pending);
                        }
                    }
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    fn flush_dns_cache(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.dns.flushing.is_some() {
            return;
        }
        self.dns.flushing = Some(id);
        let fake_ip = id == "dns-flush-fakeip";
        kit::run(
            cx,
            async move {
                let mihomo = Handle::mihomo();
                if fake_ip {
                    mihomo.flush_fakeip().await?
                } else {
                    mihomo.flush_dns().await?
                }
                Ok(())
            },
            |this, result, _| {
                this.dns.flushing = None;
                match result {
                    Ok(()) => kit::notice("Cache flushed"),
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn save_dns(&mut self, cx: &mut Context<Self>) {
        let config = match self.dns.config(cx) {
            Ok(config) => config,
            Err(error) => {
                kit::error(error);
                return;
            }
        };
        let apply = self.dns_override_enabled();
        self.dns.saving = true;
        let saved = config.clone();
        kit::run(
            cx,
            async move {
                crate::cmd::save_dns_config(config).await?;
                let message = match crate::cmd::validate_dns_config().await? {
                    ValidationOutcome::Valid => None,
                    ValidationOutcome::Invalid { message, .. } => Some(clean_validation_error(&message)),
                    _ => Some("Configuration validation skipped".to_owned()),
                };
                if let Some(message) = message {
                    return Ok(SaveOutcome::Invalid(message));
                }
                if apply {
                    crate::cmd::apply_dns_config(true).await?;
                }
                Ok(SaveOutcome::Saved)
            },
            move |this, result, cx| {
                this.dns.saving = false;
                let config_error = tr("settings.modals.dns.messages.configError", "DNS configuration error:");
                match result {
                    Ok(SaveOutcome::Saved) => {
                        // Show the stored form so the refreshed baseline reads as clean.
                        let values = dns_form_from_mapping(&saved);
                        this.dns.show(&values, cx);
                        this.dns.yaml.set(serialize_mapping_yaml(&saved), cx);
                        this.dns.origin = (saved, values);
                        kit::notice(tr("settings.modals.dns.messages.saved", "DNS settings saved"));
                    }
                    Ok(SaveOutcome::Invalid(message)) => kit::error(format!("{config_error} {message}")),
                    Err(err) => kit::error(format!("{config_error} {err}")),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
