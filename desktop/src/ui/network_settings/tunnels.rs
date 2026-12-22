use gpui::{Context, Div, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px};
use gpui_component::{Disableable as _, Sizable as _, input::Input};
use serde_yaml_ng::Mapping;

use crate::core::listener::{ListenerProbe, ListenerProbeOutcome};
use crate::ui::{
    kit::{self, tr},
    preferences::interaction::mark,
};

use super::fields::{self, Draft, Field, Queue};
use super::model::{TunnelEntry, TunnelNetwork, resolve_tunnel_group_members};
use super::validation::{format_host_port, normalize_host, normalize_listen_host, parse_port};
use super::widgets::{
    Tone, card_title, field_block, ghost_button, mono_badge, primary_button, segmented_frame, segmented_item,
    status_pill,
};
use super::{NetworkSettings, SaveState, Snapshot};

const NETWORKS: [(TunnelNetwork, &str); 3] = [
    (TunnelNetwork::TcpUdp, "TCP + UDP"),
    (TunnelNetwork::Tcp, "TCP"),
    (TunnelNetwork::Udp, "UDP"),
];

pub(super) struct State {
    entries: Draft<Vec<TunnelEntry>>,
    saving: bool,
    local_addr: Field,
    local_port: Field,
    target_addr: Field,
    target_port: Field,
    network: TunnelNetwork,
    group: Option<String>,
    proxy: Option<String>,
    /// Bumped per add, so a late probe reply cannot add a stale entry.
    add_generation: u64,
    adding: bool,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            entries: Draft::default(),
            saving: false,
            local_addr: fields::input(queue, "127.0.0.1", window, cx),
            local_port: fields::input(queue, "6553", window, cx),
            target_addr: fields::input(queue, "8.8.8.8", window, cx),
            target_port: fields::input(queue, "53", window, cx),
            network: TunnelNetwork::TcpUdp,
            group: None,
            proxy: None,
            add_generation: 0,
            adding: false,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot) {
        self.entries
            .sync(TunnelEntry::list_from_mapping(snap.effective("tunnels")));
        // A group or member that left the proxy view reads as the default route.
        let groups = snap.proxy_view.as_ref().map(|view| &view.groups);
        if let Some(group) = &self.group
            && !groups.is_some_and(|groups| groups.iter().any(|item| item.name.as_str() == group.as_str()))
        {
            self.group = None;
            self.proxy = None;
        }
        if let (Some(group), Some(proxy), Some(view)) = (&self.group, &self.proxy, &snap.proxy_view)
            && !resolve_tunnel_group_members(view, group)
                .iter()
                .any(|(name, usable)| *usable && name == proxy)
        {
            self.proxy = None;
        }
    }

    pub(super) fn save_state(&self) -> SaveState {
        SaveState {
            id: "tunnels-save",
            dirty: self.entries.dirty(),
            busy: self.saving,
            error: None,
            discard: |this, _| this.tunnels.entries.reset(),
            save: NetworkSettings::save_tunnels,
        }
    }

    /// The validated entry described by the add form.
    fn candidate(&self, cx: &gpui::App) -> Result<TunnelEntry, String> {
        let message = |key: &str, fallback: &str| {
            tr(
                &format!("settings.sections.clash.form.fields.tunnels.messages.{key}"),
                fallback,
            )
        };
        let [local_addr, local_port, target_addr, target_port] =
            [&self.local_addr, &self.local_port, &self.target_addr, &self.target_port].map(|field| field.trimmed(cx));
        if [&local_addr, &local_port, &target_addr, &target_port]
            .iter()
            .any(|value| value.is_empty())
        {
            return Err(message("incomplete", "Please fill in all required tunnel fields"));
        }
        let local_host = normalize_listen_host(&local_addr)
            .ok_or_else(|| message("invalidLocalAddr", "Invalid local listen address"))?;
        let local_port =
            parse_port(&local_port).ok_or_else(|| message("invalidLocalPort", "Invalid local listen port"))?;
        let target_host =
            normalize_host(&target_addr).ok_or_else(|| message("invalidTargetAddr", "Invalid Target Address"))?;
        let target_port =
            parse_port(&target_port).ok_or_else(|| message("invalidTargetPort", "Invalid Target Port"))?;
        Ok(TunnelEntry {
            network: self.network.to_yaml_names(),
            address: format_host_port(&local_host, local_port),
            target: format_host_port(&target_host, target_port),
            proxy: self.proxy.clone(),
        })
    }
}

