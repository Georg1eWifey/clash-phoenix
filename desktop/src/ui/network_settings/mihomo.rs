use gpui::{App, AppContext as _, Context, Div, Entity, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{
    Sizable as _,
    input::{Input, Textarea, TextareaState},
    select::{SelectEvent, SelectState},
};
use serde_yaml_ng::{Mapping, Value};

use crate::core::handle::Handle;
use crate::ui::{
    kit::{self, tr},
    preferences::interaction,
};

use super::fields::{self, Draft, Field, Queue};
use super::model::{SnifferDraft, normalize_log_level};
use super::validation::split_comma_list;
use super::widgets::{card_title, divider, field_block, setting_row};
use super::{NetworkSettings, SaveState, Snapshot};

const LOG_LEVELS: [&str; 5] = ["debug", "info", "warning", "error", "silent"];

pub(super) struct State {
    /// A quick setting being written; shown until the refresh after the write lands.
    pending: Option<(&'static str, Value)>,
    pending_done: bool,
    updating_geo: bool,
    level: Entity<SelectState<Vec<String>>>,
    labels: Vec<String>,
    http_ports: Field,
    tls_ports: Field,
    quic_ports: Field,
    force_domain: Field<TextareaState>,
    skip_domain: Field<TextareaState>,
    enable: Draft<bool>,
    force_dns_mapping: Draft<bool>,
    parse_pure_ip: Draft<bool>,
    override_destination: Draft<bool>,
    http_override: Draft<bool>,
    /// Sniffer keys the form does not edit, preserved on save.
    raw: Mapping,
    saving: bool,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let labels = LOG_LEVELS.map(log_level_label).to_vec();
        let level = cx.new(|cx| SelectState::new(labels.clone(), None, window, cx));
        cx.subscribe(&level, |view, state, event: &SelectEvent<Vec<String>>, cx| {
            if matches!(event, SelectEvent::Confirm(Some(_)))
                && let Some(index) = state.read(cx).selected_index(cx)
                && let Some(level) = LOG_LEVELS.get(index.row)
            {
                view.patch_quick("log-level", Value::from(*level), cx);
            }
        })
        .detach();
        Self {
            level,
            labels,
            pending: None,
            pending_done: false,
            updating_geo: false,
            http_ports: fields::input(queue, "80, 8080-8880", window, cx),
            tls_ports: fields::input(queue, "443, 8443", window, cx),
            quic_ports: fields::input(queue, "443, 8443", window, cx),
            force_domain: fields::textarea(queue, "+.v2ex.com", 2, window, cx),
            skip_domain: fields::textarea(queue, "Mijia Cloud, +.push.apple.com", 2, window, cx),
            enable: Draft::default(),
            force_dns_mapping: Draft::default(),
            parse_pure_ip: Draft::default(),
            override_destination: Draft::default(),
            http_override: Draft::default(),
            raw: Mapping::new(),
            saving: false,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        self.show(
            SnifferDraft::from_config(snap.effective("sniffer"), snap.live.as_ref()),
            true,
            cx,
        );
    }

    /// Drop a finished quick write once a refresh has landed or failed.
    pub(super) fn settle(&mut self) {
        if std::mem::take(&mut self.pending_done) {
            self.pending = None;
        }
    }

    /// Sync from persisted state, or only display a draft when `persisted` is false.
    fn show(&mut self, draft: SnifferDraft, persisted: bool, cx: &App) {
        let texts = [
            (&mut self.http_ports, draft.http_ports),
            (&mut self.tls_ports, draft.tls_ports),
            (&mut self.quic_ports, draft.quic_ports),
        ];
        for (field, value) in texts {
            if persisted {
                field.sync(value, cx)
            } else {
                field.set(value, cx)
            }
        }
        for (field, value) in [
            (&mut self.force_domain, draft.force_domain),
            (&mut self.skip_domain, draft.skip_domain),
        ] {
            if persisted {
                field.sync(value, cx)
            } else {
                field.set(value, cx)
            }
        }
        let flags = [
            (&mut self.enable, draft.enable),
            (&mut self.force_dns_mapping, draft.force_dns_mapping),
            (&mut self.parse_pure_ip, draft.parse_pure_ip),
            (&mut self.override_destination, draft.override_destination),
            (&mut self.http_override, draft.http_override_destination),
        ];
        for (flag, value) in flags {
            if persisted {
                flag.sync(value)
            } else {
                flag.value = value
            }
        }
        if persisted {
            self.raw = draft.raw_baseline;
        }
    }

    fn read(&self, cx: &App) -> SnifferDraft {
        SnifferDraft {
            enable: self.enable.value,
            force_dns_mapping: self.force_dns_mapping.value,
            parse_pure_ip: self.parse_pure_ip.value,
            override_destination: self.override_destination.value,
            http_ports: self.http_ports.trimmed(cx),
            http_override_destination: self.http_override.value,
            tls_ports: self.tls_ports.trimmed(cx),
            quic_ports: self.quic_ports.trimmed(cx),
            force_domain: self.force_domain.value(cx),
            skip_domain: self.skip_domain.value(cx),
            raw_baseline: self.raw.clone(),
        }
    }

    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        SaveState {
            id: "sniffer-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            error: invalid(&self.read(cx)),
            discard: |this, cx| this.mihomo.discard(cx),
            save: NetworkSettings::save_sniffer,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        [&self.http_ports, &self.tls_ports, &self.quic_ports]
            .iter()
            .any(|field| field.dirty(cx))
            || [&self.force_domain, &self.skip_domain]
                .iter()
                .any(|field| field.dirty(cx))
            || [
                &self.enable,
                &self.force_dns_mapping,
                &self.parse_pure_ip,
                &self.override_destination,
                &self.http_override,
            ]
            .iter()
            .any(|flag| flag.dirty())
    }

    fn discard(&mut self, cx: &App) {
        for field in [&self.http_ports, &self.tls_ports, &self.quic_ports] {
            field.reset(cx);
        }
        for field in [&self.force_domain, &self.skip_domain] {
            field.reset(cx);
        }
        for flag in [
            &mut self.enable,
            &mut self.force_dns_mapping,
            &mut self.parse_pure_ip,
            &mut self.override_destination,
            &mut self.http_override,
        ] {
            flag.reset();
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

fn invalid(draft: &SnifferDraft) -> Option<String> {
    [&draft.http_ports, &draft.tls_ports, &draft.quic_ports]
        .iter()
        .any(|ports| !valid_ports(ports))
        .then(|| "Ports must be numbers or ranges such as 8080-8880".to_owned())
}

fn log_level_label(level: &str) -> String {
    let fallback = match level {
        "debug" => "Debug",
        "warning" => "Warning",
        "error" => "Error",
        "silent" => "Silent",
        _ => "Info",
    };
    tr(
        &format!("settings.sections.clash.form.options.logLevel.{level}"),
        fallback,
    )
}

impl NetworkSettings {
    /// A Mihomo top-level value as the core runs it, falling back to the app-owned config.
    fn clash_value(&self, key: &'static str) -> Option<Value> {
        if let Some((pending, value)) = &self.mihomo.pending
            && *pending == key
        {
            return Some(value.clone());
        }
        self.snap.effective(key).get(key).cloned()
    }

    fn clash_flag(&self, key: &'static str) -> bool {
        self.clash_value(key).and_then(|value| value.as_bool()).unwrap_or(false)
    }

    pub(in crate::ui) fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> super::Controls {
        let level = normalize_log_level(
            self.clash_value("log-level")
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or("info"),
        );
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
        let updating_geo = state.updating_geo;
        let toggle = |key: &'static str| {
            interaction::focus_ring(
                kit::toggle(
                    key,
                    self.clash_flag(key),
                    enabled,
                    cx,
                    cx.listener(move |this, checked: &bool, _, cx| this.patch_quick(key, Value::Bool(*checked), cx)),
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
            updating_geo,
        }
    }

    pub(super) fn render_sniffer(&self, cx: &Context<Self>) -> Div {
        let state = &self.mihomo;
        let draft = state.read(cx);
        let saving = state.saving;
        let input = |field: &Field| {
            div()
                .w(px(220.))
                .child(Input::new(&field.input).small().disabled(saving))
        };
        let area = |field: &Field<TextareaState>| Textarea::new(&field.input).small().h(px(60.)).disabled(saving);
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
            .child(Self::flag_row(
                "sniffer-enable",
                "Enable Sniffer".into(),
                None,
                draft.enable,
                saving,
                |this| &mut this.mihomo.enable,
                cx,
            ))
            .child(Self::flag_row(
                "sniffer-force-dns-mapping",
                "Force DNS Mapping".into(),
                Some("Sniff connections whose domain came from DNS mapping.".into()),
                draft.force_dns_mapping,
                saving,
                |this| &mut this.mihomo.force_dns_mapping,
                cx,
            ))
            .child(Self::flag_row(
                "sniffer-parse-pure-ip",
                "Parse Pure IP".into(),
                Some("Sniff connections made directly to IP addresses.".into()),
                draft.parse_pure_ip,
                saving,
                |this| &mut this.mihomo.parse_pure_ip,
                cx,
            ))
            .child(Self::flag_row(
                "sniffer-override-destination",
                "Override Destination".into(),
                Some("Route by the sniffed domain instead of the original address.".into()),
                draft.override_destination,
                saving,
                |this| &mut this.mihomo.override_destination,
                cx,
            ))
            .child(divider(cx))
            .child(setting_row("HTTP Ports", None, input(&state.http_ports), cx))
            .child(Self::flag_row(
                "sniffer-http-override",
                "HTTP Override Destination".into(),
                None,
                draft.http_override_destination,
                saving,
                |this| &mut this.mihomo.http_override,
                cx,
            ))
            .child(setting_row("TLS Ports", None, input(&state.tls_ports), cx))
            .child(setting_row("QUIC Ports", None, input(&state.quic_ports), cx))
            .child(field_block(
                "Force Domains",
                Some("Comma or newline separated".into()),
                area(&state.force_domain),
                cx,
            ))
            .child(field_block(
                "Skip Domains",
                Some("Comma or newline separated".into()),
                area(&state.skip_domain),
                cx,
            ))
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
            async move { Ok(crate::cmd::patch_clash_config(patch).await?) },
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

    pub(in crate::ui) fn update_geo(&mut self, cx: &mut Context<Self>) {
        if self.mihomo.updating_geo {
            return;
        }
        self.mihomo.updating_geo = true;
        kit::run(
            cx,
            async { Ok(Handle::mihomo().update_geo().await?) },
            |this, result, _| {
                this.mihomo.updating_geo = false;
                match result {
                    Ok(()) => kit::notice(tr(
                        "settings.feedback.notifications.clash.geoDataUpdated",
                        "GeoData Updated",
                    )),
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn save_sniffer(&mut self, cx: &mut Context<Self>) {
        let draft = self.mihomo.read(cx);
        if let Some(error) = invalid(&draft) {
            kit::error(error);
            return;
        }
        let mut patch = Mapping::new();
        patch.insert("sniffer".into(), draft.to_mapping().into());
        let stored = SnifferDraft::from_config(&patch, None);
        self.mihomo.saving = true;
        kit::run(
            cx,
            async move { Ok(crate::cmd::patch_clash_config(patch).await?) },
            move |this, result, cx| {
                this.mihomo.saving = false;
                match result {
                    Ok(()) => {
                        this.mihomo.show(stored, false, cx);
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
