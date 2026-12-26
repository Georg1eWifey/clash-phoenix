use gpui::{
    Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{Disableable as _, WindowExt as _, button::ButtonVariants as _, switch::Switch};
use serde_yaml_ng::Mapping;

use super::form::{Control, Label, Row, SaveForm, SaveState, SectionForm, TextInput, follow};
use super::model::{
    DnsConfirmationPending, DnsFormValues, ENHANCED_MODES, FILTER_MODES, build_visual_dns_config,
    clean_validation_error, default_dns_config_mapping, dns_form_from_mapping, malformed_assignment, parse_dns_yaml,
    serialize_mapping_yaml,
};
use super::widgets::{card_title, divider, reset_button, segments, setting, status_pill};
use super::{NetworkSettings, Snapshot};
use crate::core::{handle::Handle, validate::ValidationOutcome};
use crate::feat::DnsOverrideOutcome;
use crate::ui::{
    kit::{self, Tone},
    locale::{t, validate_key},
    preferences::interaction,
};

const fn key(key: &'static str) -> Label {
    Label::Key(validate_key(key))
}

macro_rules! row {
    ($name:literal, $control:expr) => {
        Row::new(key(concat!("settings.modals.dns.fields.", $name, ".label")), $control).hint(key(concat!(
            "settings.modals.dns.fields.",
            $name,
            ".description"
        )))
    };
}

macro_rules! switch {
    ($field:ident) => {
        Control::Switch(|dns: &Dns| dns.form.$field, |dns, on| dns.form.$field = on)
    };
}

macro_rules! list {
    ($field:ident, $placeholder:literal) => {
        Control::Area(56., $placeholder, |dns: &mut Dns| &mut dns.form.$field)
    };
}

macro_rules! line {
    ($label:literal, $field:ident, $placeholder:literal) => {
        Row::new(
            key($label),
            Control::Line(240., $placeholder, |dns: &mut Dns| &mut dns.form.$field),
        )
    };
}

const ROWS: &[Row<Dns>] = &[
    Row::new(key("settings.modals.dns.fields.enable"), switch!(enable)),
    row!("ipv6", switch!(ipv6)),
    row!("preferH3", switch!(prefer_h3)),
    row!("respectRules", switch!(respect_rules)),
    row!("useHosts", switch!(use_hosts)),
    row!("useSystemHosts", switch!(use_system_hosts)),
    Row::DIVIDER,
    line!("settings.modals.dns.fields.listen", listen, ":53"),
    Row::new(
        key("settings.modals.dns.fields.enhancedMode"),
        Control::Choice(ENHANCED_MODES, |dns| &mut dns.form.enhanced_mode),
    ),
    line!("settings.modals.dns.fields.fakeIpRange", fake_ip_range, "198.18.0.1/16"),
    line!(
        "settings.modals.dns.fields.fakeIpRange6",
        fake_ip_range6,
        "fdfe:dcba:9876::1/64"
    ),
    Row::new(
        key("settings.modals.dns.fields.fakeIpFilterMode"),
        Control::Choice(FILTER_MODES, |dns| &mut dns.form.fake_ip_filter_mode),
    ),
    row!("fakeIpFilter", list!(fake_ip_filter, "*.lan, *.local")),
    Row::DIVIDER,
    row!(
        "defaultNameserver",
        list!(default_nameserver, "system, 223.6.6.6, 8.8.8.8")
    ),
    row!("nameserver", list!(nameserver, "8.8.8.8, https://doh.pub/dns-query")),
    row!("fallback", list!(fallback, "https://dns.google/dns-query")),
    row!("proxy", list!(proxy_server_nameserver, "https://doh.pub/dns-query")),
    row!("directNameserver", list!(direct_nameserver, "system, 223.6.6.6")),
    row!("directPolicy", switch!(direct_nameserver_follow_policy)),
    row!(
        "nameserverPolicy",
        list!(
            nameserver_policy,
            "+.arpa=10.0.0.1, rule-set:cn=https://doh.pub/dns-query"
        )
    ),
    Row::DIVIDER,
    Row::new(key("settings.modals.dns.sections.fallbackFilter"), Control::Heading),
    row!("geoipFiltering", switch!(fallback_geoip)),
    line!("settings.modals.dns.fields.geoipCode", fallback_geoip_code, "CN"),
    row!("fallbackIpCidr", list!(fallback_ipcidr, "240.0.0.0/4, 0.0.0.0/32")),
    row!("fallbackDomain", list!(fallback_domain, "+.google.com, +.facebook.com")),
    Row::DIVIDER,
    Row::new(key("settings.modals.dns.sections.hosts"), Control::Heading),
    row!("hosts", list!(hosts, "*.clash.dev=127.0.0.1, test.com=1.1.1.1;2.2.2.2")),
];

/// Both editors of the same file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Dns {
    form: DnsFormValues,
    yaml: String,
}
follow!(Dns { form, yaml });

