//! Network settings pane: system proxy, TUN, listeners, Mihomo options, DNS, controller,
//! tunnels and interfaces. Each section keeps edited drafts across async refreshes.

mod controller;
mod direct_apps;
mod dns;
mod fields;
mod interfaces;
mod mihomo;
mod model;
mod network_rules;
mod ports;
mod sysproxy;
mod tun;
mod tunnels;
mod validation;
mod widgets;

use gpui::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, Disableable as _};
use phoenix_mihomo::models::BaseConfig;
use phoenix_proxy_view::ProxyViewV1;
use serde_yaml_ng::Mapping;

use crate::cmd::{self, AutoProxy, SystemProxy};
use crate::config::{ClashInfo, Config, IClashTemp, IVerge, MixedPort, runtime::IRuntime};
use crate::core::{
    handle::Handle,
    runstate::{RUN_STATE, RunStateView},
};
use crate::ui::kit::{self, tr};
use crate::ui::preferences::interaction;
use network_interface::NetworkInterface;
use phoenix_draft::SharedDraft;

use self::fields::Queue;
use self::widgets::{ghost_button, primary_button};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Sysproxy,
    Tun,
    Ports,
    Sniffer,
    Dns,
    Controller,
    Cors,
    Tunnels,
    Interfaces,
    DirectApps,
    Rules,
}

impl Section {
    pub(super) fn title(self) -> String {
        match self {
            Self::Sysproxy => tr("settings.modals.sysproxy.title", "System Proxy"),
            Self::Tun => tr("settings.modals.tun.title", "Tun Mode"),
            Self::Ports => tr("settings.modals.clashPort.title", "Port Config"),
            Self::Sniffer => "Sniffer".into(),
            Self::Dns => tr("settings.modals.dns.dialog.title", "DNS Overwrite"),
            Self::Controller => tr("settings.sections.externalController.title", "External Controller"),
            Self::Cors => tr("settings.sections.externalCors.title", "External Cors Configuration"),
            Self::Tunnels => tr("settings.sections.clash.form.fields.tunnels.title", "Tunnels"),
            Self::Interfaces => tr("settings.modals.networkInterface.title", "Network Interface"),
            Self::DirectApps => tr("settings.sections.system.fields.directApps", "Apps Without Proxy"),
            Self::Rules => tr("settings.modals.networkRules.title", "Network Rules"),
        }
    }

    pub(super) const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Ports => (590., 340.),
            Self::Controller => (570., 310.),
            Self::Cors => (570., 440.),
            Self::Interfaces => (630., 450.),
            Self::Tun | Self::Sysproxy | Self::Sniffer | Self::Rules => (640., 600.),
            Self::Dns | Self::Tunnels => (740., 620.),
            Self::DirectApps => (600., 600.),
        }
    }
}

pub(super) struct SystemStatus {
    pub checked: bool,
    pub enabled: bool,
    pub active: bool,
    pub capable: bool,
    pub service_usable: bool,
}

pub(super) struct Controls {
    pub lan: gpui::Stateful<Div>,
    pub ipv6: gpui::Stateful<Div>,
    pub unified_delay: gpui::Stateful<Div>,
    pub dns: gpui::Stateful<Div>,
    pub port: String,
    pub log_level: Div,
    pub updating_geo: bool,
}

#[derive(Clone, Default)]
pub(super) struct SystemProxySummary {
    pub active: bool,
    pub mixed_port: u16,
    pub address: String,
}

/// Everything the pane reads, loaded together so sections never mix generations.
#[derive(Default)]
pub(super) struct Snapshot {
    verge: SharedDraft<IVerge>,
    clash: SharedDraft<IClashTemp>,
    runtime: SharedDraft<IRuntime>,
    info: ClashInfo,
    run_state: Option<RunStateView>,
    profile: Option<(String, String)>,
    embedded_port: Option<u16>,
    dns_file: Option<String>,
    dns_error: Option<String>,
    hostname: String,
    desired_mixed_port: u16,
    sys_proxy: Option<SystemProxy>,
    auto_proxy: Option<AutoProxy>,
    live: Option<BaseConfig>,
    proxy_view: Option<ProxyViewV1>,
    interfaces: Vec<NetworkInterface>,
    interfaces_error: Option<String>,
    networks: Option<Vec<String>>,
    rule_profiles: Vec<(String, String)>,
}

fn running_mapping(runtime: &IRuntime) -> &Mapping {
    static EMPTY: std::sync::LazyLock<Mapping> = std::sync::LazyLock::new(Mapping::new);
    runtime.config.as_ref().unwrap_or(&EMPTY)
}

