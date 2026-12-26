use gpui::{AppContext as _, Context, Div, Entity, ParentElement as _, SharedString, Window};
use gpui_component::select::{SelectEvent, SelectState};
use serde_yaml_ng::{Mapping, Value};

use super::form::{Control, Editable, Label, Row, SectionForm};
use super::model::{SnifferDraft, normalize_log_level};
use super::validation::split_comma_list;
use super::widgets::card_title;
use super::{NetworkSettings, Snapshot};
use crate::core::handle::Handle;
use crate::ui::{
    kit,
    locale::{t, tr_dynamic},
    preferences::interaction,
};

const LOG_LEVELS: [&str; 5] = ["debug", "info", "warning", "error", "silent"];

const fn switch(
    label: &'static str,
    get: fn(&SnifferDraft) -> bool,
    set: fn(&mut SnifferDraft, bool),
) -> Row<SnifferDraft> {
    Row::new(Label::Text(label), Control::Switch(get, set))
}

const fn ports(
    label: &'static str,
    placeholder: &'static str,
    slot: fn(&mut SnifferDraft) -> &mut String,
) -> Row<SnifferDraft> {
    Row::new(Label::Text(label), Control::Line(220., placeholder, slot))
}

const fn domains(
    label: &'static str,
    placeholder: &'static str,
    slot: fn(&mut SnifferDraft) -> &mut String,
) -> Row<SnifferDraft> {
    Row::new(Label::Text(label), Control::Area(60., placeholder, slot)).hint(Label::Text("Comma or newline separated"))
}

const SNIFFER: &[Row<SnifferDraft>] = &[
    switch("Enable Sniffer", |s| s.enable, |s, on| s.enable = on),
    switch(
        "Force DNS Mapping",
        |s| s.force_dns_mapping,
        |s, on| s.force_dns_mapping = on,
    )
    .hint(Label::Text("Sniff connections whose domain came from DNS mapping.")),
    switch("Parse Pure IP", |s| s.parse_pure_ip, |s, on| s.parse_pure_ip = on)
        .hint(Label::Text("Sniff connections made directly to IP addresses.")),
    switch(
        "Override Destination",
        |s| s.override_destination,
        |s, on| s.override_destination = on,
    )
    .hint(Label::Text(
        "Route by the sniffed domain instead of the original address.",
    )),
    Row::DIVIDER,
    ports("HTTP Ports", "80, 8080-8880", |s| &mut s.http_ports),
    switch(
        "HTTP Override Destination",
        |s| s.http_override_destination,
        |s, on| s.http_override_destination = on,
    ),
    ports("TLS Ports", "443, 8443", |s| &mut s.tls_ports),
    ports("QUIC Ports", "443, 8443", |s| &mut s.quic_ports),
    domains("Force Domains", "+.v2ex.com", |s| &mut s.force_domain),
    domains("Skip Domains", "Mijia Cloud, +.push.apple.com", |s| &mut s.skip_domain),
];

/// Settings shown on the Settings page that apply at once, and the sniffer editor.
pub(super) struct State {
    pub(super) form: SectionForm<SnifferDraft>,
    /// A quick setting being written; shown until the refresh after the write lands.
    pending: Option<(&'static str, Value)>,
    pending_done: bool,
    geo: kit::AsyncJob,
    level: Entity<SelectState<Vec<SharedString>>>,
    labels: Vec<SharedString>,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let labels = LOG_LEVELS.map(log_level_label).to_vec();
        let level = cx.new(|cx| SelectState::new(labels.clone(), None, window, cx));
        cx.subscribe(&level, |view, state, event: &SelectEvent<Vec<SharedString>>, cx| {
            if matches!(event, SelectEvent::Confirm(Some(_)))
                && let Some(index) = state.read(cx).selected_index(cx)
                && let Some(level) = LOG_LEVELS.get(index.row)
            {
                view.patch_quick("log-level", Value::from(*level), cx);
            }
        })
        .detach();
        Self {
            form: SectionForm::new("sniffer", SnifferDraft::default(), |view| &mut view.mihomo.form)
                .with_rows(SNIFFER, window, cx),
            pending: None,
            pending_done: false,
            geo: kit::AsyncJob::default(),
            level,
            labels,
        }
    }

    /// Drop a finished quick write once a refresh has landed or failed.
    pub(super) fn settle(&mut self) {
        if std::mem::take(&mut self.pending_done) {
            self.pending = None;
        }
    }
}

