use std::collections::{BTreeMap, HashSet};

use gpui::{
    Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, prelude::FluentBuilder as _,
};
use gpui_component::{Disableable as _, button::ButtonVariants as _, switch::Switch};
use serde_yaml_ng::{Mapping, Value};

use super::form::{Editable, SectionForm, TextInput, follow};
use super::validation::{
    DEFAULT_HTTP_PORT, DEFAULT_MIXED_PORT, DEFAULT_REDIR_PORT, DEFAULT_SOCKS_PORT, DEFAULT_TPROXY_PORT,
    format_host_port, generate_random_port, parse_port,
};
use super::widgets::{card_title, setting, status_pill};
use super::{NetworkSettings, Snapshot};
use crate::core::listener::{
    ListenerProbe, ListenerProbeOutcome, ListenerTransport, ProxyPortSettings, SaveProxyPortsOutcome,
    ToggleableProxyPort,
};
use crate::ui::{
    format,
    kit::{self, Tone},
    locale::{t, tr_dynamic, validate_key as key},
};

struct Kind {
    label: &'static str,
    detail: &'static str,
    transports: &'static [ListenerTransport],
    /// Unsupported listeners keep their stored values untouched.
    available: bool,
    default: u16,
}

const TCP: &[ListenerTransport] = &[ListenerTransport::Tcp];
const BOTH: &[ListenerTransport] = &[ListenerTransport::Tcp, ListenerTransport::Udp];