impl Snapshot {
    async fn load(section: Option<Section>) -> anyhow::Result<Self> {
        let verge = Config::verge().await.data_arc();
        let clash = Config::clash().await.data_arc();
        let profiles = Config::profiles().await.data_arc();
        let profile = profiles.current.as_ref().map(|uid| {
            let name = profiles
                .get_item(uid)
                .ok()
                .and_then(|item| item.name.clone())
                .unwrap_or_default();
            (uid.to_string(), name.to_string())
        });
        let runtime = Config::runtime().await.latest_arc();
        let mihomo = Handle::mihomo();
        let (sys_proxy, auto_proxy, live, proxy_view, desired_mixed_port, dns_file) = tokio::join!(
            cmd::get_sys_proxy(),
            cmd::get_auto_proxy(),
            mihomo.get_base_config(),
            async {
                if section == Some(Section::Tunnels) {
                    cmd::get_proxy_view().await.ok()
                } else {
                    None
                }
            },
            MixedPort::desired(),
            async {
                if section == Some(Section::Dns) {
                    cmd::get_dns_config_content().await
                } else {
                    Ok(None)
                }
            },
        );
        let (dns_file, dns_error) = match dns_file {
            Ok(content) => (content, None),
            Err(err) => (None, Some(err.to_string())),
        };
        let needs_interfaces = matches!(section, Some(Section::Interfaces | Section::Sysproxy));
        let (interfaces, interfaces_error) = if needs_interfaces {
            match cmd::get_network_interfaces_info() {
                Ok(list) => (list, None),
                Err(err) => (Vec::new(), Some(err.to_string())),
            }
        } else {
            (Vec::new(), None)
        };
        let (networks, rule_profiles) = if section == Some(Section::Rules) {
            let names = crate::feat::network_rules::connected().await.ok();
            let choices = crate::feat::network_rules::profiles(&profiles)
                .map(|(uid, name)| (uid.to_owned(), name.to_owned()))
                .collect();
            (names, choices)
        } else {
            (None, Vec::new())
        };
        Ok(Self {
            networks,
            rule_profiles,
            info: clash.get_client_info(),
            clash,
            runtime,
            verge,
            run_state: Some(RUN_STATE.state().to_view()),
            profile,
            embedded_port: cmd::get_embedded_server_port().ok(),
            dns_file,
            dns_error,
            hostname: if needs_interfaces {
                cmd::get_system_hostname()
            } else {
                String::new()
            },
            desired_mixed_port,
            sys_proxy: sys_proxy.ok(),
            auto_proxy: auto_proxy.ok(),
            live: live.ok(),
            proxy_view,
            interfaces,
            interfaces_error,
        })
    }

    /// System proxy facts shown on Home, from the same rules as the settings panel.
    pub(super) async fn system_proxy_summary() -> SystemProxySummary {
        let verge = Config::verge().await.data_arc();
        let info = Config::clash().await.data_arc().get_client_info();
        let runtime = Config::runtime().await.latest_arc();
        let (sys_proxy, auto_proxy, live, desired) = tokio::join!(
            cmd::get_sys_proxy(),
            cmd::get_auto_proxy(),
            Handle::mihomo().get_base_config(),
            MixedPort::desired(),
        );
        let (sys_proxy, auto_proxy) = (sys_proxy.ok(), auto_proxy.ok());
        let mixed_port =
            model::resolve_displayed_mixed_port(live.as_ref().ok(), running_mapping(&runtime), &verge, &info, desired);
        let active = model::compute_sysproxy_indicator(
            &verge,
            sys_proxy.as_ref(),
            auto_proxy.as_ref(),
            cmd::get_embedded_server_port().ok(),
            mixed_port,
        );
        let host = verge
            .proxy_host
            .as_deref()
            .filter(|h| !h.is_empty())
            .unwrap_or("127.0.0.1");
        let expected = format!("{host}:{mixed_port}");
        let address = if verge.proxy_auto_config.unwrap_or(false) {
            expected
        } else {
            sys_proxy
                .map(|proxy| proxy.server)
                .filter(|server| !server.is_empty() && server != "-" && !server.starts_with(':'))
                .unwrap_or(expected)
        };
        SystemProxySummary {
            active,
            mixed_port,
            address,
        }
    }

    fn mixed_port(&self) -> u16 {
        model::resolve_displayed_mixed_port(
            self.live.as_ref(),
            running_mapping(&self.runtime),
            &self.verge,
            &self.info,
            self.desired_mixed_port,
        )
    }

    /// The running config when it carries `key`, else the app-owned one.
    fn effective(&self, key: &str) -> &Mapping {
        let runtime = running_mapping(&self.runtime);
        if runtime.contains_key(key) {
            runtime
        } else {
            &self.clash.0
        }
    }