/// Carry untouched keys forward when the user has also edited the YAML or reset to defaults.
fn follow_mapping(draft: &mut Mapping, previous: &Mapping, latest: &Mapping) {
    draft.retain(|key, value| latest.contains_key(key) || previous.get(key) != Some(value));
    for (key, next) in latest {
        let old = previous.get(key);
        if draft.get(key) == old {
            draft.insert(key.clone(), next.clone());
        } else if let (Some(local), Some(before), Some(after)) = (
            draft.get_mut(key).and_then(|value| value.as_mapping_mut()),
            old.and_then(|value| value.as_mapping()),
            next.as_mapping(),
        ) {
            follow_mapping(local, before, after);
        }
    }
}

/// A config with the form values it reads as.
#[derive(Clone)]
struct Source {
    config: Mapping,
    form: DnsFormValues,
}

impl Source {
    fn new(config: Mapping) -> Self {
        Self {
            form: dns_form_from_mapping(&config),
            config,
        }
    }

    fn follow_file(&mut self, previous: &Self, latest: &Self) {
        if self.config == previous.config {
            self.clone_from(latest);
        } else if previous.config != latest.config {
            follow_mapping(&mut self.config, &previous.config, &latest.config);
            self.form = dns_form_from_mapping(&self.config);
        }
    }

    fn text(&self) -> Dns {
        Dns {
            form: self.form.clone(),
            yaml: serialize_mapping_yaml(&self.config),
        }
    }
}