/// Always enabled, unlike the listeners after it.
const MIXED: usize = 0;
const KINDS: [Kind; 5] = [
    Kind {
        label: key("settings.modals.clashPort.fields.mixed"),
        detail: "HTTP and SOCKS5, always enabled",
        transports: BOTH,
        available: true,
        default: DEFAULT_MIXED_PORT,
    },
    Kind {
        label: key("settings.modals.clashPort.fields.socks"),
        detail: "SOCKS5 TCP + UDP",
        transports: BOTH,
        available: true,
        default: DEFAULT_SOCKS_PORT,
    },
    Kind {
        label: key("settings.modals.clashPort.fields.http"),
        detail: "HTTP / HTTPS proxy",
        transports: TCP,
        available: true,
        default: DEFAULT_HTTP_PORT,
    },
    Kind {
        label: key("settings.modals.clashPort.fields.redir"),
        detail: "Transparent TCP redirect",
        transports: TCP,
        available: cfg!(not(target_os = "windows")),
        default: DEFAULT_REDIR_PORT,
    },
    Kind {
        label: key("settings.modals.clashPort.fields.tproxy"),
        detail: "TPROXY TCP + UDP",
        transports: BOTH,
        available: cfg!(target_os = "linux"),
        default: DEFAULT_TPROXY_PORT,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Listener {
    port: String,
    enabled: bool,
}
follow!(Listener { port, enabled });

/// One listener per entry of [`KINDS`].
pub(super) type PortsDraft = [Listener; 5];

fn listeners(stored: [(Option<bool>, Option<u16>); 5]) -> PortsDraft {
    let mut kinds = KINDS.iter();
    stored.map(|(enabled, port)| {
        let default = kinds.next().map_or(1, |kind| kind.default);
        Listener {
            port: port.unwrap_or(default).to_string(),
            enabled: enabled.unwrap_or(false),
        }
    })
}

/// Settings to save; disabled or unsupported listeners keep their stored port.
fn settings(draft: &PortsDraft, saved: &PortsDraft) -> Result<ProxyPortSettings, SharedString> {
    let mut used = HashSet::new();
    let mut listeners = [ToggleableProxyPort {
        enabled: false,
        port: 1,
    }; 5];
    for (index, kind) in KINDS.iter().enumerate() {
        let typed = parse_port(&draft[index].port).filter(|_| kind.available);
        let enabled = kind.available && draft[index].enabled;
        // The core rejects port 0 even for disabled listeners.
        let port = if enabled {
            typed.ok_or_else(|| t!("settings.modals.clashPort.messages.invalidPort"))?
        } else {
            typed.or_else(|| parse_port(&saved[index].port)).unwrap_or(kind.default)
        };
        if enabled && !used.insert(port) {
            return Err(t!("settings.modals.clashPort.messages.duplicatePort"));
        }
        listeners[index] = ToggleableProxyPort { enabled, port };
    }
    let [mixed, socks, http, redir, tproxy] = listeners;
    Ok(ProxyPortSettings {
        mixed_port: mixed.port,
        socks,
        http,
        redir,
        tproxy,
    })
}

/// What a check found out about a port.
enum Probe {
    /// Bound by the running core; saving releases it first.
    HeldByCore,
    Outcome(ListenerProbeOutcome),
}

impl Probe {
    fn pill(&self, cx: &gpui::App) -> Div {
        match self {
            Self::HeldByCore => status_pill("Used by core", Tone::Primary, cx),
            Self::Outcome(ListenerProbeOutcome::Available) => status_pill("Available", Tone::Success, cx),
            Self::Outcome(ListenerProbeOutcome::Conflict { transport, .. }) => {
                status_pill(format!("In use ({})", transport_label(*transport)), Tone::Error, cx)
            }
            Self::Outcome(ListenerProbeOutcome::Invalid { message }) => status_pill(message.clone(), Tone::Error, cx),
            Self::Outcome(ListenerProbeOutcome::Indeterminate { message }) => {
                status_pill(message.clone(), Tone::Warning, cx)
            }
        }
    }
}

pub(super) struct State {
    pub(super) form: SectionForm<PortsDraft>,
    inputs: [TextInput; 5],
    probe: kit::AsyncJob,
    /// Probe results by listener with the port they were taken for.
    probes: BTreeMap<usize, (u16, Probe)>,
    pub(super) conflict: Option<SharedString>,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut index = 0;
        let mut form = SectionForm::new("ports", listeners([(None, None); 5]), |view| &mut view.ports.form);
        Self {
            inputs: KINDS.map(|kind| {
                let slot = index;
                index += 1;
                form.line(
                    kind.default.to_string(),
                    move |ports: &mut PortsDraft| &mut ports[slot].port,
                    window,
                    cx,
                )
            }),
            form,
            probe: kit::AsyncJob::default(),
            probes: BTreeMap::new(),
            conflict: None,
        }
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

fn with_port(text: &str, port: u16) -> String {
    format::template(text, &[("{{port}}", &port.to_string())])
}

pub(super) fn port_in_use(port: u16) -> String {
    with_port(&t!("settings.modals.clashPort.messages.portInUse"), port)
}

impl Editable for PortsDraft {
    fn load(snap: &Snapshot) -> Self {
        let verge = &snap.verge;
        #[cfg(not(target_os = "windows"))]
        let redir = (verge.verge_redir_enabled, verge.verge_redir_port);
        #[cfg(target_os = "windows")]
        let redir = (None, None);
        #[cfg(target_os = "linux")]
        let tproxy = (verge.verge_tproxy_enabled, verge.verge_tproxy_port);
        #[cfg(not(target_os = "linux"))]
        let tproxy = (None, None);
        listeners([
            (Some(true), verge.verge_mixed_port.or(Some(snap.info.mixed_port))),
            (verge.verge_socks_enabled, verge.verge_socks_port),
            (verge.verge_http_enabled, verge.verge_port),
            redir,
            tproxy,
        ])
    }

    fn invalid(&self, saved: &Self) -> Option<SharedString> {
        settings(self, saved).err()
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let state = &mut view.ports;
        let Ok(settings) = settings(state.form.value(), state.form.saved()) else {
            return;
        };
        // `07897`, or an invalid port on a disabled listener, reads back normalized.
        let mut stored = state.form.value().clone();
        let ports = [
            settings.mixed_port,
            settings.socks.port,
            settings.http.port,
            settings.redir.port,
            settings.tproxy.port,
        ];
        for ((listener, port), kind) in stored.iter_mut().zip(ports).zip(&KINDS) {
            if kind.available {
                listener.port = port.to_string();
            }
        }
        state.conflict = None;
        state.form.write(
            async move { crate::feat::save_proxy_ports(&settings).await },
            move |view, result, _| {
                let failure = match result {
                    Ok(SaveProxyPortsOutcome::Saved) => {
                        view.ports.probes.clear();
                        view.ports.form.show(stored);
                        kit::notice(t!("settings.modals.clashPort.messages.saved"));
                        return;
                    }
                    Ok(SaveProxyPortsOutcome::Conflict { port, transport }) => {
                        format!("{} ({})", port_in_use(port), transport_label(transport))
                    }
                    Err(err) => format!("{}: {err:#}", t!("settings.modals.clashPort.messages.saveFailed")),
                };
                kit::error(&failure);
                view.ports.conflict = Some(failure.into());
            },
            cx,
        );
    }
}

impl NetworkSettings {
    pub(super) fn render_ports(&self, cx: &Context<Self>) -> Div {
        let state = &self.ports;
        let running = self.snap.mixed_port();
        let configured = self.snap.verge.verge_mixed_port.unwrap_or(self.snap.info.mixed_port);
        let fallback = (running != configured).then(|| {
            let message = with_port(&t!("settings.modals.clashPort.messages.runningPort"), running);
            format!("{message} (configured: {configured}). Saving a port replaces the temporary fallback.").into()
        });
        let notes = [(Tone::Warning, fallback), (Tone::Error, state.conflict.clone())];
        let probing = state.probe.busy();
        let check = kit::button("ports-probe", "Check Ports")
            .ghost()
            .disabled(state.form.busy() || probing)
            .when(probing, kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| this.probe_ports(cx)));
        let rows = (0..KINDS.len())
            .filter(|index| KINDS[*index].available)
            .map(|index| self.port_row(index, cx));
        let card = kit::card(cx)
            .child(card_title(
                t!("settings.modals.clashPort.title"),
                Some(
                    "Saving checks every enabled listener for conflicts and restarts the core when ports change."
                        .into(),
                ),
                Some(check.into_any_element()),
                cx,
            ))
            .children(rows);
        kit::column()
            .children(
                notes
                    .into_iter()
                    .filter_map(|(tone, note)| Some(kit::banner(tone, None, note?, None, cx))),
            )
            .child(card)
    }

    fn port_row(&self, index: usize, cx: &Context<Self>) -> Div {
        let state = &self.ports;
        let Listener { port, enabled } = &state.form.value()[index];
        let disabled = state.form.busy() || !enabled;
        let probe = state
            .probes
            .get(&index)
            .filter(|(probed, _)| parse_port(port) == Some(*probed))
            .map(|(_, probe)| probe.pill(cx));
        let random = kit::button(("ports-random", index), t!("settings.modals.clashPort.actions.random"))
            .ghost()
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ports
                    .form
                    .edit(|ports| ports[index].port = generate_random_port().to_string());
                cx.notify();
            }));
        let toggle = (index != MIXED).then(|| {
            Switch::new(("ports-enable", index))
                .checked(*enabled)
                .disabled(state.form.busy())
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    this.ports.form.edit(|ports| ports[index].enabled = *on);
                    this.ports.conflict = None;
                    cx.notify();
                }))
        });
        let controls = kit::row()
            .flex_wrap()
            .justify_end()
            .children(probe)
            .child(state.inputs[index].sized(92., disabled))
            .child(random)
            .children(toggle);
        setting(
            tr_dynamic(KINDS[index].label),
            Some(KINDS[index].detail.into()),
            controls,
            cx,
        )
    }

    fn probe_ports(&mut self, cx: &mut Context<Self>) {
        let host = probe_host(super::running_mapping(&self.snap.runtime));
        let held = self.snap.live.as_ref().map_or([0; 5], |live| {
            [
                live.mixed_port,
                live.socks_port,
                live.port,
                live.redir_port,
                live.tproxy_port,
            ]
        });
        self.ports.probes.clear();
        let mut requests = Vec::new();
        for (index, listener) in self.ports.form.value().iter().enumerate() {
            let Some(port) = parse_port(&listener.port).filter(|_| listener.enabled && KINDS[index].available) else {
                continue;
            };
            if held.contains(&port) {
                self.ports.probes.insert(index, (port, Probe::HeldByCore));
            } else {
                let request = ListenerProbe {
                    address: format_host_port(&host, port),
                    transports: KINDS[index].transports.to_vec(),
                };
                requests.push((index, port, request));
            }
        }
        self.ports.probe.run(
            cx,
            async move {
                let mut results = Vec::new();
                for (index, port, request) in requests {
                    let outcome = crate::feat::probe_listener(request).await?;
                    results.push((index, (port, Probe::Outcome(outcome))));
                }
                Ok(results)
            },
            |this, results, _| this.ports.probes.extend(results),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_ports_fill_in_for_disabled_listeners_only() {
        crate::ui::locale::select(Some("en"));
        let mut saved = listeners([
            (Some(true), Some(7000)),
            (None, Some(7001)),
            (None, None),
            (None, None),
            (None, None),
        ]);
        assert_eq!(saved[2].port, DEFAULT_HTTP_PORT.to_string());
        let mut draft = saved.clone();
        draft[1].port = "nope".to_owned();
        let ports = |draft: &PortsDraft, saved: &PortsDraft| {
            settings(draft, saved).map(|settings| (settings.mixed_port, settings.socks.port, settings.socks.enabled))
        };
        assert_eq!(ports(&draft, &saved), Ok((7000, 7001, false)));
        draft[1].enabled = true;
        assert!(ports(&draft, &saved).is_err());
        draft[1].port = "7000".to_owned();
        assert!(ports(&draft, &saved).is_err());
        draft[1].port = " 07005 ".to_owned();
        assert_eq!(ports(&draft, &saved), Ok((7000, 7005, true)));
        saved[1].port = "0".to_owned();
        draft[1] = Listener {
            port: String::new(),
            enabled: false,
        };
        assert_eq!(ports(&draft, &saved), Ok((7000, DEFAULT_SOCKS_PORT, false)));
    }
}