    fn core_running(&self) -> bool {
        self.run_state
            .as_ref()
            .is_some_and(|state| state.mode != crate::core::manager::RunningMode::NotRunning)
    }
}

/// State of the open draft-based editor, shown in the save bar below it.
struct SaveState {
    id: &'static str,
    dirty: bool,
    busy: bool,
    error: Option<String>,
    discard: fn(&mut NetworkSettings, &mut Context<NetworkSettings>),
    save: fn(&mut NetworkSettings, &mut Context<NetworkSettings>),
}

pub(crate) struct NetworkSettings {
    section: Option<Section>,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    generation: u64,
    loading: bool,
    loaded: bool,
    snap: Snapshot,
    queue: Queue,
    sysproxy: sysproxy::State,
    tun: tun::State,
    ports: ports::State,
    mihomo: mihomo::State,
    dns: dns::State,
    controller: controller::State,
    tunnels: tunnels::State,
    interfaces: interfaces::State,
    direct_apps: direct_apps::State,
    rules: network_rules::State,
}

impl NetworkSettings {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let queue = Queue::default();
        let entity = cx.entity();
        cx.subscribe_in(&entity, window, Self::confirm_dns).detach();
        Self {
            section: None,
            scroll: ScrollHandle::new(),
            wheel: Default::default(),
            generation: 0,
            loading: false,
            loaded: false,
            snap: Snapshot::default(),
            sysproxy: sysproxy::State::new(&queue, window, cx),
            tun: tun::State::new(&queue, window, cx),
            ports: ports::State::new(&queue, window, cx),
            mihomo: mihomo::State::new(&queue, window, cx),
            dns: dns::State::new(&queue, window, cx),
            controller: controller::State::new(&queue, window, cx),
            tunnels: tunnels::State::new(&queue, window, cx),
            interfaces: interfaces::State::default(),
            direct_apps: direct_apps::State::new(&queue, window, cx),
            rules: network_rules::State::new(&queue, window, cx),
            queue,
        }
    }

    /// Load overview data and the open editor only. The latest generation wins.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.loading = true;
        kit::run(cx, Snapshot::load(self.section), move |this, result, cx| {
            if generation != this.generation {
                return;
            }
            this.loading = false;
            match result {
                Ok(snap) => {
                    this.mihomo.settle();
                    this.dns.reconcile_profile(&snap);
                    match this.section {
                        Some(Section::Sysproxy) => this.sysproxy.apply(&snap, cx),
                        Some(Section::Tun) => this.tun.apply(&snap, cx),
                        Some(Section::Ports) => this.ports.apply(&snap, cx),
                        Some(Section::Sniffer) => this.mihomo.apply(&snap, cx),
                        Some(Section::Dns) => this.dns.apply(&snap, cx),
                        Some(Section::Controller | Section::Cors) => this.controller.apply(&snap, cx),
                        Some(Section::Tunnels) => this.tunnels.apply(&snap),
                        Some(Section::DirectApps) => this.direct_apps.apply(&snap),
                        Some(Section::Rules) => this.rules.apply(&snap),
                        Some(Section::Interfaces) | None => {}
                    }
                    this.snap = snap;
                    if this.section.is_none() {
                        this.close_editor();
                    }
                    this.loaded = true;
                }
                Err(err) => {
                    this.mihomo.settle();
                    kit::error(err);
                }
            }
        });
        cx.notify();
    }

    pub(super) fn select(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = Some(section);
        self.loaded = false;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        interaction::forget_located(cx);
        self.refresh(cx);
    }

    /// Scroll the editor just opened to the row a settings search found.
    pub(super) fn locate(&self, title: String, fallback: Option<String>, cx: &mut Context<Self>) {
        interaction::locate(title, fallback, &self.scroll, cx);
        cx.notify();
    }

    /// The window is hidden, so nothing may keep the core looking up programs.
    pub(super) fn suspend(&mut self) {
        self.direct_apps.close();
    }

    pub(super) fn close_editor(&mut self) {
        self.section = None;
        self.direct_apps.close();
        self.snap.proxy_view = None;
        self.snap.dns_file = None;
        self.snap.interfaces = Vec::new();
        self.snap.networks = None;
        self.snap.rule_profiles = Vec::new();
        self.snap.interfaces_error = None;
        self.snap.hostname = String::new();
    }

    pub(super) fn system_status(&self, tun: bool) -> SystemStatus {
        let run = self.snap.run_state.as_ref();
        let capable = run.is_some_and(|state| state.tun_capable);
        let (active, pending) = if tun {
            (
                capable && self.snap.verge.enable_tun_mode.unwrap_or(false),
                self.tun.toggling,
            )
        } else {
            (self.system_proxy_active(), self.sysproxy.toggling)
        };
        SystemStatus {
            active,
            checked: pending.unwrap_or(active),
            enabled: self.loaded && pending.is_none(),
            capable,
            service_usable: run.is_some_and(|state| state.service_usable),
        }
    }

    pub(super) fn toggle_system(&mut self, tun: bool, enabled: bool, cx: &mut Context<Self>) {
        if tun {
            self.toggle_tun(enabled, cx);
        } else {
            self.toggle_system_proxy(enabled, cx);
        }
    }

    fn save_state(&self, cx: &Context<Self>) -> Option<SaveState> {
        match self.section.filter(|_| self.loaded)? {
            Section::Sysproxy => Some(self.sysproxy.save_state(cx)),
            Section::Tun => Some(self.tun.save_state(cx)),
            Section::Ports => Some(self.ports.save_state(cx)),
            Section::Sniffer => Some(self.mihomo.save_state(cx)),
            Section::Dns => Some(self.dns.save_state(self.snap.dns_error.as_ref(), cx)),
            Section::Controller => Some(self.controller.save_state(cx)),
            Section::Cors => Some(self.controller.cors_save_state()),
            Section::Tunnels => Some(self.tunnels.save_state()),
            Section::Interfaces | Section::DirectApps => None,
            Section::Rules => Some(self.rules.save_state()),
        }
    }

    /// Enter in a single-line input, or Ctrl/Cmd+Enter in a multi-line one.
    fn submit(&mut self, cx: &mut Context<Self>) {
        match self.section {
            // The only inputs here describe an entry to add.
            Some(Section::Cors) => self.add_cors_origin(cx),
            Some(Section::Tunnels) => self.add_tunnel(cx),
            Some(Section::DirectApps) => self.add_typed_app(cx),
            Some(Section::Rules) => self.add_named_rule(cx),
            _ => {
                if let Some(state) = self.save_state(cx).filter(|state| state.dirty && !state.busy) {
                    (state.save)(self, cx);
                }
            }
        }
    }

    /// Dirty indicator with discard and save actions shared by draft-based sections.
    fn save_bar(state: SaveState, cx: &Context<Self>) -> Div {
        let SaveState {
            id,
            dirty,
            busy,
            error,
            discard,
            save,
        } = state;
        let invalid = error.is_some();
        let (text, color) = if let Some(error) = error {
            (error, cx.theme().danger)
        } else if dirty {
            (tr("shared.statuses.unsaved", "Unsaved changes"), cx.theme().warning)
        } else {
            (tr("shared.statuses.saved", "Saved"), cx.theme().muted_foreground)
        };
        kit::row()
            .justify_between()
            .flex_shrink_0()
            .pt_3()
            .px(px(4.))
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(3)
                    .text_size(px(12.))
                    .text_color(color)
                    .child(text),
            )
            .child(
                kit::row()
                    .flex_shrink_0()
                    .child(
                        ghost_button((id, 0usize), tr("shared.actions.cancel", "Cancel"))
                            .disabled(busy || !dirty)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                discard(this, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        primary_button((id, 1usize), tr("shared.actions.save", "Save"))
                            .loading(busy)
                            .disabled(busy || !dirty || invalid)
                            .on_click(cx.listener(move |this, _, _, cx| save(this, cx))),
                    ),
            )
    }
}