pub(super) struct State {
    form: SectionForm<Dns>,
    yaml: TextInput,
    yaml_mode: bool,
    /// Persisted file content.
    file: Source,
    /// What visual edits are diffed against, so untouched keys and the legacy layout survive.
    origin: Source,
    file_exists: bool,
    read_error: Option<SharedString>,
    parse_error: Option<SharedString>,
    toggling: kit::AsyncJob,
    confirmation: Option<DnsConfirmationPending>,
    flush: kit::AsyncJob,
    flushing: &'static str,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let defaults = Source::new(default_dns_config_mapping());
        let mut form = SectionForm::new("dns", defaults.text(), |view| &mut view.dns.form).with_rows(ROWS, window, cx);
        Self {
            yaml: form.code("yaml", |dns| &mut dns.yaml, window, cx),
            form,
            yaml_mode: false,
            file: defaults.clone(),
            origin: defaults,
            file_exists: false,
            read_error: None,
            parse_error: None,
            toggling: kit::AsyncJob::default(),
            confirmation: None,
            flush: kit::AsyncJob::default(),
            flushing: "",
        }
    }

    pub(super) fn flush(&mut self, window: &mut Window, cx: &mut gpui::App) {
        self.form.flush(window, cx);
    }

    /// A profile switch leaves nothing to confirm.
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

    fn dirty(&self) -> bool {
        self.form.dirty() || self.origin.config != self.file.config
    }

    /// The config the active editor describes.
    fn config(&self) -> Result<Mapping, SharedString> {
        let Dns { form, yaml } = self.form.value();
        if self.yaml_mode {
            return parse_dns_yaml(yaml).map_err(Into::into);
        }
        for (label, raw) in [
            (
                t!("settings.modals.dns.fields.nameserverPolicy.label"),
                &form.nameserver_policy,
            ),
            (t!("settings.modals.dns.fields.hosts.label"), &form.hosts),
        ] {
            if let Some(entry) = malformed_assignment(raw) {
                return Err(format!("{label}: {entry}").into());
            }
        }
        Ok(build_visual_dns_config(&self.origin.config, &self.origin.form, form))
    }

    fn set_yaml_mode(&mut self, yaml: bool) {
        if self.yaml_mode == yaml {
            return;
        }
        if yaml {
            // Untouched forms keep the file text, comments included.
            if self.form.value().form != self.origin.form {
                match self.config() {
                    Ok(config) => self.form.edit(|dns| dns.yaml = serialize_mapping_yaml(&config)),
                    Err(error) => return kit::error(error),
                }
            }
        } else {
            match parse_dns_yaml(&self.form.value().yaml) {
                Ok(config) => {
                    self.origin = Source::new(config);
                    self.form.edit(|dns| dns.form.clone_from(&self.origin.form));
                }
                Err(error) => {
                    return kit::error(format!("{}: {error}", t!("settings.modals.dns.errors.invalidYaml")));
                }
            }
        }
        self.yaml_mode = yaml;
    }

    fn show(&mut self, config: Mapping) {
        self.origin = Source::new(config);
        self.form.show(self.origin.text());
    }
}

impl SaveForm for State {
    fn load(&mut self, snap: &Snapshot) {
        let clean = !self.dirty();
        let yaml = snap
            .dns_file
            .clone()
            .unwrap_or_else(|| serialize_mapping_yaml(&default_dns_config_mapping()));
        let parsed = parse_dns_yaml(&yaml);
        self.parse_error = parsed.as_ref().err().map(|error| error.clone().into());
        let latest = Source::new(parsed.unwrap_or_else(|_| default_dns_config_mapping()));
        if !clean && !self.yaml_mode && self.parse_error.is_none() {
            self.origin.follow_file(&self.file, &latest);
        }
        self.file = latest;
        self.form.sync(&Dns {
            form: self.file.form.clone(),
            yaml,
        });
        if clean {
            self.origin = self.file.clone();
            // Unparsable content can only be fixed as text.
            self.yaml_mode |= self.parse_error.is_some();
        }
        self.file_exists = snap.dns_file.is_some();
        self.read_error = snap.dns_error.clone().map(Into::into);
    }

    fn save_state(&self) -> SaveState {
        SaveState {
            id: "dns-save",
            dirty: self.dirty(),
            busy: self.form.busy(),
            // Saving over an unreadable file would discard it.
            error: self.config().err().or_else(|| self.read_error.clone()),
            save: NetworkSettings::save_dns,
        }
    }

    fn discard(&mut self) {
        self.form.show(self.form.saved().clone());
        self.origin = self.file.clone();
    }
}

impl gpui::EventEmitter<DnsConfirmationPending> for NetworkSettings {}