impl NetworkSettings {
    pub(super) fn render_tunnels(&self, cx: &Context<Self>) -> Div {
        let state = &self.tunnels;
        let saving = state.saving;
        let entries: Vec<Div> = state
            .entries
            .value
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                kit::row()
                    .justify_between()
                    .py(px(2.))
                    .child(
                        kit::row()
                            .flex_1()
                            .flex_wrap()
                            .min_w_0()
                            .child(status_pill(entry.network.join("+").to_uppercase(), Tone::Primary, cx))
                            .child(mono_badge(format!("{} → {}", entry.address, entry.target), cx))
                            .child(status_pill(
                                entry.proxy.clone().unwrap_or_else(|| {
                                    tr(
                                        "settings.sections.clash.form.fields.tunnels.default",
                                        "Follow Current Configuration",
                                    )
                                }),
                                Tone::Neutral,
                                cx,
                            )),
                    )
                    .child(
                        ghost_button(("tunnel-remove", index), tr("shared.actions.delete", "Delete"))
                            .disabled(saving)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tunnels.entries.value.remove(index);
                                cx.notify();
                            })),
                    )
            })
            .collect();
        let title = tr(
            "settings.sections.clash.form.fields.tunnels.existing",
            "Existing Tunnels",
        );
        let heading = card_title(
            title.clone(),
            Some("Forward a local port to a fixed target through the core.".into()),
            None,
            cx,
        );
        let list = kit::card(cx).child(mark(heading, &title, cx)).when_else(
            entries.is_empty(),
            |card| card.child(kit::muted("No tunnels configured.", cx)),
            |card| card.children(entries),
        );
        kit::column().child(list).child(self.tunnel_form(cx))
    }

    fn tunnel_form(&self, cx: &Context<Self>) -> Div {
        let state = &self.tunnels;
        let busy = state.saving || state.adding;
        let label =
            |key: &str, fallback: &str| tr(&format!("settings.sections.clash.form.fields.tunnels.{key}"), fallback);
        let input = |field: &Field| Input::new(&field.input).small().disabled(busy);
        let networks =
            segmented_frame(cx).children(NETWORKS.into_iter().enumerate().map(|(index, (network, text))| {
                segmented_item(("tunnel-network", index), text, state.network == network, busy).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.tunnels.network = network;
                        cx.notify();
                    },
                ))
            }));

        let groups = self
            .snap
            .proxy_view
            .as_ref()
            .map_or(&[][..], |view| view.groups.as_slice());
        let group_picker = segmented_frame(cx)
            .child(
                segmented_item(
                    ("tunnel-group", 0usize),
                    label("default", "Follow Current Configuration"),
                    state.group.is_none(),
                    busy,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tunnels.group = None;
                    this.tunnels.proxy = None;
                    cx.notify();
                })),
            )
            .children(groups.iter().enumerate().map(|(index, group)| {
                let name = group.name.to_string();
                let selected = state.group.as_deref() == Some(name.as_str());
                segmented_item(("tunnel-group", index + 1), name.clone(), selected, busy).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.tunnels.group = Some(name.clone());
                        this.tunnels.proxy = None;
                        cx.notify();
                    },
                ))
            }));
        let mut form = kit::card(cx)
            .child(card_title(label("actions.addNew", "Add New Tunnel"), None, None, cx))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_3()
                    .child(field_block(
                        label("localAddr", "Local Listen Address"),
                        None,
                        input(&state.local_addr),
                        cx,
                    ))
                    .child(field_block(
                        label("localPort", "Local Listen Port"),
                        None,
                        input(&state.local_port),
                        cx,
                    ))
                    .child(field_block(
                        label("targetAddr", "Target Address"),
                        None,
                        input(&state.target_addr),
                        cx,
                    ))
                    .child(field_block(
                        label("targetPort", "Target Port"),
                        None,
                        input(&state.target_port),
                        cx,
                    )),
            )
            .child(field_block(label("protocols", "Protocol"), None, networks, cx))
            .child(field_block(
                label("proxyGroup", "Proxy Group"),
                Some(label("optional", "Optional").into()),
                group_picker,
                cx,
            ));

        if let (Some(group), Some(view)) = (&state.group, &self.snap.proxy_view) {
            let members =
                segmented_frame(cx).children(resolve_tunnel_group_members(view, group).into_iter().enumerate().map(
                    |(index, (name, usable))| {
                        let selected = state.proxy.as_deref() == Some(name.as_str());
                        segmented_item(("tunnel-proxy", index), name.clone(), selected, busy || !usable).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.tunnels.proxy =
                                    (this.tunnels.proxy.as_deref() != Some(name.as_str())).then(|| name.clone());
                                cx.notify();
                            }),
                        )
                    },
                ));
            form = form.child(field_block(
                label("proxyNode", "Proxy Node"),
                Some(label("optional", "Optional").into()),
                members,
                cx,
            ));
        }
        form.child(
            kit::row().justify_end().child(
                primary_button("tunnel-add", label("actions.add", "Add"))
                    .loading(state.adding)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.add_tunnel(cx))),
            ),
        )
    }

    pub(super) fn add_tunnel(&mut self, cx: &mut Context<Self>) {
        if self.tunnels.adding || self.tunnels.saving {
            return;
        }
        let entry = match self.tunnels.candidate(cx) {
            Ok(entry) => entry,
            Err(error) => {
                kit::error(error);
                return;
            }
        };
        if self
            .tunnels
            .entries
            .value
            .iter()
            .any(|item| item.address == entry.address)
        {
            kit::error(format!("Another tunnel already listens on {}", entry.address));
            return;
        }
        // The core does not listen on tunnel ports until saved, so any listener is a conflict.
        let request = ListenerProbe {
            address: entry.address.clone(),
            transports: self.tunnels.network.to_transports(),
        };
        self.tunnels.add_generation += 1;
        let generation = self.tunnels.add_generation;
        self.tunnels.adding = true;
        kit::run(
            cx,
            async move { Ok(crate::cmd::probe_listener(request).await?) },
            move |this, result, cx| {
                if generation != this.tunnels.add_generation {
                    return;
                }
                this.tunnels.adding = false;
                match result {
                    Ok(ListenerProbeOutcome::Available) => {
                        this.tunnels.entries.value.push(entry);
                        for field in [
                            &this.tunnels.local_addr,
                            &this.tunnels.local_port,
                            &this.tunnels.target_addr,
                            &this.tunnels.target_port,
                        ] {
                            field.set("", cx);
                        }
                        this.tunnels.network = TunnelNetwork::TcpUdp;
                    }
                    Ok(ListenerProbeOutcome::Conflict { port, .. }) => kit::error(
                        tr(
                            "settings.modals.clashPort.messages.portInUse",
                            "Port {{port}} is already in use",
                        )
                        .replace("{{port}}", &port.to_string()),
                    ),
                    Ok(ListenerProbeOutcome::Invalid { message } | ListenerProbeOutcome::Indeterminate { message }) => {
                        kit::error(message)
                    }
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn save_tunnels(&mut self, cx: &mut Context<Self>) {
        let mut patch = Mapping::new();
        patch.insert("tunnels".into(), TunnelEntry::list_to_yaml(&self.tunnels.entries.value));
        self.tunnels.saving = true;
        kit::run(
            cx,
            async move { Ok(crate::cmd::patch_clash_config(patch).await?) },
            |this, result, cx| {
                this.tunnels.saving = false;
                match result {
                    Ok(()) => kit::notice(tr(
                        "shared.feedback.notifications.common.saveSuccess",
                        "Saved Successfully",
                    )),
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
