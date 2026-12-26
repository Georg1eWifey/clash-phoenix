//! Search order, aliases and platform availability follow the settings catalog.
//! English names stay searchable when the active locale changes.
use super::{Backup, Core, Network, Panel, Preference};
use crate::{
    feat,
    ui::locale::{en_text, t, tr_dynamic},
};

#[derive(Clone, Copy)]
struct Group {
    section: &'static str,
    path: &'static str,
    panel: Option<Panel>,
}

impl Group {
    const fn entry(self, key: &'static str, aliases: &'static str) -> Entry {
        Entry {
            group: self,
            key,
            aliases,
        }
    }
}

struct Entry {
    group: Group,
    key: &'static str,
    aliases: &'static str,
}

pub(super) struct Match {
    pub key: &'static str,
    pub title: String,
    pub path: String,
    pub panel: Option<Panel>,
    /// Shown instead when the setting it names hides this one.
    pub fallback: Option<String>,
    score: usize,
}

/// The setting to point at while it keeps `key` hidden, or when `key` is a button beside it.
fn fallback(key: &str) -> Option<String> {
    let target = match key {
        "settings.modals.sysproxy.fields.alwaysUseDefaultBypass"
        | "settings.modals.sysproxy.fields.enableBypassCheck"
        | "settings.modals.sysproxy.fields.proxyBypass"
        | "settings.modals.sysproxy.fields.pacScriptContent"
        | "settings.modals.sysproxy.actions.editPac" => t!("settings.modals.sysproxy.fields.usePacMode"),
        "settings.modals.clashPort.actions.random" => t!("settings.modals.clashPort.fields.mixed"),
        "settings.sections.externalCors.actions.add" => t!("settings.sections.externalCors.fields.allowedOrigins"),
        "settings.sections.clash.form.fields.tunnels.proxyNode" => {
            t!("settings.sections.clash.form.fields.tunnels.proxyGroup")
        }
        "settings.components.verge.layout.fields.hoverNavigatorDelay" => {
            t!("settings.components.verge.layout.fields.hoverNavigator")
        }
        "settings.modals.misc.fields.autoDelayDetectionInterval" => {
            t!("settings.modals.misc.fields.autoDelayDetection")
        }
        "settings.modals.misc.fields.speedTestUrl" => t!("settings.modals.misc.fields.enableSpeedTest"),
        "settings.modals.liteMode.fields.delay" => t!("settings.modals.liteMode.toggles.autoEnter"),
        "settings.components.verge.theme.fields.background" | "settings.components.verge.theme.fields.surface" => {
            t!("settings.components.verge.theme.actions.create")
        }
        _ => return None,
    };
    Some(target.to_string())
}

/// Also found by the name of any scheme it offers.
const COLOR_SCHEME: &str = "settings.components.verge.basic.fields.themeMode";

/// Its row only exists while there is Clash Verge data to import.
const VERGE_IMPORT: &str = "settings.components.verge.advanced.fields.importFromClashVerge";

pub(super) fn search(query: &str) -> Vec<Match> {
    search_with(query, feat::clash_verge_source_found())
}

fn search_with(query: &str, verge_source_found: bool) -> Vec<Match> {
    let query = query.to_lowercase();
    let words = query.split_whitespace().collect::<Vec<_>>();
    if words.is_empty() {
        return Vec::new();
    }
    let mut results = Vec::new();
    for entry in ENTRIES
        .iter()
        .filter(|entry| verge_source_found || entry.key != VERGE_IMPORT)
    {
        let title = tr_dynamic(entry.key);
        let english = en_text(entry.key);
        let names = format!("{title} {english}").to_lowercase();
        let Group { section, path, panel } = entry.group;
        let section_title = tr_dynamic(section);
        let path_title = tr_dynamic(path);
        let mut other = format!(
            "{section_title} {} {} {path_title} {}",
            en_text(section),
            entry.aliases,
            en_text(path)
        );
        if entry.key == COLOR_SCHEME {
            for scheme in crate::ui::style::presets() {
                other.push(' ');
                other.push_str(&scheme.name);
            }
        }
        let other = other.to_lowercase();
        if words.iter().all(|word| names.contains(word) || other.contains(word)) {
            results.push(Match {
                key: entry.key,
                title: title.to_string(),
                path: if section_title == path_title {
                    section_title.to_string()
                } else {
                    format!("{section_title} / {path_title}")
                },
                panel,
                fallback: fallback(entry.key),
                score: words.iter().filter(|word| names.contains(**word)).count(),
            });
        }
    }
    results.sort_by_key(|result| std::cmp::Reverse(result.score));
    results
}