impl NetworkSettings {
    pub(super) fn dns_control(&self, cx: &Context<Self>) -> gpui::Stateful<Div> {
        interaction::focus_ring(
            kit::toggle(
                "profile-dns",
                self.dns_override_enabled(),
                self.loaded && !self.dns_override_blocked(),
                cx,
                cx.listener(|view, on: &bool, _, cx| view.set_dns_override(*on, None, cx)),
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
            let (confirm, cancel) = (owner.clone(), owner.clone());
            let (expected, dismissed) = (pending.clone(), pending.clone());
            dialog
                .centered()
                .entrance(gpui_component::dialog::DialogEntrance::Fade)
                .width(px(460.))
                .show_cancel(true)
                .title(t!("settings.modals.dns.protection.title"))
                .description(t!("settings.modals.dns.protection.message"))
                .ok_text(t!("settings.modals.dns.protection.enableAnyway"))
                .cancel_text(t!("settings.modals.dns.protection.keepDisabled"))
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

    fn dns_override_blocked(&self) -> bool {
        self.dns.toggling.busy() || self.dns.confirmation.is_some() || self.snap.profile.is_none()
    }

    pub(super) fn render_dns(&self, cx: &Context<Self>) -> Div {
        kit::column()
            .child(self.dns_override_card(cx))
            .child(self.dns_editor_card(cx))
    }

    fn dns_override_card(&self, cx: &Context<Self>) -> Div {
        let state = &self.dns;
        let enabled = self.dns_override_enabled();
        let missing = !enabled && !state.file_exists;
        let profile = match &self.snap.profile {
            Some((uid, name)) if name.is_empty() => uid.clone(),
            Some((_, name)) => name.clone(),
            None => "No active profile".to_owned(),
        };
        let toggle = Switch::new("dns-override")
            .checked(enabled)
            .disabled(self.dns_override_blocked() || missing)
            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_dns_override(*on, None, cx)));
        let flush = |id: &'static str, label: &'static str| {
            kit::button(id, label)
                .ghost()
                .disabled(state.flush.busy() || !self.snap.core_running())
                .when(state.flush.busy() && state.flushing == id, kit::loading_button)
                .on_click(cx.listener(move |this, _, _, cx| this.flush_dns_cache(id, cx)))
        };
        kit::card(cx)
            .child(card_title(
                t!("settings.modals.dns.dialog.title"),
                Some(t!("settings.modals.dns.dialog.profileScope")),
                Some(status_pill(profile, Tone::Neutral, cx).into_any_element()),
                cx,
            ))
            .child(setting(
                t!("settings.sections.clash.form.fields.dnsOverwrite"),
                Some(t!("settings.modals.dns.dialog.warning")),
                toggle,
                cx,
            ))
            .when(missing, |card| {
                card.child(kit::muted(
                    "Save the DNS settings below before enabling DNS Overwrite.",
                    cx,
                ))
            })
            .child(divider(cx))
            .child(setting(
                "DNS Cache",
                Some("Clear cached DNS answers and Fake-IP mappings in the running core.".into()),
                kit::row()
                    .child(flush("dns-flush", "Flush DNS"))
                    .child(flush("dns-flush-fakeip", "Flush Fake-IP")),
                cx,
            ))
    }

    fn dns_editor_card(&self, cx: &Context<Self>) -> Div {
        let state = &self.dns;
        let saving = state.form.busy();
        let modes = [(false, "Visual"), (true, "YAML")];
        let modes = segments(
            "dns-mode",
            modes.map(|(yaml, name)| (yaml, name.into(), yaml == state.yaml_mode, saving)),
            |view, yaml, _| view.dns.set_yaml_mode(*yaml),
            cx,
        );
        let reset = reset_button("dns-defaults")
            .disabled(saving)
            .on_click(cx.listener(|this, _, _, cx| {
                this.dns.show(default_dns_config_mapping());
                cx.notify();
            }));
        let error = match (&state.read_error, &state.parse_error) {
            (Some(error), _) => Some((None, format!("Failed to read the DNS config: {error}").into())),
            (None, Some(error)) => Some((Some(t!("settings.modals.dns.errors.invalidYaml")), error.clone())),
            (None, None) => None,
        };
        kit::card(cx)
            .child(card_title(
                t!("settings.modals.dns.sections.general"),
                Some("Stored in dns_config.yaml and applied while DNS Overwrite is enabled.".into()),
                Some(kit::row().child(modes).child(reset).into_any_element()),
                cx,
            ))
            .children(error.map(|(title, error)| kit::banner(Tone::Error, title, error, None, cx)))
            .map(|card| {
                if state.yaml_mode {
                    card.child(state.yaml.sized(360., saving))
                } else {
                    card.child(kit::column().gap_2().children(state.form.rows(cx)))
                }
            })
    }

    fn set_dns_override(&self, enable: bool, confirmation: Option<String>, cx: &mut Context<Self>) {
        let Some((uid, _)) = self.snap.profile.clone().filter(|_| !self.dns.toggling.busy()) else {
            return;
        };
        let profile_uid = uid.clone();
        self.dns.toggling.start(
            cx,
            async move { crate::feat::set_dns_override(uid.into(), enable, confirmation.map(Into::into)).await },
            move |this, result, cx| {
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
                    Err(err) => kit::error(format!("{err:#}")),
                }
                this.refresh(cx);
            },
        );
    }

