use gpui::{
    App, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    spinner::Spinner,
};

use super::{Backup, Core, Network, Panel, Preference, Settings, kit, tr};
use crate::ui::{
    core_settings::{Action, CoreSettings},
    preferences::interaction::focus_ring,
};

fn card(key: &str, fallback: &str, cx: &App) -> Div {
    kit::column()
        .gap_0()
        .w_full()
        .flex_shrink_0()
        .py(px(8.))
        .rounded(px(8.))
        .bg(cx.theme().background)
        .child(
            kit::row()
                .h(px(48.))
                .px(px(16.))
                .text_size(px(16.))
                .line_height(px(24.))
                .font_weight(FontWeight::BOLD)
                .child(tr(key, fallback)),
        )
}

fn space() -> Div {
    div().min_w_0().flex_1()
}

fn icon(id: &'static str, name: &str, label: String, cx: &App) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .size(px(28.))
        .p_0()
        .rounded_full()
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(kit::material(name, 18., cx.theme().foreground.opacity(0.75)))
}

fn info(key: &'static str, cx: &App) -> Button {
    icon(key, "InfoRounded", tr(key, ""), cx).opacity(0.7)
}

fn arrow(busy: bool, cx: &App) -> impl IntoElement {
    div().flex().size(px(24.)).items_center().justify_center().when_else(
        busy,
        |d| d.child(Spinner::new().small()),
        |d| d.child(kit::material("ChevronRightRounded", 24., cx.theme().foreground)),
    )
}

