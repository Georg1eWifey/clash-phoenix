//! Search order, aliases and platform availability follow the settings catalog.
//! English names stay searchable when the active locale changes.
use super::{Backup, Core, Network, Panel, Preference, tr};
use crate::cmd;

#[derive(Clone, Copy)]
struct Group {
    section: (&'static str, &'static str),
    path: (&'static str, &'static str),
    panel: Option<Panel>,
}

impl Group {
    const fn entry(self, key: &'static str, english: &'static str, aliases: &'static str) -> Entry {
        Entry {
            group: self,
            key,
            english,
            aliases,
        }
    }
}

struct Entry {
    group: Group,
    key: &'static str,
    english: &'static str,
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
    let (key, english) = match key {
        "settings.modals.sysproxy.fields.alwaysUseDefaultBypass"
        | "settings.modals.sysproxy.fields.enableBypassCheck"
        | "settings.modals.sysproxy.fields.proxyBypass"
        | "settings.modals.sysproxy.fields.pacScriptContent"
        | "settings.modals.sysproxy.actions.editPac" => ("settings.modals.sysproxy.fields.usePacMode", "Use PAC Mode"),
        "settings.modals.clashPort.actions.random" => ("settings.modals.clashPort.fields.mixed", "Mixed Port"),
        "settings.sections.externalCors.actions.add" => (
            "settings.sections.externalCors.fields.allowedOrigins",
            "Allowed Origins",
        ),
        "settings.sections.clash.form.fields.tunnels.proxyNode" => {
            ("settings.sections.clash.form.fields.tunnels.proxyGroup", "Proxy Group")
        }
        "settings.components.verge.layout.fields.hoverNavigatorDelay" => (
            "settings.components.verge.layout.fields.hoverNavigator",
            "Hover Jump Navigator",
        ),
        "settings.modals.misc.fields.autoDelayDetectionInterval" => {
            ("settings.modals.misc.fields.autoDelayDetection", "Auto Delay Detection")
        }
        "settings.modals.misc.fields.speedTestUrl" => (
            "settings.modals.misc.fields.enableSpeedTest",
            "Show Speed Test on Nodes",
        ),
        "settings.modals.liteMode.fields.delay" => (
            "settings.modals.liteMode.toggles.autoEnter",
            "Auto Enter LightWeight Mode",
        ),
        "settings.components.verge.theme.fields.background" | "settings.components.verge.theme.fields.surface" => {
            ("settings.components.verge.theme.actions.create", "New Theme")
        }
        _ => return None,
    };
    Some(tr(key, english))
}

/// Also found by the name of any scheme it offers.
const COLOR_SCHEME: &str = "settings.components.verge.basic.fields.themeMode";

/// Its row only exists while there is Clash Verge data to import.
const VERGE_IMPORT: &str = "settings.components.verge.advanced.fields.importFromClashVerge";