/// Sniffer port lists accept ports and inclusive ranges such as `8080-8880`.
fn valid_ports(raw: &str) -> bool {
    let port = |text: &str| text.trim().parse::<u16>().ok().filter(|port| *port > 0);
    split_comma_list(raw).iter().all(|token| match token.split_once('-') {
        Some((start, end)) => port(start).zip(port(end)).is_some_and(|(start, end)| start <= end),
        None => port(token).is_some(),
    })
}

fn log_level_label(level: &str) -> SharedString {
    tr_dynamic(&format!("settings.sections.clash.form.options.logLevel.{level}"))
}

impl Editable for SnifferDraft {
    fn load(snap: &Snapshot) -> Self {
        Self::from_config(snap.effective("sniffer"), snap.live.as_ref())
    }

    fn invalid(&self, _: &Self) -> Option<SharedString> {
        (![&self.http_ports, &self.tls_ports, &self.quic_ports]
            .into_iter()
            .all(|ports| valid_ports(ports)))
        .then(|| "Ports must be numbers or ranges such as 8080-8880".into())
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &view.mihomo.form;
        let patch = form.value().to_patch(view.snap.effective("sniffer"));
        let stored = Self::from_config(&patch, None);
        form.write_as(stored, async move { Ok(crate::feat::patch_clash(&patch).await?) }, cx);
    }
}

impl NetworkSettings {
    /// A Mihomo top-level value as the core runs it, falling back to the app-owned config.
    fn clash_value(&self, key: &'static str) -> Option<Value> {
        match &self.mihomo.pending {
            Some((pending, value)) if *pending == key => Some(value.clone()),
            _ => self.snap.effective(key).get(key).cloned(),
        }
    }

    pub(in crate::ui) fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> super::Controls {
        let level = self.clash_value("log-level");
        let level = normalize_log_level(level.as_ref().and_then(Value::as_str).unwrap_or("info"));
        let labels = LOG_LEVELS.map(log_level_label).to_vec();
        let selected = log_level_label(level);
        let state = &mut self.mihomo;
        let changed = state.labels != labels;
        if changed || state.level.read(cx).selected_value() != Some(&selected) {
            state.level.update(cx, |select, cx| {
                if changed {
                    state.labels.clone_from(&labels);
                    select.set_items(labels, window, cx);
                }
                select.set_selected_value(&selected, window, cx);
            });
        }
        let enabled = self.loaded && state.pending.is_none();
        let log_level = crate::ui::settings::select(&state.level, 100., enabled, cx);
        let toggle = |key: &'static str| {
            let on = self.clash_value(key).and_then(|value| value.as_bool()).unwrap_or(false);
            interaction::focus_ring(
                kit::toggle(
                    key,
                    on,
                    enabled,
                    cx,
                    cx.listener(move |this, on: &bool, _, cx| this.patch_quick(key, Value::Bool(*on), cx)),
                ),
                cx,
            )
        };
        super::Controls {
            lan: toggle("allow-lan"),
            ipv6: toggle("ipv6"),
            unified_delay: toggle("unified-delay"),
            dns: self.dns_control(cx),
            port: if self.loaded {
                self.snap.mixed_port().to_string()
            } else {
                String::new()
            },
            log_level,
            updating_geo: self.mihomo.geo.busy(),
        }
    }

    pub(super) fn render_sniffer(&self, cx: &Context<Self>) -> Div {
        kit::card(cx)
            .child(card_title(
                "Sniffer",
                Some(
                    "Recovers domain names from HTTP, TLS and QUIC traffic. Saving pins these values over the profile."
                        .into(),
                ),
                None,
                cx,
            ))
            .children(self.mihomo.form.rows(cx))
    }

    fn patch_quick(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        if self.mihomo.pending.is_some() || self.clash_value(key).as_ref() == Some(&value) {
            return;
        }
        self.mihomo.pending = Some((key, value.clone()));
        let mut patch = Mapping::new();
        patch.insert(key.into(), value);
        kit::run(
            cx,
            async move { Ok(crate::feat::patch_clash(&patch).await?) },
            |this, result, cx| {
                if let Err(err) = result {
                    kit::error(err);
                }
                // This refresh supersedes older ones, so the snapshot it brings reflects the write.
                this.mihomo.pending_done = true;
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    pub(in crate::ui) fn update_geo(&self, cx: &mut Context<Self>) {
        if !self.mihomo.geo.busy() {
            self.mihomo
                .geo
                .run(cx, async { Ok(Handle::mihomo().update_geo().await?) }, |_, (), _| {
                    kit::notice(t!("settings.feedback.notifications.clash.geoDataUpdated"))
                });
        }
    }
}
