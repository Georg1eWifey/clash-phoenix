use gpui::{Context, Div, ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px};
use gpui_component::{Disableable as _, button::ButtonVariants as _};
use serde_yaml_ng::Mapping;

use super::form::{Editable, Follow, SaveForm, SaveState, SectionForm, TextInput, follow};
use super::model::{TunnelEntry, TunnelNetwork, resolve_tunnel_group_members};
use super::validation::{format_host_port, normalize_host, normalize_listen_host, parse_port};
use super::widgets::{card_title, delete_button, field_block, mono_badge, segments, status_pill};
use super::{NetworkSettings, Snapshot};
use crate::core::listener::{ListenerProbe, ListenerProbeOutcome};
use crate::ui::{
    kit::{self, Tone},
    locale::t,
    preferences::interaction::mark,
};

const NETWORKS: [(TunnelNetwork, &str); 3] = [
    (TunnelNetwork::TcpUdp, "TCP + UDP"),
    (TunnelNetwork::Tcp, "TCP"),
    (TunnelNetwork::Udp, "UDP"),
];

#[derive(Clone, PartialEq)]
pub(super) struct Tunnels {
    entries: Vec<TunnelEntry>,
}
follow!(Tunnels { entries });

/// The tunnel being described in the form below the list.
#[derive(Clone, PartialEq)]
pub(super) struct NewTunnel {
    local_addr: String,
    local_port: String,
    target_addr: String,
    target_port: String,
    network: TunnelNetwork,
    group: Option<String>,
    proxy: Option<String>,
}

impl Follow for NewTunnel {
    /// Nothing is loaded into this form.
    fn follow(&mut self, _: &Self, _: &Self) {}
}

impl NewTunnel {
    const EMPTY: Self = Self {
        local_addr: String::new(),
        local_port: String::new(),
        target_addr: String::new(),
        target_port: String::new(),
        network: TunnelNetwork::TcpUdp,
        group: None,
        proxy: None,
    };

    fn entry(&self) -> Result<TunnelEntry, SharedString> {
        if [&self.local_addr, &self.local_port, &self.target_addr, &self.target_port]
            .into_iter()
            .any(String::is_empty)
        {
            return Err(t!("settings.sections.clash.form.fields.tunnels.messages.incomplete"));
        }
        let local_host = normalize_listen_host(&self.local_addr)
            .ok_or_else(|| t!("settings.sections.clash.form.fields.tunnels.messages.invalidLocalAddr"))?;
        let local_port = parse_port(&self.local_port)
            .ok_or_else(|| t!("settings.sections.clash.form.fields.tunnels.messages.invalidLocalPort"))?;
        let target_host = normalize_host(&self.target_addr)
            .ok_or_else(|| t!("settings.sections.clash.form.fields.tunnels.messages.invalidTargetAddr"))?;
        let target_port = parse_port(&self.target_port)
            .ok_or_else(|| t!("settings.sections.clash.form.fields.tunnels.messages.invalidTargetPort"))?;
        Ok(TunnelEntry {
            network: self.network.yaml_names(),
            address: format_host_port(&local_host, local_port),
            target: format_host_port(&target_host, target_port),
            proxy: self.proxy.clone(),
        })
    }
}

pub(super) struct State {
    pub(super) form: SectionForm<Tunnels>,
    pub(super) entry: SectionForm<NewTunnel>,
    /// Local address and port, then target address and port.
    inputs: [TextInput; 4],
    adding: kit::AsyncJob,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut entry = SectionForm::new("tunnel", NewTunnel::EMPTY, |view| &mut view.tunnels.entry);
        Self {
            form: SectionForm::new("tunnels", Tunnels { entries: Vec::new() }, |view| {
                &mut view.tunnels.form
            }),
            inputs: [
                entry.line("127.0.0.1", |tunnel| &mut tunnel.local_addr, window, cx),
                entry.line("6553", |tunnel| &mut tunnel.local_port, window, cx),
                entry.line("8.8.8.8", |tunnel| &mut tunnel.target_addr, window, cx),
                entry.line("53", |tunnel| &mut tunnel.target_port, window, cx),
            ],
            entry,
            adding: kit::AsyncJob::default(),
        }
    }

    /// A group or member that left the proxy view reads as the default route.
    pub(super) fn reconcile_groups(&mut self, snap: &Snapshot) {
        let groups = snap.proxy_view.as_ref().map_or(&[][..], |view| &view.groups);
        let NewTunnel { group, proxy, .. } = self.entry.value().clone();
        let group = group.filter(|name| groups.iter().any(|group| group.name.as_str() == name));
        let proxy = proxy.filter(|proxy| {
            let view = snap.proxy_view.as_ref().zip(group.as_ref());
            view.is_some_and(|(view, group)| {
                resolve_tunnel_group_members(view, group)
                    .iter()
                    .any(|(name, usable)| *usable && name == proxy)
            })
        });
        self.entry.edit(|tunnel| {
            tunnel.group = group;
            tunnel.proxy = proxy;
        });
    }
}