const SYSTEM: Group = Group {
    section: "settings.sections.system.title",
    path: "settings.sections.system.title",
    panel: None,
};
const TUN: Group = Group {
    section: "settings.sections.system.title",
    path: "settings.modals.tun.title",
    panel: Some(Panel::Network(Network::Tun)),
};
const SYSPROXY: Group = Group {
    section: "settings.sections.system.title",
    path: "settings.modals.sysproxy.title",
    panel: Some(Panel::Network(Network::Sysproxy)),
};
const CLASH: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.title",
    panel: None,
};
const NETWORK_INTERFACE: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.title",
    panel: Some(Panel::Network(Network::Interfaces)),
};
const DNS: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.modals.dns.dialog.title",
    panel: Some(Panel::Network(Network::Dns)),
};
const DNS_RESET: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.modals.dns.dialog.title",
    panel: Some(Panel::Network(Network::Dns)),
};
const CLASH_PORT: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.modals.clashPort.title",
    panel: Some(Panel::Network(Network::Ports)),
};
const CONTROLLER: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.externalController.title",
    panel: Some(Panel::Network(Network::Controller)),
};
const EXTERNAL_CONTROLLER_CORS: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.externalCors.title",
    panel: Some(Panel::Network(Network::Cors)),
};
const WEB_UI: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.title",
    panel: Some(Panel::Preference(Preference::WebUi)),
};
const WEB_UI_ACTIONS: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.modals.webUI.title",
    panel: Some(Panel::Preference(Preference::WebUi)),
};
const CLASH_CORE: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.form.fields.clashCore",
    panel: Some(Panel::Core(Core::Core)),
};
const CORE_VARIANTS: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.title",
    panel: Some(Panel::Core(Core::Core)),
};
const TUNNELS: Group = Group {
    section: "settings.sections.clash.title",
    path: "settings.sections.clash.form.fields.tunnels.title",
    panel: Some(Panel::Network(Network::Tunnels)),
};
const BASIC: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.components.verge.basic.title",
    panel: None,
};
const THEME: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.components.verge.theme.title",
    panel: Some(Panel::Preference(Preference::Theme)),
};
const LAYOUT: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.components.verge.layout.title",
    panel: Some(Panel::Preference(Preference::Layout)),
};
const LAYOUT_FIELDS: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.components.verge.basic.fields.layoutSetting",
    panel: Some(Panel::Preference(Preference::Layout)),
};
const MISC: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.modals.misc.title",
    panel: Some(Panel::Preference(Preference::Misc)),
};
const HOTKEY: Group = Group {
    section: "settings.components.verge.basic.title",
    path: "settings.modals.hotkey.title",
    panel: Some(Panel::Preference(Preference::Hotkey)),
};
const ADVANCED: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.components.verge.advanced.title",
    panel: None,
};
const BACKUP: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.modals.backup.title",
    panel: Some(Panel::Backup(Backup::Main)),
};
const BACKUP_HISTORY: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.modals.backup.title",
    panel: Some(Panel::Backup(Backup::History)),
};
const BACKUP_WEBDAV: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.modals.backup.webdav.title",
    panel: Some(Panel::Backup(Backup::WebDav)),
};
const BACKUP_ACTIONS: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.modals.backup.history.title",
    panel: Some(Panel::Backup(Backup::History)),
};
const LITE_MODE: Group = Group {
    section: "settings.components.verge.advanced.title",
    path: "settings.modals.liteMode.title",
    panel: Some(Panel::Preference(Preference::Lite)),
};

