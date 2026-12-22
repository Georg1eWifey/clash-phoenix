use std::collections::{BTreeMap, HashSet};

use gpui::{App, Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{Disableable as _, Sizable as _, input::Input, switch::Switch};
use serde_yaml_ng::{Mapping, Value};

use crate::core::listener::{ListenerProbe, ListenerProbeOutcome, ListenerTransport, SaveProxyPortsOutcome};
use crate::ui::kit::{self, tr};

use super::fields::{self, Draft, Field, Queue};
use super::model::{PortProbeStatus, PortsDraft};
use super::validation::{format_host_port, generate_random_port, parse_port};
use super::widgets::{Tone, banner, card_title, ghost_button, setting_row, status_pill};
use super::{NetworkSettings, SaveState, Snapshot};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Mixed,
    Socks,
    Http,
    Redir,
    Tproxy,
}

impl Kind {
    const ALL: [Self; 5] = [Self::Mixed, Self::Socks, Self::Http, Self::Redir, Self::Tproxy];
    /// Listeners the platform supports; the others keep their stored values untouched.
    const AVAILABLE: &'static [Self] = &[
        Self::Mixed,
        Self::Socks,
        Self::Http,
        #[cfg(not(target_os = "windows"))]
        Self::Redir,
        #[cfg(target_os = "linux")]
        Self::Tproxy,
    ];

    const fn index(self) -> usize {
        self as usize
    }

    fn label(self) -> String {
        match self {
            Self::Mixed => tr("settings.modals.clashPort.fields.mixed", "Mixed Port"),
            Self::Socks => tr("settings.modals.clashPort.fields.socks", "Socks Port"),
            Self::Http => tr("settings.modals.clashPort.fields.http", "Http(s) Port"),
            Self::Redir => tr("settings.modals.clashPort.fields.redir", "Redir Port"),
            Self::Tproxy => tr("settings.modals.clashPort.fields.tproxy", "Tproxy Port"),
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Self::Mixed => "HTTP and SOCKS5, always enabled",
            Self::Socks => "SOCKS5 TCP + UDP",
            Self::Http => "HTTP / HTTPS proxy",
            Self::Redir => "Transparent TCP redirect",
            Self::Tproxy => "TPROXY TCP + UDP",
        }
    }

    fn transports(self) -> Vec<ListenerTransport> {
        match self {
            Self::Http | Self::Redir => vec![ListenerTransport::Tcp],
            Self::Mixed | Self::Socks | Self::Tproxy => vec![ListenerTransport::Tcp, ListenerTransport::Udp],
        }
    }
}

/// Stored `(port, enabled)` per listener, indexed by [`Kind`].
fn stored(draft: &PortsDraft) -> [(String, bool); 5] {
    [
        (draft.mixed.clone(), true),
        (draft.socks.clone(), draft.socks_enabled),
        (draft.http.clone(), draft.http_enabled),
        (draft.redir.clone(), draft.redir_enabled),
        (draft.tproxy.clone(), draft.tproxy_enabled),
    ]
}

pub(super) struct State {
    ports: [Field; 5],
    enabled: [Draft<bool>; 5],
    saving: bool,
    probing: bool,
    probe_generation: u64,
    /// Probe results with the port they were taken for.
    probes: BTreeMap<Kind, (u16, PortProbeStatus)>,
    conflict: Option<String>,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let defaults = stored(&PortsDraft::default());
        Self {
            ports: defaults.map(|(port, _)| fields::input(queue, &port, window, cx)),
            enabled: Default::default(),
            saving: false,
            probing: false,
            probe_generation: 0,
            probes: BTreeMap::new(),
            conflict: None,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        let next = stored(&PortsDraft::from_configs(&snap.verge, &snap.info));
        for ((port, enabled), (field, draft)) in next.into_iter().zip(self.ports.iter_mut().zip(&mut self.enabled)) {
            field.sync(port, cx);
            draft.sync(enabled);
        }
    }

    fn port(&self, kind: Kind, cx: &App) -> Option<u16> {
        parse_port(&self.ports[kind.index()].value(cx))
    }

    fn enabled(&self, kind: Kind) -> bool {
        kind == Kind::Mixed || self.enabled[kind.index()].value
    }

    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        SaveState {
            id: "ports-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            error: self.settings(cx).err(),
            discard: |this, cx| this.ports.discard(cx),
            save: NetworkSettings::save_ports,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        Kind::AVAILABLE
            .iter()
            .any(|kind| self.ports[kind.index()].dirty(cx) || self.enabled[kind.index()].dirty())
    }

    fn discard(&mut self, cx: &App) {
        for kind in Kind::AVAILABLE {
            self.ports[kind.index()].reset(cx);
            self.enabled[kind.index()].reset();
        }
        self.conflict = None;
    }