impl SectionForm<Tunnels> {
    fn tunnel_save_state(&self, probing: bool) -> SaveState {
        let mut state = self.save_state();
        state.busy |= probing;
        state
    }
}

impl SaveForm for State {
    fn load(&mut self, snap: &Snapshot) {
        self.form.load(snap);
    }

    fn save_state(&self) -> SaveState {
        self.form.tunnel_save_state(self.adding.busy())
    }

    fn discard(&mut self) {
        self.form.discard();
    }
}

impl Editable for Tunnels {
    fn load(snap: &Snapshot) -> Self {
        Self {
            entries: TunnelEntry::list_from_mapping(snap.effective("tunnels")),
        }
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &view.tunnels.form;
        let mut patch = Mapping::new();
        patch.insert("tunnels".into(), TunnelEntry::list_to_yaml(&form.value().entries));
        form.write_as(
            form.value().clone(),
            async move { Ok(crate::feat::patch_clash(&patch).await?) },
            cx,
        );
    }
}

impl NetworkSettings {
    pub(super) fn render_tunnels(&self, cx: &Context<Self>) -> Div {
        let form = &self.tunnels.form;
        let entries = &form.value().entries;
        let rows = entries.iter().enumerate().map(|(index, entry)| {
            let proxy = entry
                .proxy
                .clone()
                .map_or_else(|| t!("settings.sections.clash.form.fields.tunnels.default"), Into::into);
            let summary = kit::row()
                .flex_1()
                .flex_wrap()
                .min_w_0()
                .child(status_pill(entry.network.join("+").to_uppercase(), Tone::Primary, cx))
                .child(mono_badge(format!("{} → {}", entry.address, entry.target), cx))
                .child(status_pill(proxy, Tone::Neutral, cx));
            let remove = delete_button(("tunnel-remove", index))
                .disabled(form.busy() || self.tunnels.adding.busy())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tunnels.form.edit(|tunnels| {
                        tunnels.entries.remove(index);
                    });
                    cx.notify();
                }));
            kit::row().justify_between().py(px(2.)).child(summary).child(remove)
        });
        let title = t!("settings.sections.clash.form.fields.tunnels.existing");
        let heading = card_title(
            title.clone(),
            Some("Forward a local port to a fixed target through the core.".into()),
            None,
            cx,
        );
        let list = kit::card(cx)
            .child(mark(heading, &title, cx))
            .when(entries.is_empty(), |card| {
                card.child(kit::muted("No tunnels configured.", cx))
            })
            .children(rows);
        kit::column().child(list).child(self.tunnel_form(cx))
    }

    fn tunnel_form(&self, cx: &Context<Self>) -> Div {
        let state = &self.tunnels;
        let adding = state.adding.busy();
        let busy = state.form.busy() || adding;
        let tunnel = state.entry.value();
        let labels = [
            t!("settings.sections.clash.form.fields.tunnels.localAddr"),
            t!("settings.sections.clash.form.fields.tunnels.localPort"),
            t!("settings.sections.clash.form.fields.tunnels.targetAddr"),
            t!("settings.sections.clash.form.fields.tunnels.targetPort"),
        ];
        let inputs = labels
            .into_iter()
            .zip(&state.inputs)
            .map(|(label, input)| field_block(label, None, div().flex().child(input.fill(busy)), cx));
        let networks = segments(
            "tunnel-network",
            NETWORKS.map(|(network, name)| (network, name.into(), network == tunnel.network, busy)),
            |view, network, _| view.tunnels.entry.edit(|tunnel| tunnel.network = *network),
            cx,
        );
        let optional = Some(t!("settings.sections.clash.form.fields.tunnels.optional"));
        let view = self.snap.proxy_view.as_ref();
        let names = view.into_iter().flat_map(|view| &view.groups);
        let groups = std::iter::once((
            None,
            t!("settings.sections.clash.form.fields.tunnels.default"),
            tunnel.group.is_none(),
            busy,
        ))
        .chain(names.map(|group| {
            let name = group.name.to_string();
            let active = tunnel.group.as_ref() == Some(&name);
            (Some(name.clone()), name.into(), active, busy)
        }));
        let groups = segments(
            "tunnel-group",
            groups,
            |view, group, _| {
                view.tunnels.entry.edit(|tunnel| {
                    tunnel.group.clone_from(group);
                    tunnel.proxy = None;
                });
            },
            cx,
        );
        let members = view.zip(tunnel.group.as_ref()).map(|(view, group)| {
            let members = resolve_tunnel_group_members(view, group)
                .into_iter()
                .map(|(name, usable)| {
                    let active = tunnel.proxy.as_ref() == Some(&name);
                    (name.clone(), name.into(), active, busy || !usable)
                });
            // Picking the chosen node again returns to the group itself.
            let members = segments(
                "tunnel-proxy",
                members,
                |view, name, _| {
                    view.tunnels
                        .entry
                        .edit(|tunnel| tunnel.proxy = (tunnel.proxy.as_ref() != Some(name)).then(|| name.clone()));
                },
                cx,
            );
            field_block(
                t!("settings.sections.clash.form.fields.tunnels.proxyNode"),
                optional.clone(),
                members,
                cx,
            )
        });
        let add = kit::button(
            "tunnel-add",
            t!("settings.sections.clash.form.fields.tunnels.actions.add"),
        )
        .primary()
        .disabled(busy)
        .when(adding, kit::loading_button)
        .on_click(cx.listener(|this, _, _, cx| this.add_tunnel(cx)));
        kit::card(cx)
            .child(card_title(
                t!("settings.sections.clash.form.fields.tunnels.actions.addNew"),
                None,
                None,
                cx,
            ))
            .child(div().grid().grid_cols(2).gap_3().children(inputs))
            .child(field_block(
                t!("settings.sections.clash.form.fields.tunnels.protocols"),
                None,
                networks,
                cx,
            ))
            .child(field_block(
                t!("settings.sections.clash.form.fields.tunnels.proxyGroup"),
                optional,
                groups,
                cx,
            ))
            .children(members)
            .child(kit::row().justify_end().child(add))
    }

    pub(super) fn add_tunnel(&self, cx: &mut Context<Self>) {
        let state = &self.tunnels;
        if state.adding.busy() || state.form.busy() {
            return;
        }
        let entry = match state.entry.value().entry() {
            Ok(entry) => entry,
            Err(error) => return kit::error(error),
        };
        if state
            .form
            .value()
            .entries
            .iter()
            .any(|other| other.address == entry.address)
        {
            return kit::error(format!("Another tunnel already listens on {}", entry.address));
        }
        // The core does not listen on tunnel ports until saved, so any listener is a conflict.
        let request = ListenerProbe {
            address: entry.address.clone(),
            transports: state.entry.value().network.transports().to_vec(),
        };
        state.adding.run(
            cx,
            crate::feat::probe_listener(request),
            move |this, outcome, _| match outcome {
                ListenerProbeOutcome::Available => {
                    this.tunnels.form.edit(|tunnels| tunnels.entries.push(entry));
                    this.tunnels.entry.edit(|tunnel| {
                        *tunnel = NewTunnel {
                            group: tunnel.group.take(),
                            proxy: tunnel.proxy.take(),
                            ..NewTunnel::EMPTY
                        };
                    });
                }
                ListenerProbeOutcome::Conflict { port, .. } => kit::error(super::ports::port_in_use(port)),
                ListenerProbeOutcome::Invalid { message } | ListenerProbeOutcome::Indeterminate { message } => {
                    kit::error(message);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_blocks_saving_or_discarding_an_already_dirty_list() -> Result<(), SharedString> {
        let mut form = SectionForm::new("tunnels", Tunnels { entries: Vec::new() }, |view| {
            &mut view.tunnels.form
        });
        let entry = NewTunnel {
            local_addr: "127.0.0.1".into(),
            local_port: "6553".into(),
            target_addr: "8.8.8.8".into(),
            target_port: "53".into(),
            ..NewTunnel::EMPTY
        };
        let entry = entry.entry()?;
        form.edit(|list| list.entries.push(entry));
        assert!(form.tunnel_save_state(true).dirty);
        assert!(form.tunnel_save_state(true).busy);
        assert!(!form.tunnel_save_state(false).busy);
        Ok(())
    }
}