pub(super) fn search(query: &str) -> Vec<Match> {
    search_with(query, cmd::clash_verge_source_found())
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
        let title = tr(entry.key, entry.english);
        let names = format!("{title} {}", entry.english).to_lowercase();
        let Group { section, path, panel } = entry.group;
        let section_title = tr(section.0, section.1);
        let path_title = tr(path.0, path.1);
        let mut other = format!(
            "{section_title} {} {} {path_title} {}",
            section.1, entry.aliases, path.1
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
                title,
                path: if section_title == path_title {
                    section_title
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
    section: ("settings.sections.system.title", "System Setting"),
    path: ("settings.sections.system.title", "System Setting"),
    panel: None,
};
const TUN: Group = Group {
    section: ("settings.sections.system.title", "System Setting"),
    path: ("settings.modals.tun.title", "Tun Mode"),
    panel: Some(Panel::Network(Network::Tun)),
};
const SYSPROXY: Group = Group {
    section: ("settings.sections.system.title", "System Setting"),
    path: ("settings.modals.sysproxy.title", "System Proxy Setting"),
    panel: Some(Panel::Network(Network::Sysproxy)),
};
const CLASH: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.title", "Clash Setting"),
    panel: None,
};
const NETWORK_INTERFACE: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.title", "Clash Setting"),
    panel: Some(Panel::Network(Network::Interfaces)),
};
const DNS: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.modals.dns.dialog.title", "DNS Overwrite"),
    panel: Some(Panel::Network(Network::Dns)),
};
const DNS_RESET: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.modals.dns.dialog.title", "DNS Overwrite"),
    panel: Some(Panel::Network(Network::Dns)),
};
const CLASH_PORT: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.modals.clashPort.title", "Port Config"),
    panel: Some(Panel::Network(Network::Ports)),
};
const CONTROLLER: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.externalController.title", "External Controller"),
    panel: Some(Panel::Network(Network::Controller)),
};
const EXTERNAL_CONTROLLER_CORS: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.externalCors.title", "External Cors Configuration"),
    panel: Some(Panel::Network(Network::Cors)),
};
const WEB_UI: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.title", "Clash Setting"),
    panel: Some(Panel::Preference(Preference::WebUi)),
};
const WEB_UI_ACTIONS: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.modals.webUI.title", "Web UI"),
    panel: Some(Panel::Preference(Preference::WebUi)),
};
const CLASH_CORE: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.form.fields.clashCore", "Clash Core"),
    panel: Some(Panel::Core(Core::Core)),
};
const CORE_VARIANTS: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.title", "Clash Setting"),
    panel: Some(Panel::Core(Core::Core)),
};
const TUNNELS: Group = Group {
    section: ("settings.sections.clash.title", "Clash Setting"),
    path: ("settings.sections.clash.form.fields.tunnels.title", "Tunnel Management"),
    panel: Some(Panel::Network(Network::Tunnels)),
};
const BASIC: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.components.verge.basic.title", "Phoenix Basics"),
    panel: None,
};
const THEME: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.components.verge.theme.title", "Theme Setting"),
    panel: Some(Panel::Preference(Preference::Theme)),
};
const LAYOUT: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.components.verge.layout.title", "Layout Setting"),
    panel: Some(Panel::Preference(Preference::Layout)),
};
const LAYOUT_FIELDS: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.components.verge.basic.fields.layoutSetting", "Layout Setting"),
    panel: Some(Panel::Preference(Preference::Layout)),
};
const MISC: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.modals.misc.title", "Miscellaneous"),
    panel: Some(Panel::Preference(Preference::Misc)),
};
const HOTKEY: Group = Group {
    section: ("settings.components.verge.basic.title", "Phoenix Basics"),
    path: ("settings.modals.hotkey.title", "Hotkey Setting"),
    panel: Some(Panel::Preference(Preference::Hotkey)),
};
const ADVANCED: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.components.verge.advanced.title", "Advanced Settings"),
    panel: None,
};
const BACKUP: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.modals.backup.title", "Backup Setting"),
    panel: Some(Panel::Backup(Backup::Main)),
};
const BACKUP_HISTORY: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.modals.backup.title", "Backup Setting"),
    panel: Some(Panel::Backup(Backup::History)),
};
const BACKUP_WEBDAV: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.modals.backup.webdav.title", "WebDAV settings"),
    panel: Some(Panel::Backup(Backup::WebDav)),
};
const BACKUP_ACTIONS: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.modals.backup.history.title", "Backup history"),
    panel: Some(Panel::Backup(Backup::History)),
};
const LITE_MODE: Group = Group {
    section: ("settings.components.verge.advanced.title", "Advanced Settings"),
    path: ("settings.modals.liteMode.title", "LightWeight Mode Settings"),
    panel: Some(Panel::Preference(Preference::Lite)),
};