#[rustfmt::skip]
const ENTRIES: &[Entry] = &[
    SYSTEM.entry("settings.sections.system.toggles.tunMode", "TUN 虚拟网卡 vpn"),
    SYSTEM.entry("settings.sections.proxyControl.actions.uninstallService", "service uninstall"),
    TUN.entry("settings.modals.tun.fields.stack", "stack TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.dnsMode", "dns mode TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.device", "device TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.autoRoute", "auto route TUN 虚拟网卡"),
    #[cfg(target_os = "linux")]
    TUN.entry("settings.modals.tun.fields.autoRedirect", "auto redirect TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.strictRoute", "strict route TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.autoDetectInterface", "auto detect interface TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.dnsHijack", "dns hijack TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.mtu", "mtu TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.routeExcludeAddress", "route exclude address TUN 虚拟网卡"),
    TUN.entry("shared.actions.resetToDefault", "tun viewer reset"),
    SYSTEM.entry("settings.sections.system.toggles.systemProxy", "system proxy 系统代理"),
    #[cfg(any(windows, target_os = "linux"))]
    Group { panel: Some(Panel::Network(Network::Rules)), ..SYSTEM }.entry("settings.modals.networkRules.title", "wifi ssid network office home"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyHost", "proxy host 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.usePacMode", "use pac mode 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyGuard", "proxy guard 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.guardDuration", "guard duration 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.alwaysUseDefaultBypass", "always use default bypass 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.enableBypassCheck", "enable bypass check 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyBypass", "proxy bypass 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.pacScriptContent", "pac script content 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.actions.editPac", "edit pac 代理 PAC bypass 绕过"),
    SYSTEM.entry("settings.sections.system.fields.directApps", "game bypass exclude process exe direct split tunnel"),
    SYSTEM.entry("settings.sections.system.fields.autoLaunch", "auto launch"),
    SYSTEM.entry("settings.sections.system.fields.silentStart", "silent start"),
    SYSTEM.entry("settings.sections.system.fields.startWithoutProxy", "launch startup system proxy disabled 系统代理 启动"),
    CLASH.entry("settings.sections.clash.form.fields.allowLan", "allow lan"),
    NETWORK_INTERFACE.entry("settings.modals.networkInterface.title", "network interface viewer"),
    CLASH.entry("settings.sections.clash.form.fields.dnsOverwrite", "dns overwrite"),
    DNS.entry("settings.modals.dns.fields.enable", "enable DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.listen", "listen DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.enhancedMode", "enhancedMode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpRange", "fakeIpRange DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpRange6", "fakeIpRange6 DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpFilterMode", "fakeIpFilterMode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.ipv6.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.preferH3.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.respectRules.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.useHosts.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.useSystemHosts.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.directPolicy.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.defaultNameserver.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.nameserver.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallback.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.proxy.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.directNameserver.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpFilter.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.nameserverPolicy.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.geoipFiltering.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.geoipCode", "geoipCode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallbackIpCidr.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallbackDomain.label", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.hosts.label", "label DNS 域名解析 DNS 域名解析"),
    DNS_RESET.entry("shared.actions.resetToDefault", "dns viewer reset DNS 域名解析"),
    CLASH.entry("settings.sections.clash.form.fields.ipv6", "ipv6"),
    CLASH.entry("settings.sections.clash.form.fields.unifiedDelay", "unified delay"),
    CLASH.entry("settings.sections.clash.form.fields.logLevel", "log level"),
    CLASH.entry("settings.sections.clash.form.fields.portConfig", "port config"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.socks", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.http", "clash port viewer"),
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    CLASH_PORT.entry("settings.modals.clashPort.fields.redir", "clash port viewer"),
    #[cfg(target_os = "linux")]
    CLASH_PORT.entry("settings.modals.clashPort.fields.tproxy", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.mixed", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.actions.random", "port random"),
    CLASH.entry("settings.sections.clash.form.fields.external", "external"),
    CONTROLLER.entry("settings.sections.externalController.fields.enable", "enable"),
    CONTROLLER.entry("settings.sections.externalController.fields.address", "address"),
    CONTROLLER.entry("settings.sections.externalController.fields.secret", "secret"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.fields.allowPrivateNetwork", "allow private network"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.fields.allowedOrigins", "allowed origins"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.actions.add", "add"),
    CLASH.entry("settings.sections.clash.form.fields.webUI", "web ui"),
    WEB_UI.entry("settings.modals.webUI.title", "web ui viewer"),
    WEB_UI_ACTIONS.entry("shared.actions.new", "web ui new"),
    WEB_UI_ACTIONS.entry("shared.actions.edit", "web ui edit"),
    WEB_UI_ACTIONS.entry("shared.actions.delete", "web ui delete"),
    WEB_UI_ACTIONS.entry("settings.modals.webUI.actions.openUrl", "web ui open"),
    CLASH.entry("settings.sections.clash.form.fields.clashCore", "clash core"),
    CLASH_CORE.entry("shared.actions.upgrade", "core upgrade"),
    CLASH_CORE.entry("shared.actions.restart", "core restart"),
    CORE_VARIANTS.entry("settings.sections.clash.form.fields.clashCore", "core variants"),
    #[cfg(target_os = "windows")]
    CLASH.entry("settings.sections.clash.form.fields.openUwpTool", "open uwp tool"),
    CLASH.entry("settings.sections.clash.form.fields.updateGeoData", "update geo data"),
    CLASH.entry("settings.sections.clash.form.fields.tunnels.title", "title"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.existing", "existing"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.default", "default"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.protocols", "protocols"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.localAddr", "local addr"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.localPort", "local port"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.targetAddr", "target addr"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.targetPort", "target port"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.proxyGroup", "proxy group"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.proxyNode", "proxy node"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.actions.add", "add"),
    BASIC.entry("settings.components.verge.basic.fields.language", "language"),
    BASIC.entry(COLOR_SCHEME, "theme mode setting palette dark light system 主题 外观 配色"),
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    BASIC.entry("settings.components.verge.basic.fields.trayClickEvent", "tray click event"),
    BASIC.entry("settings.components.verge.basic.fields.copyEnvType", "copy env type"),
    BASIC.entry("settings.components.verge.basic.fields.startPage", "start page"),
    BASIC.entry("settings.components.verge.basic.fields.logoAction", "logo icon click action phoenix 图标 点击"),
    BASIC.entry("settings.components.verge.basic.fields.startupScript", "startup script"),
    THEME.entry("settings.components.verge.theme.actions.create", "create custom color scheme palette 主题 外观 自定义"),
    THEME.entry("settings.components.verge.theme.fields.background", "custom color scheme 主题 外观"),
    THEME.entry("settings.components.verge.theme.fields.surface", "custom color scheme background 主题 外观"),
    THEME.entry("settings.components.verge.theme.groups.overrides", "theme colors"),
    THEME.entry("settings.components.verge.theme.fields.fontFamily", "fontFamily theme 主题 外观"),
    THEME.entry("settings.components.verge.theme.fields.primaryColor", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.secondaryColor", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.primaryText", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.secondaryText", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.infoColor", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.warningColor", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.errorColor", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.successColor", "theme viewer"),
    BASIC.entry("settings.components.verge.basic.fields.layoutSetting", "layout setting"),
    LAYOUT.entry("settings.components.verge.basic.actions.browse", "browse layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.trafficGraph", "trafficGraph layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.memoryUsage", "memoryUsage layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.pauseRenderTrafficStatsOnBlur", "pauseRenderTrafficStatsOnBlur layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.toastPosition", "toastPosition layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.hoverNavigator", "hoverNavigator layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.hoverNavigatorDelay", "hoverNavigatorDelay layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.navIcon", "navIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.collapseNavBar", "collapseNavBar layout 布局 托盘"),
    #[cfg(target_os = "macos")]
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.trayIcon", "trayIcon layout 布局 托盘"),
    #[cfg(target_os = "macos")]
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.enableTraySpeed", "enableTraySpeed layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.proxyGroupsDisplayMode", "proxyGroupsDisplayMode layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.showOutboundModesInline", "showOutboundModesInline layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.commonTrayIcon", "commonTrayIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.systemProxyTrayIcon", "systemProxyTrayIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.tunTrayIcon", "tunTrayIcon layout 布局 托盘"),
    BASIC.entry("settings.components.verge.basic.fields.misc", "misc"),
    MISC.entry("settings.modals.misc.fields.appLogLevel", "app log level misc 杂项"),
    MISC.entry("settings.modals.misc.fields.appLogMaxSize", "app log max size misc 杂项"),
    MISC.entry("settings.modals.misc.fields.appLogMaxCount", "app log max count misc 杂项"),
    MISC.entry("settings.modals.misc.fields.trafficHistory", "connections usage sites apps bandwidth privacy"),
    MISC.entry("settings.modals.misc.fields.autoCloseConnections", "auto close connections misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoSwitchSelectorGroup", "auto switch select group misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoCheckUpdate", "auto check update misc 杂项"),
    MISC.entry("settings.modals.misc.fields.enableBuiltinEnhanced", "enable builtin enhanced misc 杂项"),
    MISC.entry("settings.modals.misc.fields.proxyLayoutColumns", "proxy layout columns misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoLogClean", "auto log clean misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoDelayDetection", "auto delay detection misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoDelayDetectionInterval", "auto delay detection interval misc 杂项"),
    MISC.entry("settings.modals.misc.fields.defaultLatencyTest", "default latency test misc 杂项"),
    MISC.entry("settings.modals.misc.fields.defaultLatencyTimeout", "default latency timeout misc 杂项"),
    MISC.entry("settings.modals.misc.fields.latencyConcurrency", "latency delay concurrency parallel speed misc 杂项"),
    MISC.entry("settings.modals.misc.fields.enableSpeedTest", "speed test bandwidth download 测速 misc 杂项"),
    MISC.entry("settings.modals.misc.fields.speedTestUrl", "speed test bandwidth url 测速 misc 杂项"),
    BASIC.entry("settings.components.verge.basic.fields.hotkeySetting", "hotkey setting"),
    HOTKEY.entry("settings.modals.hotkey.toggles.notification", "hotkey notification toast silent 通知"),
    HOTKEY.entry("settings.modals.hotkey.functions.openOrCloseDashboard", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.rule", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.global", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.direct", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.toggleSystemProxy", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.toggleTunMode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.entryLightweightMode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.reactivateProfiles", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.toggles.enableGlobal", "settings.modals.hotkey.toggles.enableGlobal"),
    ADVANCED.entry("settings.components.verge.advanced.fields.backupSetting", "backup setting"),
    ADVANCED.entry(VERGE_IMPORT, "import clash verge rev migrate migration profiles settings 导入 迁移"),
    BACKUP.entry("settings.modals.backup.actions.backup", "backup backup 备份"),
    BACKUP_HISTORY.entry("settings.modals.backup.actions.viewHistory", "view history backup 备份"),
    BACKUP.entry("settings.modals.backup.actions.importBackup", "import backup backup 备份"),
    BACKUP_WEBDAV.entry("settings.modals.backup.fields.webdavUrl", "webdavUrl WebDAV 云备份"),
    BACKUP_WEBDAV.entry("settings.modals.backup.fields.username", "username WebDAV 云备份"),
    BACKUP.entry("settings.modals.backup.auto.scheduleLabel", "scheduleLabel backup 备份"),
    BACKUP.entry("settings.modals.backup.auto.intervalLabel", "intervalLabel backup 备份"),
    BACKUP.entry("settings.modals.backup.auto.changeLabel", "changeLabel backup 备份"),
    BACKUP_HISTORY.entry("settings.modals.backup.folder.title", "backup folder directory path 备份 文件夹 目录"),
    BACKUP_HISTORY.entry("settings.modals.backup.history.title", "备份 历史 恢复 删除 restore delete history"),
    BACKUP_WEBDAV.entry("shared.labels.password", "webdav password"),
    BACKUP_WEBDAV.entry("settings.modals.backup.webdav.acceptInvalidCerts", "webdav certificate self-signed tls https 证书 自签名"),
    BACKUP_WEBDAV.entry("shared.actions.save", "webdav save"),
    BACKUP_WEBDAV.entry("settings.modals.backup.actions.backup", "webdav backup"),
    BACKUP_WEBDAV.entry("shared.actions.refresh", "webdav refresh"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.deleteBackup", "backup history delete"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.restoreBackup", "backup history restore"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.exportBackup", "backup history export"),
    ADVANCED.entry("settings.components.verge.advanced.fields.runtimeConfig", "runtime config"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openConfDir", "open conf dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openCoreDir", "open core dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openLogsDir", "open logs dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.checkUpdates", "check updates"),
    Group { panel: Some(Panel::Core(Core::Graphics)), ..ADVANCED }.entry("settings.components.verge.advanced.fields.graphics", "graphics gpu display renderer driver vulkan direct3d metal dev tools"),
    ADVANCED.entry("settings.components.verge.advanced.fields.liteModeSettings", "lite mode settings"),
    LITE_MODE.entry("settings.modals.liteMode.actions.enterNow", "enter now"),
    LITE_MODE.entry("settings.modals.liteMode.toggles.autoEnter", "auto enter"),
    LITE_MODE.entry("settings.modals.liteMode.fields.delay", "delay"),
    ADVANCED.entry("settings.components.verge.advanced.fields.exit", "exit"),
    ADVANCED.entry("settings.components.verge.advanced.fields.exportDiagnostics", "export diagnostics"),
    ADVANCED.entry("settings.components.verge.advanced.fields.vergeVersion", "verge version"),
    Group { panel: Some(Panel::Network(Network::Sniffer)), ..CLASH }.entry("settings.modals.sniffer.title", "sniff HTTP TLS QUIC"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependent_settings_point_at_the_setting_that_hides_them() {
        crate::ui::locale::select(Some("en"));
        for (query, expected) in [
            ("pac script content", "settings.modals.sysproxy.fields.usePacMode"),
            (
                "delay detection interval",
                "settings.modals.misc.fields.autoDelayDetection",
            ),
        ] {
            let results = search(query);
            let found = results.first().and_then(|result| result.fallback.clone());
            assert_eq!(found, Some(tr_dynamic(expected).to_string()), "{query}");
        }
        // A scheme is found by its own name, and its colours by the button that creates one.
        for preset in crate::ui::style::presets() {
            assert!(
                search(&preset.name).iter().any(|result| result.key == COLOR_SCHEME),
                "{}",
                preset.name
            );
        }
        assert_eq!(
            search("surface").first().and_then(|result| result.fallback.clone()),
            Some("New Theme".to_owned())
        );
        // The window always uses the native titlebar, so there is no such row to open.
        assert!(search("prefer system titlebar").is_empty());
        for found in [true, false] {
            let results = search_with("import clash verge", found);
            assert_eq!(results.iter().any(|result| result.key == VERGE_IMPORT), found);
        }
    }
}