impl Settings {
    pub(super) fn cards(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let controls = self.preferences.update(cx, |view, cx| view.controls(window, cx));
        let network = self.network.update(cx, |view, cx| view.controls(window, cx));
        let system = card("settings.sections.system.title", "System Setting", cx)
            .child(self.system_row(true, cx))
            .child(self.system_row(false, cx))
            .child(self.link(
                "settings.sections.system.fields.directApps",
                "Apps Without Proxy",
                Panel::Network(Network::DirectApps),
                None,
                cx,
            ))
            .when(cfg!(any(windows, target_os = "linux")), |card| {
                card.child(self.link(
                    "settings.modals.networkRules.title",
                    "Network Rules",
                    Panel::Network(Network::Rules),
                    None,
                    cx,
                ))
            })
            .child(
                self.item("settings.sections.system.fields.autoLaunch", "Auto Launch", 39., cx)
                    .child(space())
                    .child(controls.auto_launch),
            )
            .child(
                self.item("settings.sections.system.fields.silentStart", "Silent Start", 46., cx)
                    .child(info("settings.sections.system.tooltips.silentStart", cx))
                    .child(space())
                    .child(controls.silent_start),
            )
            .child(
                self.item(
                    "settings.sections.system.fields.startWithoutProxy",
                    "Start With System Proxy Off",
                    46.,
                    cx,
                )
                .child(space())
                .child(controls.start_without_proxy),
            );

        let lan = icon(
            "interfaces",
            "LanRounded",
            tr(
                "settings.sections.clash.form.tooltips.networkInterface",
                "Network Interface",
            ),
            cx,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open(Panel::Network(Network::Interfaces), window, cx)));
        let port = div()
            .id("open-ports")
            .focusable()
            .tab_stop(true)
            .w(px(100.))
            .h(px(38.))
            .flex()
            .items_center()
            .pl(px(13.))
            .border_1()
            .rounded(px(4.))
            .border_color(cx.theme().foreground.opacity(0.23))
            .text_size(px(16.))
            .cursor_pointer()
            .focus_visible(|s| s.border_2().border_color(cx.theme().primary))
            .child(network.port)
            .on_click(cx.listener(|this, _, window, cx| this.open(Panel::Network(Network::Ports), window, cx)));
        let core = self.core.read(cx);
        let clash = card("settings.sections.clash.title", "Clash Setting", cx)
            .child(
                self.item("settings.sections.clash.form.fields.allowLan", "Allow LAN", 46., cx)
                    .child(lan)
                    .child(space())
                    .child(network.lan),
            )
            .child(
                self.item(
                    "settings.sections.clash.form.fields.dnsOverwrite",
                    "DNS Overwrite",
                    46.,
                    cx,
                )
                .child(Self::gear(
                    "dns-settings",
                    Panel::Network(Network::Dns),
                    Network::Dns.title(),
                    cx,
                ))
                .child(info("settings.modals.dns.dialog.profileScope", cx))
                .child(space())
                .child(network.dns),
            )
            .child(
                self.item("settings.sections.clash.form.fields.ipv6", "IPv6", 39., cx)
                    .child(space())
                    .child(network.ipv6),
            )
            .child(
                self.item(
                    "settings.sections.clash.form.fields.unifiedDelay",
                    "Unified Delay",
                    46.,
                    cx,
                )
                .child(info("settings.sections.clash.form.tooltips.unifiedDelay", cx))
                .child(space())
                .child(network.unified_delay),
            )
            .child(
                self.item("settings.sections.clash.form.fields.logLevel", "Log Level", 48., cx)
                    .child(info("settings.sections.clash.form.tooltips.logLevel", cx))
                    .child(space())
                    .child(network.log_level),
            )
            .child(
                self.item("settings.sections.clash.form.fields.portConfig", "Port Config", 48., cx)
                    .child(space())
                    .child(port),
            )
            .child(
                self.item("settings.sections.clash.form.fields.external", "External", 52., cx)
                    .child(Self::gear(
                        "cors-settings",
                        Panel::Network(Network::Cors),
                        tr("settings.sections.externalCors.tooltips.open", "External Cors Settings"),
                        cx,
                    ))
                    .child(space())
                    .child(arrow(false, cx))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open(Panel::Network(Network::Controller), window, cx)),
                    ),
            )
            .child(self.link(
                "settings.sections.clash.form.fields.webUI",
                "Web UI",
                Panel::Preference(Preference::WebUi),
                None,
                cx,
            ))
            .child(
                self.item("settings.sections.clash.form.fields.clashCore", "Clash Core", 48., cx)
                    .child(Self::gear(
                        "core-settings",
                        Panel::Core(Core::Core),
                        Core::Core.title(),
                        cx,
                    ))
                    .child(space())
                    .child(div().pr(px(8.)).text_size(px(16.)).child(core.version())),
            )
            .when(cfg!(windows), |card| {
                card.child(self.action(
                    "settings.sections.clash.form.fields.openUwpTool",
                    "Open UWP Tool",
                    Action::Uwp,
                    Some("settings.sections.clash.form.tooltips.openUwpTool"),
                    cx,
                ))
            })
            .child(
                self.item(
                    "settings.sections.clash.form.fields.updateGeoData",
                    "Update GeoData",
                    45.,
                    cx,
                )
                .child(space())
                .child(arrow(network.updating_geo, cx))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .on_click(cx.listener(|this, _, _, cx| this.network.update(cx, |view, cx| view.update_geo(cx)))),
            )
            .child(self.link(
                "settings.sections.clash.form.fields.tunnels.title",
                "Tunnels",
                Panel::Network(Network::Tunnels),
                None,
                cx,
            ));

        let theme = cx.theme();
        let swatches = [theme.background, theme.primary, theme.secondary, theme.info].map(|color| {
            div()
                .size(px(14.))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(theme.foreground.opacity(0.23))
                .bg(color)
        });
        let accent = theme.primary;
        let scheme = kit::row()
            .id("open-themes")
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{}: {}",
                tr("settings.components.verge.basic.fields.themeMode", "Color Scheme"),
                controls.theme
            ))
            .focusable()
            .tab_stop(true)
            .max_w(px(260.))
            .min_w(px(140.))
            .h(px(38.))
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(6.))
            .border_1()
            .rounded(px(4.))
            .border_color(theme.foreground.opacity(0.23))
            .text_size(px(16.))
            .cursor_pointer()
            .hover(move |s| s.border_color(accent.opacity(0.6)))
            .focus_visible(move |s| s.border_2().border_color(accent))
            .child(div().flex().flex_shrink_0().gap(px(3.)).children(swatches))
            .child(div().flex_1().min_w_0().truncate().child(controls.theme))
            .child(kit::material("ArrowDropDown", 22., theme.muted_foreground))
            .on_click(cx.listener(|this, _, window, cx| this.open(Panel::Preference(Preference::Theme), window, cx)));

        let basic = card("settings.components.verge.basic.title", "Phoenix Basics", cx)
            .child(
                self.item("settings.components.verge.basic.fields.language", "Language", 48., cx)
                    .child(space())
                    .child(controls.language),
            )
            .child(
                self.item(
                    "settings.components.verge.basic.fields.themeMode",
                    "Color Scheme",
                    49.,
                    cx,
                )
                .child(space())
                .child(scheme),
            )
            .when_some(controls.tray, |card, tray| {
                card.child(
                    self.item(
                        "settings.components.verge.basic.fields.trayClickEvent",
                        "Tray Click Event",
                        48.,
                        cx,
                    )
                    .child(space())
                    .child(tray),
                )
            })
            .child(
                self.item(
                    "settings.components.verge.basic.fields.copyEnvType",
                    "Copy Env Type",
                    48.,
                    cx,
                )
                .child(controls.copy)
                .child(space())
                .child(controls.env),
            )
            .child(
                self.item(
                    "settings.components.verge.basic.fields.startPage",
                    "Start Page",
                    48.,
                    cx,
                )
                .child(space())
                .child(controls.start_page),
            )
            .child(
                self.item(
                    "settings.components.verge.basic.fields.logoAction",
                    "Logo Click",
                    48.,
                    cx,
                )
                .child(space())
                .child(controls.logo),
            )
            .child(
                self.item(
                    "settings.components.verge.basic.fields.startupScript",
                    "Startup Script",
                    46.,
                    cx,
                )
                .child(space())
                .child(controls.script),
            )
            .child(self.link(
                "settings.components.verge.basic.fields.layoutSetting",
                "Layout Setting",
                Panel::Preference(Preference::Layout),
                None,
                cx,
            ))
            .child(self.link(
                "settings.components.verge.basic.fields.misc",
                "Miscellaneous",
                Panel::Preference(Preference::Misc),
                None,
                cx,
            ))
            .child(self.link(
                "settings.components.verge.basic.fields.hotkeySetting",
                "Hotkey Setting",
                Panel::Preference(Preference::Hotkey),
                None,
                cx,
            ));

        let advanced = card("settings.components.verge.advanced.title", "Advanced Settings", cx)
            .child(self.link(
                "settings.components.verge.advanced.fields.backupSetting",
                "Backup Setting",
                Panel::Backup(Backup::Main),
                Some("settings.components.verge.advanced.tooltips.backupInfo"),
                cx,
            ))
            .when_some(self.verge_source.clone(), |card, summary| {
                card.child(
                    self.item(
                        "settings.components.verge.advanced.fields.importFromClashVerge",
                        "Import from Clash Verge",
                        45.,
                        cx,
                    )
                    .child(space())
                    .child(arrow(false, cx))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_verge_import(summary.clone(), window, cx);
                    })),
                )
            })
            .child(self.link(
                "settings.components.verge.advanced.fields.runtimeConfig",
                "Runtime Config",
                Panel::Runtime,
                None,
                cx,
            ))
            .child(self.action(
                "settings.components.verge.advanced.fields.openConfDir",
                "Open Conf Dir",
                Action::Conf,
                Some("settings.components.verge.advanced.tooltips.openConfDir"),
                cx,
            ))
            .child(self.action(
                "settings.components.verge.advanced.fields.openCoreDir",
                "Open Core Dir",
                Action::CoreDir,
                None,
                cx,
            ))
            .child(self.action(
                "settings.components.verge.advanced.fields.openLogsDir",
                "Open Logs Dir",
                Action::Logs,
                None,
                cx,
            ))
            .child(self.action(
                "settings.components.verge.advanced.fields.checkUpdates",
                "Check for Updates",
                Action::Update,
                None,
                cx,
            ))
            .child(self.link(
                "settings.components.verge.advanced.fields.graphics",
                "Graphics & display",
                Panel::Core(Core::Graphics),
                None,
                cx,
            ))
            .child(self.link(
                "settings.components.verge.advanced.fields.liteModeSettings",
                "LightWeight Mode Settings",
                Panel::Preference(Preference::Lite),
                Some("settings.components.verge.advanced.tooltips.liteMode"),
                cx,
            ))
            .child(self.action(
                "settings.components.verge.advanced.fields.exit",
                "Exit",
                Action::Exit,
                None,
                cx,
            ))
            .child(
                self.item(
                    "settings.components.verge.advanced.fields.exportDiagnostics",
                    "Export Diagnostic Info",
                    46.,
                    cx,
                )
                .child(
                    icon(
                        "copy-diagnostic",
                        "ContentCopyRounded",
                        tr("shared.actions.copy", "Copy"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.core
                            .update(cx, |view, cx| view.act(Action::Diagnostics, window, cx))
                    })),
                ),
            )
            .child(
                self.item(
                    "settings.components.verge.advanced.fields.vergeVersion",
                    "Phoenix Version",
                    48.,
                    cx,
                )
                .child(
                    icon(
                        "copy-version",
                        "ContentCopyRounded",
                        tr("settings.components.verge.advanced.actions.copyVersion", "Copy Version"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.core.update(cx, |view, cx| view.act(Action::Version, window, cx))
                    })),
                )
                .child(space())
                .child(div().text_size(px(16.)).pr(px(8.)).child(CoreSettings::app_version())),
            );

        let wide = window.viewport_size().width >= px(900.);
        let column = || {
            kit::column()
                .gap(px(12.))
                .min_w_0()
                .when_else(wide, |d| d.flex_1(), |d| d.w_full())
        };
        div()
            .flex()
            .w_full()
            .items_start()
            .p(px(10.))
            .pr(px(18.))
            .gap(px(12.))
            .when(!wide, |d| d.flex_col())
            .text_color(cx.theme().foreground)
            .child(column().child(system).child(clash))
            .child(column().child(basic).child(advanced))
    }

    fn base(&self, key: &'static str, height: f32, cx: &App) -> Stateful<Div> {
        let hover = cx
            .theme()
            .foreground
            .opacity(if cx.theme().is_dark() { 0.08 } else { 0.04 });
        let focus = cx.theme().primary.opacity(0.16);
        kit::row()
            .id(key)
            .gap_0()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .px(px(16.))
            .text_size(px(14.))
            .line_height(px(21.))
            .hover(move |s| s.bg(hover))
            .focus_visible(move |s| s.bg(focus))
            .when(self.search.target == Some(key), |row| {
                row.relative()
                    .child(self.search.highlight(&self.scroll, cx.theme().primary))
            })
    }

    fn item(&self, key: &'static str, fallback: &'static str, height: f32, cx: &App) -> Stateful<Div> {
        self.base(key, height, cx)
            .child(div().min_w_0().truncate().child(tr(key, fallback)))
    }

    fn link(
        &self,
        key: &'static str,
        label: &'static str,
        panel: Panel,
        tip: Option<&'static str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.item(key, label, if tip.is_some() { 52. } else { 45. }, cx)
            .when_some(tip, |row, key| row.child(info(key, cx)))
            .child(space())
            .child(arrow(false, cx))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.open(panel, window, cx)))
    }

    fn action(
        &self,
        key: &'static str,
        label: &'static str,
        action: Action,
        tip: Option<&'static str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let busy = self.core.read(cx).action_busy(action);
        self.item(key, label, if tip.is_some() { 52. } else { 45. }, cx)
            .when_some(tip, |row, key| row.child(info(key, cx)))
            .child(space())
            .child(arrow(busy, cx))
            .when(!busy, |row| {
                row.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.core.update(cx, |view, cx| view.act(action, window, cx));
                    }))
            })
    }

    fn gear(id: &'static str, panel: Panel, label: String, cx: &Context<Self>) -> Button {
        icon(id, "SettingsRounded", label, cx).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open(panel, window, cx);
        }))
    }

    fn system_row(&self, tun: bool, cx: &Context<Self>) -> Stateful<Div> {
        let (key, field, hint, panel, label) = if tun {
            (
                "settings.sections.system.toggles.tunMode",
                "settings.sections.proxyControl.fields.tunMode",
                "settings.sections.proxyControl.tooltips.tunMode",
                Network::Tun,
                "Tun Mode",
            )
        } else {
            (
                "settings.sections.system.toggles.systemProxy",
                "settings.sections.proxyControl.fields.systemProxy",
                "settings.sections.proxyControl.tooltips.systemProxy",
                Network::Sysproxy,
                "System Proxy",
            )
        };
        let status = self.network.read(cx).system_status(tun);
        let fg = cx.theme().foreground;
        let success = cx.theme().success;
        let (glyph, color) = if status.active {
            ("PlayCircleOutlineRounded", success)
        } else {
            (
                "PauseCircleOutlineRounded",
                fg.opacity(if cx.theme().is_dark() { 0.5 } else { 0.38 }),
            )
        };
        let warning = cx.theme().warning;
        self.base(key, 44., cx)
            .pl(px(8.))
            .rounded(px(6.))
            .when(status.active, |r| r.bg(success.opacity(0.07)))
            .child(kit::material(glyph, 24., color))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .mx(px(8.))
                    .child(tr(field, label)),
            )
            .child(Self::gear(
                if tun { "tun-gear" } else { "proxy-gear" },
                Panel::Network(panel),
                tr(hint, label),
                cx,
            ))
            .when(tun && !status.capable, |row| {
                row.child(
                    Button::new("tun-warning")
                        .ghost()
                        .small()
                        .size(px(28.))
                        .rounded_full()
                        .p_0()
                        .ml(px(8.))
                        .tooltip(tr(
                            "settings.sections.proxyControl.tooltips.tunUnavailable",
                            "TUN requires Service Mode or Admin Mode",
                        ))
                        .child(kit::material("WarningRounded", 18., warning))
                        .on_click(cx.listener(|this, _, window, cx| this.open(Panel::Core(Core::Service), window, cx))),
                )
            })
            .when(tun && status.service_usable, |row| {
                row.child(
                    icon(
                        "remove-service",
                        "DeleteForeverRounded",
                        tr(
                            "settings.sections.proxyControl.actions.uninstallService",
                            "Uninstall Service",
                        ),
                        cx,
                    )
                    .ml(px(8.))
                    .on_click(cx.listener(|this, _, window, cx| this.open(Panel::Core(Core::Uninstall), window, cx))),
                )
            })
            .child(space())
            .child(focus_ring(
                kit::toggle(
                    if tun { "tun" } else { "sysproxy" },
                    status.checked,
                    status.enabled,
                    cx,
                    cx.listener(move |this, value: &bool, window, cx| {
                        if tun && *value && !this.network.read(cx).system_status(true).capable {
                            this.open(Panel::Core(Core::EnableTun), window, cx);
                        } else {
                            this.network.update(cx, |view, cx| view.toggle_system(tun, *value, cx));
                        }
                    }),
                ),
                cx,
            ))
    }
}