#[rustfmt::skip]
const ENTRIES: &[Entry] = &[
    SYSTEM.entry("settings.sections.system.toggles.tunMode", "Tun Mode", "TUN 虚拟网卡 vpn"),
    SYSTEM.entry("settings.sections.proxyControl.actions.uninstallService", "Uninstall Service", "service uninstall"),
    TUN.entry("settings.modals.tun.fields.stack", "Tun Stack", "stack TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.dnsMode", "DNS Mode", "dns mode TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.device", "Device Name", "device TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.autoRoute", "Auto Route", "auto route TUN 虚拟网卡"),
    #[cfg(target_os = "linux")]
    TUN.entry("settings.modals.tun.fields.autoRedirect", "Auto Redirect", "auto redirect TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.strictRoute", "Strict Route", "strict route TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.autoDetectInterface", "Auto Detect Interface", "auto detect interface TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.dnsHijack", "DNS Hijack", "dns hijack TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.mtu", "Max Transmission Unit", "mtu TUN 虚拟网卡"),
    TUN.entry("settings.modals.tun.fields.routeExcludeAddress", "Route Exclude Address", "route exclude address TUN 虚拟网卡"),
    TUN.entry("shared.actions.resetToDefault", "Reset to Default", "tun viewer reset"),
    SYSTEM.entry("settings.sections.system.toggles.systemProxy", "System Proxy", "system proxy 系统代理"),
    #[cfg(any(windows, target_os = "linux"))]
    Group { panel: Some(Panel::Network(Network::Rules)), ..SYSTEM }.entry("settings.modals.networkRules.title", "Network Rules", "wifi ssid network office home"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyHost", "Proxy Host", "proxy host 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.usePacMode", "Use PAC Mode", "use pac mode 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyGuard", "Proxy Guard", "proxy guard 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.guardDuration", "Guard Duration", "guard duration 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.alwaysUseDefaultBypass", "Always use Default Bypass", "always use default bypass 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.enableBypassCheck", "Validate Proxy Bypass Format", "enable bypass check 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.proxyBypass", "Proxy Bypass Settings: ", "proxy bypass 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.fields.pacScriptContent", "PAC Script Content", "pac script content 代理 PAC bypass 绕过"),
    SYSPROXY.entry("settings.modals.sysproxy.actions.editPac", "Edit PAC", "edit pac 代理 PAC bypass 绕过"),
    SYSTEM.entry("settings.sections.system.fields.directApps", "Apps Without Proxy", "game bypass exclude process exe direct split tunnel"),
    SYSTEM.entry("settings.sections.system.fields.autoLaunch", "Auto Launch", "auto launch"),
    SYSTEM.entry("settings.sections.system.fields.silentStart", "Silent Start", "silent start"),
    SYSTEM.entry("settings.sections.system.fields.startWithoutProxy", "Start With System Proxy Off", "launch startup system proxy disabled 系统代理 启动"),
    CLASH.entry("settings.sections.clash.form.fields.allowLan", "Allow LAN", "allow lan"),
    NETWORK_INTERFACE.entry("settings.modals.networkInterface.title", "Network Interface", "network interface viewer"),
    CLASH.entry("settings.sections.clash.form.fields.dnsOverwrite", "DNS Overwrite", "dns overwrite"),
    DNS.entry("settings.modals.dns.fields.enable", "Enable DNS", "enable DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.listen", "DNS Listen", "listen DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.enhancedMode", "Enhanced Mode", "enhancedMode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpRange", "Fake IP Range", "fakeIpRange DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpRange6", "Fake IP Range (IPv6)", "fakeIpRange6 DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpFilterMode", "Fake IP Filter Mode", "fakeIpFilterMode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.ipv6.label", "IPv6", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.preferH3.label", "Prefer H3", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.respectRules.label", "Respect Rules", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.useHosts.label", "Use Hosts", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.useSystemHosts.label", "Use System Hosts", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.directPolicy.label", "Direct Nameserver Follow Policy", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.defaultNameserver.label", "Default Nameserver", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.nameserver.label", "Nameserver", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallback.label", "Fallback", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.proxy.label", "Proxy Server Nameserver", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.directNameserver.label", "Direct Nameserver", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fakeIpFilter.label", "Fake IP Filter", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.nameserverPolicy.label", "Nameserver Policy", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.geoipFiltering.label", "GeoIP Filtering", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.geoipCode", "GeoIP Code", "geoipCode DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallbackIpCidr.label", "Fallback IP CIDR", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.fallbackDomain.label", "Fallback Domain", "label DNS 域名解析 DNS 域名解析"),
    DNS.entry("settings.modals.dns.fields.hosts.label", "Hosts", "label DNS 域名解析 DNS 域名解析"),
    DNS_RESET.entry("shared.actions.resetToDefault", "Reset to Default", "dns viewer reset DNS 域名解析"),
    CLASH.entry("settings.sections.clash.form.fields.ipv6", "IPv6", "ipv6"),
    CLASH.entry("settings.sections.clash.form.fields.unifiedDelay", "Unified Delay", "unified delay"),
    CLASH.entry("settings.sections.clash.form.fields.logLevel", "Log Level", "log level"),
    CLASH.entry("settings.sections.clash.form.fields.portConfig", "Port Config", "port config"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.socks", "Socks Port", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.http", "Http(s) Port", "clash port viewer"),
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    CLASH_PORT.entry("settings.modals.clashPort.fields.redir", "Redir Port", "clash port viewer"),
    #[cfg(target_os = "linux")]
    CLASH_PORT.entry("settings.modals.clashPort.fields.tproxy", "Tproxy Port", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.fields.mixed", "Mixed Port", "clash port viewer"),
    CLASH_PORT.entry("settings.modals.clashPort.actions.random", "Random Port", "port random"),
    CLASH.entry("settings.sections.clash.form.fields.external", "External", "external"),
    CONTROLLER.entry("settings.sections.externalController.fields.enable", "Enable External Controller", "enable"),
    CONTROLLER.entry("settings.sections.externalController.fields.address", "External Controller", "address"),
    CONTROLLER.entry("settings.sections.externalController.fields.secret", "Core Secret", "secret"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.fields.allowPrivateNetwork", "Allow private network access", "allow private network"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.fields.allowedOrigins", "Allowed Origins", "allowed origins"),
    EXTERNAL_CONTROLLER_CORS.entry("settings.sections.externalCors.actions.add", "Add", "add"),
    CLASH.entry("settings.sections.clash.form.fields.webUI", "Web UI", "web ui"),
    WEB_UI.entry("settings.modals.webUI.title", "Web UI", "web ui viewer"),
    WEB_UI_ACTIONS.entry("shared.actions.new", "New", "web ui new"),
    WEB_UI_ACTIONS.entry("shared.actions.edit", "Edit", "web ui edit"),
    WEB_UI_ACTIONS.entry("shared.actions.delete", "Delete", "web ui delete"),
    WEB_UI_ACTIONS.entry("settings.modals.webUI.actions.openUrl", "Open URL", "web ui open"),
    CLASH.entry("settings.sections.clash.form.fields.clashCore", "Clash Core", "clash core"),
    CLASH_CORE.entry("shared.actions.upgrade", "Upgrade", "core upgrade"),
    CLASH_CORE.entry("shared.actions.restart", "Restart", "core restart"),
    CORE_VARIANTS.entry("settings.sections.clash.form.fields.clashCore", "Clash Core", "core variants"),
    #[cfg(target_os = "windows")]
    CLASH.entry("settings.sections.clash.form.fields.openUwpTool", "Open UWP tool", "open uwp tool"),
    CLASH.entry("settings.sections.clash.form.fields.updateGeoData", "Update GeoData", "update geo data"),
    CLASH.entry("settings.sections.clash.form.fields.tunnels.title", "Tunnel Management", "title"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.existing", "Existing Tunnels", "existing"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.default", "Follow Current Configuration", "default"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.protocols", "Protocol", "protocols"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.localAddr", "Local Listen Address", "local addr"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.localPort", "Local Listen Port", "local port"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.targetAddr", "Target Address", "target addr"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.targetPort", "Target Port", "target port"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.proxyGroup", "Proxy Group", "proxy group"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.proxyNode", "Proxy Node", "proxy node"),
    TUNNELS.entry("settings.sections.clash.form.fields.tunnels.actions.add", "Add", "add"),
    BASIC.entry("settings.components.verge.basic.fields.language", "Language", "language"),
    BASIC.entry(COLOR_SCHEME, "Color Scheme", "theme mode setting palette dark light system 主题 外观 配色"),
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    BASIC.entry("settings.components.verge.basic.fields.trayClickEvent", "Tray Click Event", "tray click event"),
    BASIC.entry("settings.components.verge.basic.fields.copyEnvType", "Copy Env Type", "copy env type"),
    BASIC.entry("settings.components.verge.basic.fields.startPage", "Start Page", "start page"),
    BASIC.entry("settings.components.verge.basic.fields.logoAction", "Logo Click", "logo icon click action phoenix 图标 点击"),
    BASIC.entry("settings.components.verge.basic.fields.startupScript", "Startup Script", "startup script"),
    THEME.entry("settings.components.verge.theme.actions.create", "New Theme", "create custom color scheme palette 主题 外观 自定义"),
    THEME.entry("settings.components.verge.theme.fields.background", "Background", "custom color scheme 主题 外观"),
    THEME.entry("settings.components.verge.theme.fields.surface", "Surface", "custom color scheme background 主题 外观"),
    THEME.entry("settings.components.verge.theme.groups.overrides", "Color Overrides", "theme colors"),
    THEME.entry("settings.components.verge.theme.fields.fontFamily", "Font Family", "fontFamily theme 主题 外观"),
    THEME.entry("settings.components.verge.theme.fields.primaryColor", "Primary Color", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.secondaryColor", "Secondary Color", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.primaryText", "Primary Text", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.secondaryText", "Secondary Text", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.infoColor", "Info Color", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.warningColor", "Warning Color", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.errorColor", "Error Color", "theme viewer"),
    THEME.entry("settings.components.verge.theme.fields.successColor", "Success Color", "theme viewer"),
    BASIC.entry("settings.components.verge.basic.fields.layoutSetting", "Layout Setting", "layout setting"),
    LAYOUT.entry("settings.components.verge.basic.actions.browse", "Browse", "browse layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.trafficGraph", "Traffic Graph", "trafficGraph layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.memoryUsage", "Core Usage", "memoryUsage layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.proxyGroupIcon", "Proxy Group Icon", "proxyGroupIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.pauseRenderTrafficStatsOnBlur", "Pause rendering traffic statistics when blurred", "pauseRenderTrafficStatsOnBlur layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.toastPosition", "Toast Position", "toastPosition layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.hoverNavigator", "Hover Jump Navigator", "hoverNavigator layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.hoverNavigatorDelay", "Hover Jump Navigator Delay", "hoverNavigatorDelay layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.navIcon", "Nav Icon", "navIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.collapseNavBar", "Collapse Navigation Bar", "collapseNavBar layout 布局 托盘"),
    #[cfg(target_os = "macos")]
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.trayIcon", "Tray Icon", "trayIcon layout 布局 托盘"),
    #[cfg(target_os = "macos")]
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.enableTraySpeed", "Enable Tray Speed", "enableTraySpeed layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.proxyGroupsDisplayMode", "Proxy Groups Display Mode", "proxyGroupsDisplayMode layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.showOutboundModesInline", "Show Outbound Modes Inline", "showOutboundModesInline layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.commonTrayIcon", "Common Tray Icon", "commonTrayIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.systemProxyTrayIcon", "System Proxy Tray Icon", "systemProxyTrayIcon layout 布局 托盘"),
    LAYOUT_FIELDS.entry("settings.components.verge.layout.fields.tunTrayIcon", "Tun Tray Icon", "tunTrayIcon layout 布局 托盘"),
    BASIC.entry("settings.components.verge.basic.fields.misc", "Miscellaneous", "misc"),
    MISC.entry("settings.modals.misc.fields.appLogLevel", "App Log Level", "app log level misc 杂项"),
    MISC.entry("settings.modals.misc.fields.appLogMaxSize", "App Log Max Size", "app log max size misc 杂项"),
    MISC.entry("settings.modals.misc.fields.appLogMaxCount", "App Log Max Count", "app log max count misc 杂项"),
    MISC.entry("settings.modals.misc.fields.trafficHistory", "Record traffic history", "connections usage sites apps bandwidth privacy"),
    MISC.entry("settings.modals.misc.fields.autoCloseConnections", "Auto Close Connections", "auto close connections misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoSwitchSelectorGroup", "Auto Switch Select Group", "auto switch select group misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoCheckUpdate", "Auto Check Update", "auto check update misc 杂项"),
    MISC.entry("settings.modals.misc.fields.enableBuiltinEnhanced", "Enable Builtin Enhanced", "enable builtin enhanced misc 杂项"),
    MISC.entry("settings.modals.misc.fields.proxyLayoutColumns", "Proxy Layout Columns", "proxy layout columns misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoLogClean", "Auto Log Clean", "auto log clean misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoDelayDetection", "Auto Delay Detection", "auto delay detection misc 杂项"),
    MISC.entry("settings.modals.misc.fields.autoDelayDetectionInterval", "Auto Delay Detection Interval", "auto delay detection interval misc 杂项"),
    MISC.entry("settings.modals.misc.fields.defaultLatencyTest", "Default Latency Test", "default latency test misc 杂项"),
    MISC.entry("settings.modals.misc.fields.defaultLatencyTimeout", "Default Latency Timeout", "default latency timeout misc 杂项"),
    MISC.entry("settings.modals.misc.fields.latencyConcurrency", "Nodes Tested at Once", "latency delay concurrency parallel speed misc 杂项"),
    MISC.entry("settings.modals.misc.fields.enableSpeedTest", "Show Speed Test on Nodes", "speed test bandwidth download 测速 misc 杂项"),
    MISC.entry("settings.modals.misc.fields.speedTestUrl", "Speed Test File", "speed test bandwidth url 测速 misc 杂项"),
    BASIC.entry("settings.components.verge.basic.fields.hotkeySetting", "Hotkey Setting", "hotkey setting"),
    HOTKEY.entry("settings.modals.hotkey.toggles.notification", "Notify When a Hotkey Is Used", "hotkey notification toast silent 通知"),
    HOTKEY.entry("settings.modals.hotkey.functions.openOrCloseDashboard", "Open/Close Dashboard", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.rule", "Rule Mode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.global", "Global Mode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.direct", "Direct Mode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.toggleSystemProxy", "Enable/Disable System Proxy", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.toggleTunMode", "Enable/Disable Tun Mode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.entryLightweightMode", "Entry Lightweight Mode", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.functions.reactivateProfiles", "Reactivate Profiles", "hotkey viewer"),
    HOTKEY.entry("settings.modals.hotkey.toggles.enableGlobal", "Enable Global Hotkey", "settings.modals.hotkey.toggles.enableGlobal"),
    ADVANCED.entry("settings.components.verge.advanced.fields.backupSetting", "Backup Setting", "backup setting"),
    ADVANCED.entry(VERGE_IMPORT, "Import from Clash Verge", "import clash verge rev migrate migration profiles settings 导入 迁移"),
    BACKUP.entry("settings.modals.backup.actions.backup", "Backup", "backup backup 备份"),
    BACKUP_HISTORY.entry("settings.modals.backup.actions.viewHistory", "View history", "view history backup 备份"),
    BACKUP.entry("settings.modals.backup.actions.importBackup", "Import Backup", "import backup backup 备份"),
    BACKUP_WEBDAV.entry("settings.modals.backup.fields.webdavUrl", "WebDAV Server URL", "webdavUrl WebDAV 云备份"),
    BACKUP_WEBDAV.entry("settings.modals.backup.fields.username", "Username", "username WebDAV 云备份"),
    BACKUP.entry("settings.modals.backup.auto.scheduleLabel", "Enable scheduled backup", "scheduleLabel backup 备份"),
    BACKUP.entry("settings.modals.backup.auto.intervalLabel", "Backup frequency", "intervalLabel backup 备份"),
    BACKUP.entry("settings.modals.backup.auto.changeLabel", "Backup on critical changes", "changeLabel backup 备份"),
    BACKUP_HISTORY.entry("settings.modals.backup.folder.title", "Backup folder", "backup folder directory path 备份 文件夹 目录"),
    BACKUP_HISTORY.entry("settings.modals.backup.history.title", "Backup history", "备份 历史 恢复 删除 restore delete history"),
    BACKUP_WEBDAV.entry("shared.labels.password", "Password", "webdav password"),
    BACKUP_WEBDAV.entry("settings.modals.backup.webdav.acceptInvalidCerts", "Allow invalid certificates", "webdav certificate self-signed tls https 证书 自签名"),
    BACKUP_WEBDAV.entry("shared.actions.save", "Save", "webdav save"),
    BACKUP_WEBDAV.entry("settings.modals.backup.actions.backup", "Backup", "webdav backup"),
    BACKUP_WEBDAV.entry("shared.actions.refresh", "Refresh", "webdav refresh"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.deleteBackup", "Delete Backup", "backup history delete"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.restoreBackup", "Restore Backup", "backup history restore"),
    BACKUP_ACTIONS.entry("settings.modals.backup.actions.exportBackup", "Export Backup", "backup history export"),
    ADVANCED.entry("settings.components.verge.advanced.fields.runtimeConfig", "Runtime Config", "runtime config"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openConfDir", "Open Conf Dir", "open conf dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openCoreDir", "Open Core Dir", "open core dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.openLogsDir", "Open Logs Dir", "open logs dir"),
    ADVANCED.entry("settings.components.verge.advanced.fields.checkUpdates", "Check for Updates", "check updates"),
    Group { panel: Some(Panel::Core(Core::Graphics)), ..ADVANCED }.entry("settings.components.verge.advanced.fields.graphics", "Graphics & display", "graphics gpu display renderer driver vulkan direct3d metal dev tools"),
    ADVANCED.entry("settings.components.verge.advanced.fields.liteModeSettings", "LightWeight Mode Settings", "lite mode settings"),
    LITE_MODE.entry("settings.modals.liteMode.actions.enterNow", "Enter LightWeight Mode Now", "enter now"),
    LITE_MODE.entry("settings.modals.liteMode.toggles.autoEnter", "Auto Enter LightWeight Mode", "auto enter"),
    LITE_MODE.entry("settings.modals.liteMode.fields.delay", "Auto Enter LightWeight Mode Delay", "delay"),
    ADVANCED.entry("settings.components.verge.advanced.fields.exit", "Exit", "exit"),
    ADVANCED.entry("settings.components.verge.advanced.fields.exportDiagnostics", "Export Diagnostic Info", "export diagnostics"),
    ADVANCED.entry("settings.components.verge.advanced.fields.vergeVersion", "Phoenix Version", "verge version"),
    Group { panel: Some(Panel::Network(Network::Sniffer)), ..CLASH }.entry("settings.modals.sniffer.title", "Sniffer", "sniff HTTP TLS QUIC"),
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
            assert_eq!(found, Some(tr(expected, "")), "{query}");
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
