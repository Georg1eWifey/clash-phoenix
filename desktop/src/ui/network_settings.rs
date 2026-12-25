//! Network settings pane: system proxy, TUN, listeners, Mihomo options, DNS, controller,
//! tunnels and interfaces. Each section keeps edited drafts across async refreshes.

mod controller;
mod direct_apps;
mod dns;
mod form;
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
use gpui_component::{ActiveTheme as _, Disableable as _, button::ButtonVariants as _};
use phoenix_mihomo::models::BaseConfig;
use phoenix_mihomo::proxy_view::ProxyViewV1;
use serde_yaml_ng::Mapping;

use crate::config::{ClashInfo, Config, IClashTemp, IVerge, MixedPort, runtime::IRuntime};
use crate::core::{
    handle::Handle,
    runstate::{RUN_STATE, RunStateView},
    sysinfo, sysopt,
};
use crate::feat;
use crate::ui::{kit, locale::t, preferences::interaction, style::TEXT_SM};
use crate::utils::server::embedded_server_port;
use ::sysproxy::{Autoproxy, Sysproxy};
use network_interface::NetworkInterface;
use phoenix_task::draft::SharedDraft;

use self::form::{SaveForm, SaveState, SectionForm};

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
            Self::Sysproxy => t!("settings.modals.sysproxy.title"),
            Self::Tun => t!("settings.modals.tun.title"),
            Self::Ports => t!("settings.modals.clashPort.title"),
            Self::Sniffer => "Sniffer".into(),
            Self::Dns => t!("settings.modals.dns.dialog.title"),
            Self::Controller => t!("settings.sections.externalController.title"),
            Self::Cors => t!("settings.sections.externalCors.title"),
            Self::Tunnels => t!("settings.sections.clash.form.fields.tunnels.title"),
            Self::Interfaces => t!("settings.modals.networkInterface.title"),
            Self::DirectApps => t!("settings.sections.system.fields.directApps"),
            Self::Rules => t!("settings.modals.networkRules.title"),
        }
        .into()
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
    sys_proxy: Option<Sysproxy>,
    auto_proxy: Option<Autoproxy>,
    live: Option<BaseConfig>,
    proxy_view: Option<std::sync::Arc<ProxyViewV1>>,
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
    async fn load(section: Option<Section>, proxies: super::proxy_source::ProxyRead) -> anyhow::Result<Self> {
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
            sysopt::current_system_proxy(),
            sysopt::current_auto_proxy(),
            mihomo.get_base_config(),
            async {
                if section == Some(Section::Tunnels) {
                    proxies.load().await.ok()
                } else {
                    None
                }
            },
            MixedPort::desired(),
            async {
                if section == Some(Section::Dns) {
                    feat::read_dns_config().await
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
            match sysinfo::network_interface_addresses() {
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
            embedded_port: embedded_server_port().ok(),
            dns_file,
            dns_error,
            hostname: if needs_interfaces {
                sysinfo::system_hostname()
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
            sysopt::current_system_proxy(),
            sysopt::current_auto_proxy(),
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
            embedded_server_port().ok(),
            mixed_port,
        );
        let expected = format!("{}:{mixed_port}", model::proxy_host(&verge));
        let address = if verge.proxy_auto_config.unwrap_or(false) {
            expected
        } else {
            sys_proxy
                .map(|proxy| model::proxy_server(&proxy))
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

pub(crate) struct NetworkSettings {
    proxy_source: super::ProxySource,
    section: Option<Section>,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    load: kit::AsyncJob,
    loaded: bool,
    snap: Snapshot,
    /// Requested positions of the system proxy and TUN switches while they are being written.
    switching: [Option<bool>; 2],
    sysproxy: sysproxy::State,
    tun: SectionForm<model::TunDraft>,
    ports: ports::State,
    mihomo: mihomo::State,
    dns: dns::State,
    controller: controller::State,
    tunnels: tunnels::State,
    interfaces_ipv6: bool,
    direct_apps: direct_apps::State,
    rules: network_rules::State,
}

impl NetworkSettings {
    pub(super) fn new(proxy_source: super::ProxySource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entity = cx.entity();
        cx.subscribe_in(&entity, window, Self::confirm_dns).detach();
        Self {
            proxy_source,
            section: None,
            scroll: ScrollHandle::new(),
            wheel: Default::default(),
            load: kit::AsyncJob::default(),
            loaded: false,
            snap: Snapshot::default(),
            switching: [None; 2],
            sysproxy: sysproxy::State::new(window, cx),
            tun: tun::form(window, cx),
            ports: ports::State::new(window, cx),
            mihomo: mihomo::State::new(window, cx),
            dns: dns::State::new(window, cx),
            controller: controller::State::new(window, cx),
            tunnels: tunnels::State::new(window, cx),
            interfaces_ipv6: false,
            direct_apps: direct_apps::State::new(window, cx),
            rules: network_rules::State::new(window, cx),
        }
    }

    /// The form behind the open editor, if it has a save bar.
    fn form(&mut self) -> Option<&mut dyn SaveForm> {
        Some(match self.section? {
            Section::Sysproxy => &mut self.sysproxy.form,
            Section::Tun => &mut self.tun,
            Section::Ports => &mut self.ports.form,
            Section::Sniffer => &mut self.mihomo.form,
            Section::Dns => &mut self.dns,
            Section::Controller => &mut self.controller.form,
            Section::Cors => &mut self.controller.cors,
            Section::Tunnels => &mut self.tunnels,
            Section::Rules => &mut self.rules.form,
            Section::Interfaces | Section::DirectApps => return None,
        })
    }

    /// Write values changed from code into their inputs.
    fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sysproxy.form.flush(window, cx);
        self.tun.flush(window, cx);
        self.ports.form.flush(window, cx);
        self.mihomo.form.flush(window, cx);
        self.dns.flush(window, cx);
        self.controller.form.flush(window, cx);
        self.controller.entry.flush(window, cx);
        self.tunnels.entry.flush(window, cx);
        self.direct_apps.typed.flush(window, cx);
        self.rules.entry.flush(window, cx);
    }

    /// Load overview data and the open editor only. The latest call wins.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let proxies = self.proxy_source.read();
        let work = Snapshot::load(self.section, proxies.clone());
        self.load.start(cx, work, move |this, result, cx| {
            if this.section == Some(Section::Tunnels) && !this.proxy_source.accepts(&proxies) {
                this.refresh(cx);
                return;
            }
            this.mihomo.settle();
            match result {
                Ok(snap) => this.show(snap),
                Err(err) => kit::error(err),
            }
        });
    }

    fn show(&mut self, snap: Snapshot) {
        self.dns.reconcile_profile(&snap);
        if let Some(form) = self.form() {
            form.load(&snap);
        }
        match self.section {
            Some(Section::Tunnels) => self.tunnels.reconcile_groups(&snap),
            Some(Section::DirectApps) => self.direct_apps.load(&snap),
            _ => {}
        }
        self.snap = snap;
        if self.section.is_none() {
            self.close_editor();
        }
        self.loaded = true;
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
        let active = if tun {
            capable && self.snap.verge.enable_tun_mode.unwrap_or(false)
        } else {
            self.system_proxy_active()
        };
        let requested = self.switching[usize::from(tun)];
        SystemStatus {
            active,
            checked: requested.unwrap_or(active),
            enabled: self.loaded && requested.is_none(),
            capable,
            service_usable: run.is_some_and(|state| state.service_usable),
        }
    }

    pub(super) fn toggle_system(&mut self, tun: bool, enable: bool, cx: &mut Context<Self>) {
        let index = usize::from(tun);
        if self.switching[index].is_some() {
            return;
        }
        // Enabling needs a running core; disabling only writes OS state and must stay available.
        if enable && !tun && !self.snap.core_running() {
            return kit::error(t!("settings.feedback.errors.sysproxy.coreNotReady"));
        }
        if enable && tun && !self.system_status(true).capable {
            return kit::error(t!("settings.sections.proxyControl.tooltips.tunUnavailable"));
        }
        let close_connections = !tun && !enable && self.snap.verge.auto_close_connection.unwrap_or(false);
        let patch = IVerge {
            enable_system_proxy: (!tun).then_some(enable),
            enable_tun_mode: tun.then_some(enable),
            ..IVerge::default()
        };
        self.switching[index] = Some(enable);
        kit::run(
            cx,
            async move {
                feat::patch_verge_config(patch).await?;
                if close_connections {
                    let _ = Handle::mihomo().close_all_connections().await;
                }
                Ok(())
            },
            move |this, result, cx| {
                this.switching[index] = None;
                if let Err(err) = result {
                    kit::error(err);
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    fn save_state(&mut self) -> Option<SaveState> {
        if self.loaded {
            self.form().map(|form| form.save_state())
        } else {
            None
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
            _ => self.save(cx),
        }
    }

    /// Save the open editor unless it has nothing to save or is being saved.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.save_state().filter(|state| state.dirty && !state.busy) else {
            return;
        };
        match state.error {
            Some(error) => kit::error(error),
            None => (state.save)(self, cx),
        }
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        if self.save_state().is_some_and(|state| state.busy) {
            return;
        }
        if let Some(form) = self.form() {
            form.discard();
        }
        if self.section == Some(Section::Ports) {
            self.ports.conflict = None;
        }
        cx.notify();
    }

    /// Dirty indicator with discard and save actions shared by every form.
    fn save_bar(state: SaveState, cx: &Context<Self>) -> Div {
        let SaveState {
            id, dirty, busy, error, ..
        } = state;
        let theme = cx.theme();
        let invalid = error.is_some();
        let (text, color) = match error {
            Some(error) => (error, theme.danger),
            None if dirty => (t!("shared.statuses.unsaved"), theme.warning),
            None => (t!("shared.statuses.saved"), theme.muted_foreground),
        };
        let cancel = kit::button((id, 0usize), t!("shared.actions.cancel"))
            .ghost()
            .disabled(busy || !dirty)
            .on_click(cx.listener(|this, _, _, cx| this.discard(cx)));
        let save = kit::button((id, 1usize), t!("shared.actions.save"))
            .primary()
            .disabled(busy || !dirty || invalid)
            .when(busy, kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        let status = div()
            .flex_1()
            .min_w_0()
            .line_clamp(3)
            .text_size(px(TEXT_SM))
            .text_color(color)
            .child(text);
        kit::row()
            .justify_between()
            .flex_shrink_0()
            .pt_3()
            .px(px(4.))
            .border_t_1()
            .border_color(theme.border)
            .child(status)
            .child(kit::row().flex_shrink_0().child(cancel).child(save))
    }
}

impl Render for NetworkSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush(window, cx);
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
            kit::muted(t!("shared.statuses.loading"), cx)
        };
        let bar = self.save_state().map(|state| Self::save_bar(state, cx));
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