impl Render for NetworkSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.queue.flush(window, cx);
        interaction::begin_rows(cx);
        let index = self.section.map_or(0, |s| s as usize + 1);
        let section = if let Some(section) = self.section.filter(|_| self.loaded) {
            match section {
                Section::Sysproxy => self.render_sysproxy(cx),
                Section::Tun => self.render_tun(cx),
                Section::Ports => self.render_ports(cx),
                Section::Sniffer => self.render_sniffer(cx),
                Section::Dns => self.render_dns(cx),
                Section::Controller => self.render_controller(cx),
                Section::Cors => self.cors_card(cx),
                Section::Tunnels => self.render_tunnels(cx),
                Section::Interfaces => self.render_interfaces(cx),
                Section::DirectApps => self.render_direct_apps(cx),
                Section::Rules => self.render_network_rules(cx),
            }
        } else {
            kit::muted(tr("shared.statuses.loading", "Loading..."), cx)
        };
        let bar = self.save_state(cx).map(|state| Self::save_bar(state, cx));
        interaction::claim_enter(div())
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(14.))
            .child({
                let area = div()
                    .id(("network-scroll", index))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(self.wheel.listener(&self.scroll, cx))
                    .child(
                        kit::column()
                            .pl(px(4.))
                            .pr(px(14.))
                            .when(bar.is_some(), |d| d.pb_3())
                            .child(section),
                    );
                kit::scroll_frame(area, &self.scroll).flex_1().w_full().min_h_0()
            })
            .children(bar)
    }
}