    /// Settings to save; disabled or unsupported listeners keep their stored port.
    fn settings(&self, cx: &App) -> Result<crate::core::listener::ProxyPortSettings, String> {
        let invalid = || {
            tr(
                "settings.modals.clashPort.messages.invalidPort",
                "Enter a port between 1 and 65535",
            )
        };
        let defaults = stored(&PortsDraft::default());
        let mut ports = [0u16; 5];
        let mut used = HashSet::new();
        for kind in Kind::ALL {
            let available = Kind::AVAILABLE.contains(&kind);
            let active = available && self.enabled(kind);
            // The core rejects port 0 even for disabled listeners.
            let port = if active {
                self.port(kind, cx).ok_or_else(invalid)?
            } else {
                self.port(kind, cx)
                    .filter(|_| available)
                    .or_else(|| parse_port(self.ports[kind.index()].base()))
                    .or_else(|| parse_port(&defaults[kind.index()].0))
                    .unwrap_or(1)
            };
            if active && !used.insert(port) {
                return Err(tr(
                    "settings.modals.clashPort.messages.duplicatePort",
                    "Enabled listeners must use different ports",
                ));
            }
            ports[kind.index()] = port;
        }
        let flag = |kind: Kind| Kind::AVAILABLE.contains(&kind) && self.enabled(kind);
        Ok(PortsDraft::to_settings(
            ports[0],
            (flag(Kind::Socks), ports[1]),
            (flag(Kind::Http), ports[2]),
            (flag(Kind::Redir), ports[3]),
            (flag(Kind::Tproxy), ports[4]),
        ))
    }
}

/// Host the core binds its listeners to, so probes test the same address.
fn probe_host(runtime: &Mapping) -> String {
    if !runtime.get("allow-lan").and_then(Value::as_bool).unwrap_or(false) {
        return "127.0.0.1".to_owned();
    }
    match runtime.get("bind-address").and_then(Value::as_str).map(str::trim) {
        None | Some("" | "*") => "0.0.0.0".to_owned(),
        Some(bind) => bind.to_owned(),
    }
}

const fn transport_label(transport: ListenerTransport) -> &'static str {
    match transport {
        ListenerTransport::Tcp => "TCP",
        ListenerTransport::Udp => "UDP",
    }
}

fn port_in_use(port: u16, transport: ListenerTransport) -> String {
    format!(
        "{} ({})",
        tr(
            "settings.modals.clashPort.messages.portInUse",
            "Port {{port}} is already in use"
        )
        .replace("{{port}}", &port.to_string()),
        transport_label(transport)
    )
}