    fn flush_dns_cache(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.dns.flush.busy() {
            return;
        }
        self.dns.flushing = id;
        self.dns.flush.run(
            cx,
            async move {
                let mihomo = Handle::mihomo();
                if id == "dns-flush-fakeip" {
                    mihomo.flush_fakeip().await?
                } else {
                    mihomo.flush_dns().await?
                }
                Ok(())
            },
            |_, (), _| kit::notice("Cache flushed"),
        );
    }

    fn save_dns(&mut self, cx: &mut Context<Self>) {
        let Ok(config) = self.dns.config() else {
            return;
        };
        let apply = self.dns_override_enabled();
        let saved = config.clone();
        self.dns.form.write(
            async move {
                crate::feat::save_dns_config(&config).await?;
                let invalid = match crate::feat::validate_dns_config().await? {
                    ValidationOutcome::Valid => None,
                    ValidationOutcome::Invalid { message, .. } => Some(clean_validation_error(&message)),
                    _ => Some("Configuration validation skipped".to_owned()),
                };
                if invalid.is_none() && apply {
                    crate::feat::apply_dns_config().await?;
                }
                Ok(invalid)
            },
            move |this, result, _| {
                let failed = t!("settings.modals.dns.messages.configError");
                match result {
                    Ok(None) => {
                        // Show the stored form so the refreshed baseline reads as clean.
                        this.dns.show(saved);
                        kit::notice(t!("settings.modals.dns.messages.saved"));
                    }
                    Ok(Some(message)) => kit::error(format!("{failed} {message}")),
                    Err(err) => kit::error(format!("{failed} {err:#}")),
                }
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::form::Follow as _;
    use super::*;

    #[test]
    fn visual_save_keeps_external_dns_keys_after_a_dirty_refresh() -> Result<(), String> {
        let origin = Source::new(parse_dns_yaml("dns: {enable: true, custom: old}")?);
        let mut draft = origin.text();
        draft.form.enable = false;
        let latest = Source::new(parse_dns_yaml(
            "dns: {enable: true, ipv6: false, custom: new, extra: [1, 2]}",
        )?);
        let saved = latest.text();
        let mut visual = origin.clone();
        visual.follow_file(&origin, &latest);
        draft.follow(&origin.text(), &saved);
        let config = build_visual_dns_config(&visual.config, &visual.form, &draft.form);
        assert_eq!(
            config,
            parse_dns_yaml("dns: {enable: false, ipv6: false, custom: new, extra: [1, 2]}")?
        );
        Ok(())
    }

    #[test]
    fn yaml_edits_and_external_keys_survive_a_return_to_visual_mode() -> Result<(), String> {
        let previous = Source::new(parse_dns_yaml("dns: {custom: old, removed: true}")?);
        let mut visual = Source::new(parse_dns_yaml("dns: {custom: edited, removed: true}")?);
        let latest = Source::new(parse_dns_yaml("dns: {custom: old, extra: true}")?);
        visual.follow_file(&previous, &latest);
        assert_eq!(visual.config, parse_dns_yaml("dns: {custom: edited, extra: true}")?);
        Ok(())
    }
}