impl NetworkSettings {
    pub(super) fn render_ports(&self, cx: &Context<Self>) -> Div {
        let state = &self.ports;
        let saving = state.saving;
        let running = self.snap.mixed_port();
        let configured = self.snap.verge.verge_mixed_port.unwrap_or(self.snap.info.mixed_port);

        let mut column = kit::column();
        if running != configured {
            let message = tr(
                "settings.modals.clashPort.messages.runningPort",
                "Currently using port {{port}}",
            )
            .replace("{{port}}", &running.to_string());
            column = column.child(banner(
                Tone::Warning,
                None,
                format!("{message} (configured: {configured}). Saving a port replaces the temporary fallback."),
                None,
                cx,
            ));
        }
        if let Some(conflict) = &state.conflict {
            column = column.child(banner(Tone::Danger, None, conflict.clone(), None, cx));
        }

        let rows = Kind::AVAILABLE.iter().map(|&kind| {
            let field = &state.ports[kind.index()];
            let enabled = state.enabled(kind);
            let probe = state
                .probes
                .get(&kind)
                .filter(|(port, _)| state.port(kind, cx) == Some(*port))
                .map(|(_, status)| match status {
                    PortProbeStatus::Available => status_pill("Available", Tone::Success, cx),
                    PortProbeStatus::HeldByCore => status_pill("Used by core", Tone::Primary, cx),
                    PortProbeStatus::Conflict { transport, .. } => {
                        status_pill(format!("In use ({})", transport_label(*transport)), Tone::Danger, cx)
                    }
                    PortProbeStatus::Invalid(message) => status_pill(message.clone(), Tone::Danger, cx),
                    PortProbeStatus::Indeterminate(message) => status_pill(message.clone(), Tone::Warning, cx),
                });
            let mut controls = kit::row()
                .flex_wrap()
                .justify_end()
                .children(probe)
                .child(
                    div()
                        .w(px(92.))
                        .child(Input::new(&field.input).small().disabled(saving || !enabled)),
                )
                .child(
                    ghost_button(
                        ("ports-random", kind.index()),
                        tr("settings.modals.clashPort.actions.random", "Random"),
                    )
                    .disabled(saving || !enabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ports.ports[kind.index()].set(generate_random_port().to_string(), cx);
                        cx.notify();
                    })),
                );
            if kind != Kind::Mixed {
                controls = controls.child(
                    Switch::new(("ports-enable", kind.index()))
                        .checked(enabled)
                        .disabled(saving)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.ports.enabled[kind.index()].value = *checked;
                            this.ports.conflict = None;
                            cx.notify();
                        })),
                );
            }
            setting_row(kind.label(), Some(kind.detail().into()), controls, cx)
        });
        let rows: Vec<_> = rows.collect();

        let card = kit::card(cx)
            .child(card_title(
                tr("settings.modals.clashPort.title", "Port Config"),
                Some(
                    "Saving checks every enabled listener for conflicts and restarts the core when ports change."
                        .into(),
                ),
                Some(
                    ghost_button("ports-probe", "Check Ports")
                        .loading(state.probing)
                        .disabled(saving || state.probing)
                        .on_click(cx.listener(|this, _, _, cx| this.probe_ports(cx)))
                        .into_any_element(),
                ),
                cx,
            ))
            .children(rows);
        column.child(card)
    }

    fn probe_ports(&mut self, cx: &mut Context<Self>) {
        let host = probe_host(super::running_mapping(&self.snap.runtime));
        let held: HashSet<u16> = self
            .snap
            .live
            .iter()
            .flat_map(|live| {
                [
                    live.mixed_port,
                    live.socks_port,
                    live.port,
                    live.redir_port,
                    live.tproxy_port,
                ]
            })
            .filter(|port| *port > 0)
            .collect();
        let mut probes = BTreeMap::new();
        let mut requests = Vec::new();
        for &kind in Kind::AVAILABLE.iter().filter(|kind| self.ports.enabled(**kind)) {
            match self.ports.port(kind, cx) {
                Some(port) if held.contains(&port) => {
                    probes.insert(kind, (port, PortProbeStatus::HeldByCore));
                }
                Some(port) => requests.push((
                    kind,
                    port,
                    ListenerProbe {
                        address: format_host_port(&host, port),
                        transports: kind.transports(),
                    },
                )),
                None => {}
            }
        }
        self.ports.probe_generation += 1;
        let generation = self.ports.probe_generation;
        self.ports.probing = true;
        self.ports.probes = probes;
        kit::run(
            cx,
            async move {
                let mut results = Vec::new();
                for (kind, port, request) in requests {
                    let status = match crate::cmd::probe_listener(request).await? {
                        ListenerProbeOutcome::Available => PortProbeStatus::Available,
                        ListenerProbeOutcome::Conflict { port, transport } => {
                            PortProbeStatus::Conflict { port, transport }
                        }
                        ListenerProbeOutcome::Invalid { message } => PortProbeStatus::Invalid(message),
                        ListenerProbeOutcome::Indeterminate { message } => PortProbeStatus::Indeterminate(message),
                    };
                    results.push((kind, (port, status)));
                }
                Ok(results)
            },
            move |this, result, _| {
                if generation != this.ports.probe_generation {
                    return;
                }
                this.ports.probing = false;
                match result {
                    Ok(results) => this.ports.probes.extend(results),
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn save_ports(&mut self, cx: &mut Context<Self>) {
        let settings = match self.ports.settings(cx) {
            Ok(settings) => settings,
            Err(error) => {
                kit::error(error);
                return;
            }
        };
        let stored = [
            settings.mixed_port,
            settings.socks.port,
            settings.http.port,
            settings.redir.port,
            settings.tproxy.port,
        ];
        self.ports.saving = true;
        self.ports.conflict = None;
        kit::run(
            cx,
            async move { Ok(crate::cmd::save_proxy_ports(settings).await?) },
            move |this, result, cx| {
                this.ports.saving = false;
                match result {
                    Ok(SaveProxyPortsOutcome::Saved) => {
                        this.ports.probes.clear();
                        // `07897`, or an invalid port on a disabled listener, reads back normalized.
                        for kind in Kind::AVAILABLE {
                            this.ports.ports[kind.index()].set(stored[kind.index()].to_string(), cx);
                        }
                        kit::notice(tr("settings.modals.clashPort.messages.saved", "Port settings saved"));
                    }
                    Ok(SaveProxyPortsOutcome::Conflict { port, transport }) => {
                        let message = port_in_use(port, transport);
                        kit::error(&message);
                        this.ports.conflict = Some(message);
                    }
                    Err(err) => {
                        let message = format!(
                            "{}: {err}",
                            tr(
                                "settings.modals.clashPort.messages.saveFailed",
                                "Failed to save port settings"
                            )
                        );
                        kit::error(&message);
                        this.ports.conflict = Some(message);
                    }
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
