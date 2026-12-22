use std::collections::BTreeMap;

use clash_verge_mihomo::models::BaseConfig;
use clash_verge_proxy_view::ProxyViewV1;
use serde_yaml_ng::{Mapping, Value};

use crate::cmd::{AutoProxy, SystemProxy};
use crate::config::{ClashInfo, DEFAULT_PAC, IVerge, mihomo_yaml};
use crate::core::listener::{ListenerTransport, ProxyPortSettings, ToggleableProxyPort};
use network_interface::NetworkInterface;

use super::validation::{
    DEFAULT_DNS_HIJACK, DEFAULT_GUARD_DURATION, DEFAULT_HTTP_PORT, DEFAULT_MIXED_PORT, DEFAULT_PROXY_HOST,
    DEFAULT_REDIR_PORT, DEFAULT_SOCKS_PORT, DEFAULT_TPROXY_PORT, DEFAULT_TUN_MTU, DEFAULT_TUN_STACK,
    default_tun_device, format_proxy_host_for_save, normalize_bypass, normalize_controller_address, split_comma_list,
    split_delimited_list,
};

const PAC_ENDPOINT: &str = "%proxy_host%:%mixed-port%";

/// The served default names loopback; the editor starts from the configured proxy host.
pub(super) fn default_pac() -> String {
    DEFAULT_PAC.replace("127.0.0.1:%mixed-port%", PAC_ENDPOINT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TunnelNetwork {
    Tcp,
    Udp,
    TcpUdp,
}

impl TunnelNetwork {
    pub(super) fn to_transports(self) -> Vec<ListenerTransport> {
        match self {
            Self::Tcp => vec![ListenerTransport::Tcp],
            Self::Udp => vec![ListenerTransport::Udp],
            Self::TcpUdp => vec![ListenerTransport::Tcp, ListenerTransport::Udp],
        }
    }

    pub(super) fn to_yaml_names(self) -> Vec<String> {
        match self {
            Self::Tcp => vec!["tcp".to_owned()],
            Self::Udp => vec!["udp".to_owned()],
            Self::TcpUdp => vec!["tcp".to_owned(), "udp".to_owned()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TunDraft {
    pub(super) stack: String,
    pub(super) dns_mode: String,
    pub(super) device: String,
    pub(super) auto_route: bool,
    pub(super) auto_redirect: bool,
    pub(super) strict_route: bool,
    pub(super) auto_detect_interface: bool,
    pub(super) dns_hijack: String,
    pub(super) mtu: String,
    pub(super) route_exclude_address: String,
}

impl Default for TunDraft {
    fn default() -> Self {
        Self {
            stack: DEFAULT_TUN_STACK.to_owned(),
            dns_mode: String::new(),
            device: default_tun_device().to_owned(),
            auto_route: true,
            auto_redirect: false,
            strict_route: false,
            auto_detect_interface: true,
            dns_hijack: DEFAULT_DNS_HIJACK.to_owned(),
            mtu: DEFAULT_TUN_MTU.to_string(),
            route_exclude_address: String::new(),
        }
    }
}

impl TunDraft {
    pub(super) fn from_mapping(config: &Mapping) -> Self {
        let Some(tun) = config.get("tun").and_then(Value::as_mapping) else {
            return Self::default();
        };
        let auto_route = map_bool(tun, "auto-route", true);
        let raw_auto_redirect = map_bool(tun, "auto-redirect", false);
        let auto_redirect = if cfg!(target_os = "linux") {
            auto_route && raw_auto_redirect
        } else {
            false
        };
        let dns_hijack = tun.get("dns-hijack").and_then(Value::as_sequence).map_or_else(
            || DEFAULT_DNS_HIJACK.to_owned(),
            |seq| seq.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
        );
        let route_exclude_address = tun
            .get("route-exclude-address")
            .and_then(Value::as_sequence)
            .map_or_else(String::new, |seq| {
                seq.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
            });
        let mtu = map_u64(tun, "mtu").map_or_else(|| DEFAULT_TUN_MTU.to_string(), |v| v.to_string());
        Self {
            stack: map_string(tun, "stack").unwrap_or_else(|| DEFAULT_TUN_STACK.to_owned()),
            dns_mode: map_string(tun, "dns-mode").unwrap_or_default(),
            device: map_string(tun, "device").unwrap_or_else(|| default_tun_device().to_owned()),
            auto_route,
            auto_redirect,
            strict_route: map_bool(tun, "strict-route", false),
            auto_detect_interface: map_bool(tun, "auto-detect-interface", true),
            dns_hijack,
            mtu,
            route_exclude_address,
        }
    }

    pub(super) fn to_mapping(&self, mtu: u32) -> Mapping {
        let mut tun = Mapping::new();
        let device = if self.device.trim().is_empty() {
            default_tun_device().to_owned()
        } else {
            self.device.trim().to_owned()
        };
        let hijack_items = split_comma_list(&self.dns_hijack);
        let route_exclude_items = split_delimited_list(&self.route_exclude_address);

        tun.insert("stack".into(), self.stack.clone().into());
        tun.insert("device".into(), device.into());
        tun.insert("auto-route".into(), self.auto_route.into());
        tun.insert("route-exclude-address".into(), route_exclude_items.into());
        #[cfg(target_os = "linux")]
        tun.insert("auto-redirect".into(), (self.auto_route && self.auto_redirect).into());
        tun.insert("auto-detect-interface".into(), self.auto_detect_interface.into());
        tun.insert("dns-hijack".into(), hijack_items.into());
        tun.insert("dns-mode".into(), self.dns_mode.clone().into());
        tun.insert("strict-route".into(), self.strict_route.into());
        tun.insert("mtu".into(), mtu.into());
        tun
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SysproxyDraft {
    pub(super) proxy_host: String,
    pub(super) use_pac: bool,
    pub(super) enable_guard: bool,
    pub(super) guard_duration: String,
    pub(super) use_default_bypass: bool,
    pub(super) enable_bypass_check: bool,
    pub(super) bypass: String,
    pub(super) pac_content: String,
}

impl Default for SysproxyDraft {
    fn default() -> Self {
        Self {
            proxy_host: DEFAULT_PROXY_HOST.to_owned(),
            use_pac: false,
            enable_guard: false,
            guard_duration: DEFAULT_GUARD_DURATION.to_string(),
            use_default_bypass: true,
            enable_bypass_check: true,
            bypass: String::new(),
            pac_content: default_pac(),
        }
    }
}

impl SysproxyDraft {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        let host = verge
            .proxy_host
            .as_deref()
            .filter(|host| !host.is_empty())
            .unwrap_or(DEFAULT_PROXY_HOST);
        Self {
            proxy_host: host.to_owned(),
            use_pac: verge.proxy_auto_config.unwrap_or(false),
            enable_guard: verge.enable_proxy_guard.unwrap_or(false),
            guard_duration: verge.proxy_guard_duration.unwrap_or(DEFAULT_GUARD_DURATION).to_string(),
            use_default_bypass: verge.use_default_bypass.unwrap_or(true),
            enable_bypass_check: verge.enable_bypass_check.unwrap_or(true),
            bypass: verge.system_proxy_bypass.as_deref().unwrap_or_default().to_owned(),
            // Saving resolves the host, so restore the placeholder or a later host change
            // would leave PAC clients on the old address.
            pac_content: verge
                .pac_file_content
                .as_deref()
                .filter(|text| !text.trim().is_empty() && *text != DEFAULT_PAC)
                .map_or_else(default_pac, |text| {
                    text.replace(&format!("{host}:%mixed-port%"), PAC_ENDPOINT)
                }),
        }
    }

    pub(super) fn build_verge_patch(&self, baseline: &IVerge, duration: u64) -> Option<IVerge> {
        let changed = |next, base: Option<bool>| (Some(next) != base).then_some(next);
        let formatted_host = format_proxy_host_for_save(&self.proxy_host);
        let raw_pac = if self.pac_content.trim().is_empty() {
            default_pac()
        } else {
            self.pac_content.clone()
        };
        // Embedded server substitutes `%mixed-port%` dynamically at serve time,
        // while `%proxy_host%` must be resolved before saving.
        let resolved_pac = raw_pac.replace("%proxy_host%", &formatted_host);
        let patch = IVerge {
            enable_proxy_guard: changed(self.enable_guard, baseline.enable_proxy_guard),
            enable_bypass_check: changed(self.enable_bypass_check, baseline.enable_bypass_check),
            proxy_guard_duration: (Some(duration) != baseline.proxy_guard_duration).then_some(duration),
            system_proxy_bypass: (baseline.system_proxy_bypass.as_deref().unwrap_or_default() != self.bypass)
                .then(|| normalize_bypass(&self.bypass).into()),
            proxy_auto_config: changed(self.use_pac, baseline.proxy_auto_config),
            use_default_bypass: changed(self.use_default_bypass, baseline.use_default_bypass),
            pac_file_content: (baseline.pac_file_content.as_deref() != Some(resolved_pac.as_str()))
                .then(|| resolved_pac.into()),
            proxy_host: (baseline.proxy_host.as_deref() != Some(formatted_host.as_str()))
                .then(|| formatted_host.into()),
            ..IVerge::default()
        };
        let any = patch.enable_proxy_guard.is_some()
            || patch.enable_bypass_check.is_some()
            || patch.proxy_guard_duration.is_some()
            || patch.system_proxy_bypass.is_some()
            || patch.proxy_auto_config.is_some()
            || patch.use_default_bypass.is_some()
            || patch.pac_file_content.is_some()
            || patch.proxy_host.is_some();
        any.then_some(patch)
    }
}

pub(super) fn compute_sysproxy_indicator(
    verge: &IVerge,
    sys_proxy: Option<&SystemProxy>,
    auto_proxy: Option<&AutoProxy>,
    embedded_port: Option<u16>,
    displayed_mixed_port: u16,
) -> bool {
    let host = verge
        .proxy_host
        .as_deref()
        .filter(|h| !h.is_empty())
        .unwrap_or(DEFAULT_PROXY_HOST);
    if verge.proxy_auto_config.unwrap_or(false) {
        let Some(auto) = auto_proxy else {
            return false;
        };
        let Some(port) = embedded_port else {
            return false;
        };
        auto.enable && auto.url == crate::utils::server::pac_url(port)
    } else {
        let Some(sys) = sys_proxy else {
            return false;
        };
        sys.enable && sys.server == format!("{host}:{displayed_mixed_port}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PortsDraft {
    pub(super) mixed: String,
    pub(super) socks_enabled: bool,
    pub(super) socks: String,
    pub(super) http_enabled: bool,
    pub(super) http: String,
    pub(super) redir_enabled: bool,
    pub(super) redir: String,
    pub(super) tproxy_enabled: bool,
    pub(super) tproxy: String,
}

impl Default for PortsDraft {
    fn default() -> Self {
        Self {
            mixed: DEFAULT_MIXED_PORT.to_string(),
            socks_enabled: false,
            socks: DEFAULT_SOCKS_PORT.to_string(),
            http_enabled: false,
            http: DEFAULT_HTTP_PORT.to_string(),
            redir_enabled: false,
            redir: DEFAULT_REDIR_PORT.to_string(),
            tproxy_enabled: false,
            tproxy: DEFAULT_TPROXY_PORT.to_string(),
        }
    }
}

impl PortsDraft {
    pub(super) fn from_configs(verge: &IVerge, clash_info: &ClashInfo) -> Self {
        let mixed = verge.verge_mixed_port.unwrap_or(clash_info.mixed_port);
        #[cfg(not(target_os = "windows"))]
        let (redir_enabled, redir) = (
            verge.verge_redir_enabled.unwrap_or(false),
            verge.verge_redir_port.unwrap_or(DEFAULT_REDIR_PORT),
        );
        #[cfg(target_os = "windows")]
        let (redir_enabled, redir) = (false, DEFAULT_REDIR_PORT);

        #[cfg(target_os = "linux")]
        let (tproxy_enabled, tproxy) = (
            verge.verge_tproxy_enabled.unwrap_or(false),
            verge.verge_tproxy_port.unwrap_or(DEFAULT_TPROXY_PORT),
        );
        #[cfg(not(target_os = "linux"))]
        let (tproxy_enabled, tproxy) = (false, DEFAULT_TPROXY_PORT);

        Self {
            mixed: mixed.to_string(),
            socks_enabled: verge.verge_socks_enabled.unwrap_or(false),
            socks: verge.verge_socks_port.unwrap_or(DEFAULT_SOCKS_PORT).to_string(),
            http_enabled: verge.verge_http_enabled.unwrap_or(false),
            http: verge.verge_port.unwrap_or(DEFAULT_HTTP_PORT).to_string(),
            redir_enabled,
            redir: redir.to_string(),
            tproxy_enabled,
            tproxy: tproxy.to_string(),
        }
    }

    pub(super) const fn to_settings(
        mixed: u16,
        socks: (bool, u16),
        http: (bool, u16),
        redir: (bool, u16),
        tproxy: (bool, u16),
    ) -> ProxyPortSettings {
        ProxyPortSettings {
            mixed_port: mixed,
            socks: ToggleableProxyPort {
                enabled: socks.0,
                port: socks.1,
            },
            http: ToggleableProxyPort {
                enabled: http.0,
                port: http.1,
            },
            redir: ToggleableProxyPort {
                enabled: redir.0,
                port: redir.1,
            },
            tproxy: ToggleableProxyPort {
                enabled: tproxy.0,
                port: tproxy.1,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PortProbeStatus {
    Available,
    /// Bound by the running core; saving releases it first.
    HeldByCore,
    Conflict {
        port: u16,
        transport: ListenerTransport,
    },
    Invalid(String),
    Indeterminate(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DnsConfirmationPending {
    pub(super) profile_uid: String,
    pub(super) source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DnsFormValues {
    pub(super) enable: bool,
    pub(super) listen: String,
    pub(super) enhanced_mode: String,
    pub(super) fake_ip_range: String,
    pub(super) fake_ip_range6: String,
    pub(super) fake_ip_filter_mode: String,
    pub(super) prefer_h3: bool,
    pub(super) respect_rules: bool,
    pub(super) use_hosts: bool,
    pub(super) use_system_hosts: bool,
    pub(super) ipv6: bool,
    pub(super) fake_ip_filter: String,
    pub(super) default_nameserver: String,
    pub(super) nameserver: String,
    pub(super) fallback: String,
    pub(super) proxy_server_nameserver: String,
    pub(super) direct_nameserver: String,
    pub(super) direct_nameserver_follow_policy: bool,
    pub(super) fallback_geoip: bool,
    pub(super) fallback_geoip_code: String,
    pub(super) fallback_ipcidr: String,
    pub(super) fallback_domain: String,
    pub(super) nameserver_policy: String,
    pub(super) hosts: String,
}

impl Default for DnsFormValues {
    fn default() -> Self {
        Self {
            enable: true,
            listen: ":53".to_owned(),
            enhanced_mode: "fake-ip".to_owned(),
            fake_ip_range: "198.18.0.1/16".to_owned(),
            fake_ip_range6: "fdfe:dcba:9876::1/64".to_owned(),
            fake_ip_filter_mode: "blacklist".to_owned(),
            prefer_h3: false,
            respect_rules: false,
            use_hosts: false,
            use_system_hosts: false,
            ipv6: true,
            fake_ip_filter: [
                "*.lan",
                "*.local",
                "*.arpa",
                "time.*.com",
                "ntp.*.com",
                "+.market.xiaomi.com",
                "localhost.ptlogin2.qq.com",
                "*.msftncsi.com",
                "www.msftconnecttest.com",
            ]
            .join(", "),
            default_nameserver: ["system", "223.6.6.6", "8.8.8.8", "2400:3200::1", "2001:4860:4860::8888"].join(", "),
            nameserver: [
                "8.8.8.8",
                "https://doh.pub/dns-query",
                "https://dns.alidns.com/dns-query",
            ]
            .join(", "),
            fallback: String::new(),
            proxy_server_nameserver: String::new(),
            direct_nameserver: String::new(),
            direct_nameserver_follow_policy: false,
            fallback_geoip: true,
            fallback_geoip_code: "CN".to_owned(),
            fallback_ipcidr: "240.0.0.0/4, 0.0.0.0/32".to_owned(),
            fallback_domain: "+.google.com, +.facebook.com, +.youtube.com".to_owned(),
            nameserver_policy: String::new(),
            hosts: String::new(),
        }
    }
}

pub(super) fn default_dns_config_mapping() -> Mapping {
    let values = DnsFormValues::default();
    let mut root = Mapping::new();
    root.insert("dns".into(), build_dns_section_mapping(&values).into());
    root.insert("hosts".into(), Mapping::new().into());
    root
}

pub(super) fn default_dns_yaml() -> String {
    serialize_mapping_yaml(&default_dns_config_mapping())
}

pub(super) fn serialize_mapping_yaml(mapping: &Mapping) -> String {
    mihomo_yaml::serialize_for_export(mapping)
        .or_else(|_| serde_yaml_ng::to_string(mapping))
        .unwrap_or_default()
}

pub(super) fn is_legacy_dns_config(config: &Mapping) -> bool {
    !config.contains_key("dns")
        && config
            .keys()
            .any(|key| key.as_str().is_some_and(|name| name != "hosts"))
}

pub(super) fn dns_form_from_mapping(config: &Mapping) -> DnsFormValues {
    let defaults = DnsFormValues::default();
    let legacy = is_legacy_dns_config(config);
    let dns = if legacy {
        Some(config)
    } else {
        config.get("dns").and_then(Value::as_mapping)
    };
    let hosts = config.get("hosts").and_then(Value::as_mapping);
    let Some(dns) = dns else {
        let mut form = defaults;
        if let Some(hosts) = hosts {
            form.hosts = format_hosts(hosts);
        }
        return form;
    };

    let enhanced_mode = map_string(dns, "enhanced-mode")
        .filter(|m| matches!(m.as_str(), "fake-ip" | "redir-host"))
        .unwrap_or(defaults.enhanced_mode);
    let fake_ip_filter_mode = map_string(dns, "fake-ip-filter-mode")
        .filter(|m| matches!(m.as_str(), "blacklist" | "whitelist"))
        .unwrap_or(defaults.fake_ip_filter_mode);
    let filter = dns.get("fallback-filter").and_then(Value::as_mapping);

    DnsFormValues {
        enable: map_bool(dns, "enable", defaults.enable),
        listen: map_string(dns, "listen").unwrap_or(defaults.listen),
        enhanced_mode,
        fake_ip_range: map_string(dns, "fake-ip-range").unwrap_or(defaults.fake_ip_range),
        fake_ip_range6: map_string(dns, "fake-ip-range6").unwrap_or(defaults.fake_ip_range6),
        fake_ip_filter_mode,
        prefer_h3: map_bool(dns, "prefer-h3", defaults.prefer_h3),
        respect_rules: map_bool(dns, "respect-rules", defaults.respect_rules),
        use_hosts: map_bool(dns, "use-hosts", defaults.use_hosts),
        use_system_hosts: map_bool(dns, "use-system-hosts", defaults.use_system_hosts),
        ipv6: map_bool(dns, "ipv6", defaults.ipv6),
        fake_ip_filter: map_string_seq(dns, "fake-ip-filter").unwrap_or(defaults.fake_ip_filter),
        default_nameserver: map_string_seq(dns, "default-nameserver").unwrap_or(defaults.default_nameserver),
        nameserver: map_string_seq(dns, "nameserver").unwrap_or(defaults.nameserver),
        fallback: map_string_seq(dns, "fallback").unwrap_or(defaults.fallback),
        proxy_server_nameserver: map_string_seq(dns, "proxy-server-nameserver")
            .unwrap_or(defaults.proxy_server_nameserver),
        direct_nameserver: map_string_seq(dns, "direct-nameserver").unwrap_or(defaults.direct_nameserver),
        direct_nameserver_follow_policy: map_bool(
            dns,
            "direct-nameserver-follow-policy",
            defaults.direct_nameserver_follow_policy,
        ),
        fallback_geoip: filter.map_or(defaults.fallback_geoip, |m| {
            map_bool(m, "geoip", defaults.fallback_geoip)
        }),
        fallback_geoip_code: filter
            .and_then(|m| map_string(m, "geoip-code"))
            .unwrap_or(defaults.fallback_geoip_code),
        fallback_ipcidr: filter
            .and_then(|m| map_string_seq(m, "ipcidr"))
            .unwrap_or(defaults.fallback_ipcidr),
        fallback_domain: filter
            .and_then(|m| map_string_seq(m, "domain"))
            .unwrap_or(defaults.fallback_domain),
        nameserver_policy: dns
            .get("nameserver-policy")
            .and_then(Value::as_mapping)
            .map_or_else(String::new, format_nameserver_policy),
        hosts: hosts.map_or_else(String::new, format_hosts),
    }
}

pub(super) fn build_dns_section_mapping(values: &DnsFormValues) -> Mapping {
    let mut dns = Mapping::new();
    dns.insert("enable".into(), values.enable.into());
    dns.insert("listen".into(), values.listen.as_str().into());
    dns.insert("enhanced-mode".into(), values.enhanced_mode.as_str().into());
    dns.insert("fake-ip-range".into(), values.fake_ip_range.as_str().into());
    dns.insert("fake-ip-range6".into(), values.fake_ip_range6.as_str().into());
    dns.insert("fake-ip-filter-mode".into(), values.fake_ip_filter_mode.as_str().into());
    dns.insert("prefer-h3".into(), values.prefer_h3.into());
    dns.insert("respect-rules".into(), values.respect_rules.into());
    dns.insert("use-hosts".into(), values.use_hosts.into());
    dns.insert("use-system-hosts".into(), values.use_system_hosts.into());
    dns.insert("ipv6".into(), values.ipv6.into());
    dns.insert("fake-ip-filter".into(), split_comma_list(&values.fake_ip_filter).into());
    dns.insert(
        "default-nameserver".into(),
        split_comma_list(&values.default_nameserver).into(),
    );
    dns.insert("nameserver".into(), split_comma_list(&values.nameserver).into());
    dns.insert(
        "nameserver-policy".into(),
        parse_nameserver_policy(&values.nameserver_policy).into(),
    );
    dns.insert(
        "direct-nameserver-follow-policy".into(),
        values.direct_nameserver_follow_policy.into(),
    );
    dns.insert("fallback-filter".into(), build_fallback_filter_mapping(values).into());
    dns.insert("fallback".into(), split_comma_list(&values.fallback).into());
    dns.insert(
        "proxy-server-nameserver".into(),
        split_comma_list(&values.proxy_server_nameserver).into(),
    );
    dns.insert(
        "direct-nameserver".into(),
        split_comma_list(&values.direct_nameserver).into(),
    );
    dns
}

fn build_fallback_filter_mapping(values: &DnsFormValues) -> Mapping {
    let mut filter = Mapping::new();
    filter.insert("geoip".into(), values.fallback_geoip.into());
    filter.insert("geoip-code".into(), values.fallback_geoip_code.as_str().into());
    filter.insert("ipcidr".into(), split_comma_list(&values.fallback_ipcidr).into());
    filter.insert("domain".into(), split_comma_list(&values.fallback_domain).into());
    filter
}

/// Preserves untouched YAML keys and legacy vs `dns:` root layout, matching `dns-viewer.tsx`.
pub(super) fn build_visual_dns_config(
    baseline_config: &Mapping,
    baseline_values: &DnsFormValues,
    current_values: &DnsFormValues,
) -> Mapping {
    let mut before_dns = build_dns_section_mapping(baseline_values);
    let mut after_dns = build_dns_section_mapping(current_values);
    let before_filter = before_dns
        .remove("fallback-filter")
        .and_then(|v| v.as_mapping().cloned())
        .unwrap_or_default();
    let after_filter = after_dns
        .remove("fallback-filter")
        .and_then(|v| v.as_mapping().cloned())
        .unwrap_or_default();

    let mut changes = diff_mappings(&before_dns, &after_dns);
    let filter_changes = diff_mappings(&before_filter, &after_filter);
    let legacy = is_legacy_dns_config(baseline_config);
    let original_dns = if legacy {
        baseline_config.clone()
    } else {
        baseline_config
            .get("dns")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default()
    };

    if !filter_changes.is_empty() {
        let mut merged_filter = original_dns
            .get("fallback-filter")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default();
        for (key, value) in filter_changes {
            merged_filter.insert(key, value);
        }
        changes.insert("fallback-filter".into(), merged_filter.into());
    }

    let mut next = baseline_config.clone();
    if !changes.is_empty() {
        if legacy {
            for (key, value) in changes {
                next.insert(key, value);
            }
        } else {
            let mut merged_dns = original_dns;
            for (key, value) in changes {
                merged_dns.insert(key, value);
            }
            next.insert("dns".into(), merged_dns.into());
        }
    }

    let before_hosts = parse_hosts(&baseline_values.hosts);
    let after_hosts = parse_hosts(&current_values.hosts);
    if before_hosts != after_hosts {
        next.insert("hosts".into(), after_hosts.into());
    }

    next
}

fn diff_mappings(before: &Mapping, after: &Mapping) -> Mapping {
    let mut diff = Mapping::new();
    for (key, value) in after {
        if before.get(key) != Some(value) {
            diff.insert(key.clone(), value.clone());
        }
    }
    diff
}

/// `key=value` entries separated by commas or lines, plus the first malformed one. Keys may
/// hold commas themselves, as in `geosite:private,cn=https://doh.pub/dns-query`.
fn parse_assignments(raw: &str) -> (Vec<(&str, &str)>, Option<&str>) {
    let mut entries = Vec::new();
    let mut malformed = None;
    let blank = |c: char| c == ',' || c.is_whitespace();
    for line in raw.lines() {
        let mut rest = line.trim_matches(blank);
        while !rest.is_empty() {
            let (key, tail) = rest.split_once('=').unwrap_or((rest, ""));
            let (value, next) = tail.split_once(',').unwrap_or((tail, ""));
            let (key, value) = (key.trim(), value.trim());
            if key.is_empty() || value.trim_matches([';', ' ']).is_empty() {
                let entry = &rest[..rest.len() - next.len()];
                malformed = malformed.or_else(|| Some(entry.trim_end_matches(blank)));
            } else {
                entries.push((key, value));
            }
            rest = next.trim_start_matches(blank);
        }
    }
    (entries, malformed)
}

/// The first policy or hosts entry that saving would drop.
pub(super) fn malformed_assignment(raw: &str) -> Option<&str> {
    parse_assignments(raw).1
}

pub(super) fn parse_nameserver_policy(raw: &str) -> Mapping {
    let mut map = Mapping::new();
    for (domain, servers) in parse_assignments(raw).0 {
        let server_list: Vec<String> = servers
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !server_list.is_empty() {
            map.insert(domain.into(), server_list.into());
        }
    }
    map
}

pub(super) fn format_nameserver_policy(policy: &Mapping) -> String {
    let mut parts = Vec::new();
    for (key, value) in policy {
        let Some(domain) = key.as_str() else {
            continue;
        };
        let formatted = match value {
            Value::Sequence(seq) => seq
                .iter()
                .filter_map(value_to_inline_string)
                .collect::<Vec<_>>()
                .join(";"),
            other => value_to_inline_string(other).unwrap_or_default(),
        };
        if !formatted.is_empty() {
            parts.push(format!("{domain}={formatted}"));
        }
    }
    parts.join(", ")
}

pub(super) fn parse_hosts(raw: &str) -> Mapping {
    let mut map = Mapping::new();
    for (domain, value) in parse_assignments(raw).0 {
        if value.contains(';') {
            let list: Vec<String> = value
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if !list.is_empty() {
                map.insert(domain.into(), list.into());
            }
        } else {
            map.insert(domain.into(), value.into());
        }
    }
    map
}

pub(super) fn format_hosts(hosts: &Mapping) -> String {
    let mut parts = Vec::new();
    for (key, value) in hosts {
        let Some(domain) = key.as_str() else {
            continue;
        };
        let formatted = match value {
            Value::Sequence(seq) => seq
                .iter()
                .filter_map(value_to_inline_string)
                .collect::<Vec<_>>()
                .join(";"),
            other => value_to_inline_string(other).unwrap_or_default(),
        };
        if !formatted.is_empty() {
            parts.push(format!("{domain}={formatted}"));
        }
    }
    parts.join(", ")
}

pub(super) fn parse_dns_yaml(content: &str) -> Result<Mapping, String> {
    let value: Value = serde_yaml_ng::from_str(content).map_err(|err| err.to_string())?;
    match value {
        Value::Mapping(mapping) => Ok(mapping),
        _ => Err("YAML root must be a mapping".to_owned()),
    }
}

pub(super) fn clean_validation_error(raw: &str) -> String {
    if !raw.contains("level=error") && !raw.contains("level=fatal") {
        return raw.to_owned();
    }
    let extracted: Vec<String> = raw
        .lines()
        .filter(|line| line.contains("level=error") || line.contains("level=fatal") || line.contains("failed"))
        .map(|line| {
            if let Some(rest) = line.split("msg=\"").nth(1)
                && let Some(end) = rest.find('"')
            {
                return rest[..end].to_owned();
            }
            line.trim().to_owned()
        })
        .collect();
    if extracted.is_empty() {
        raw.to_owned()
    } else {
        extracted.join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SnifferDraft {
    pub(super) enable: bool,
    pub(super) force_dns_mapping: bool,
    pub(super) parse_pure_ip: bool,
    pub(super) override_destination: bool,
    pub(super) http_ports: String,
    pub(super) http_override_destination: bool,
    pub(super) tls_ports: String,
    pub(super) quic_ports: String,
    pub(super) force_domain: String,
    pub(super) skip_domain: String,
    pub(super) raw_baseline: Mapping,
}

impl Default for SnifferDraft {
    fn default() -> Self {
        Self {
            enable: false,
            force_dns_mapping: true,
            parse_pure_ip: true,
            override_destination: false,
            http_ports: "80, 8080-8880".to_owned(),
            http_override_destination: true,
            tls_ports: "443, 8443".to_owned(),
            quic_ports: "443, 8443".to_owned(),
            force_domain: String::new(),
            skip_domain: String::new(),
            raw_baseline: Mapping::new(),
        }
    }
}

impl SnifferDraft {
    pub(super) fn from_config(runtime: &Mapping, live: Option<&BaseConfig>) -> Self {
        let defaults = Self::default();
        let Some(sniffer) = runtime.get("sniffer").and_then(Value::as_mapping) else {
            return Self {
                enable: live.is_some_and(|cfg| cfg.sniffing),
                ..defaults
            };
        };
        let sniff = sniffer.get("sniff").and_then(Value::as_mapping);
        let http = sniff.and_then(|m| get_case_insensitive_map(m, "HTTP"));
        let tls = sniff.and_then(|m| get_case_insensitive_map(m, "TLS"));
        let quic = sniff.and_then(|m| get_case_insensitive_map(m, "QUIC"));

        Self {
            enable: map_bool(sniffer, "enable", live.is_some_and(|cfg| cfg.sniffing)),
            force_dns_mapping: map_bool(sniffer, "force-dns-mapping", defaults.force_dns_mapping),
            parse_pure_ip: map_bool(sniffer, "parse-pure-ip", defaults.parse_pure_ip),
            override_destination: map_bool(sniffer, "override-destination", defaults.override_destination),
            http_ports: http
                .and_then(|m| map_ports_seq(m, "ports"))
                .unwrap_or(defaults.http_ports),
            http_override_destination: http.map_or(defaults.http_override_destination, |m| {
                map_bool(m, "override-destination", defaults.http_override_destination)
            }),
            tls_ports: tls
                .and_then(|m| map_ports_seq(m, "ports"))
                .unwrap_or(defaults.tls_ports),
            quic_ports: quic
                .and_then(|m| map_ports_seq(m, "ports"))
                .unwrap_or(defaults.quic_ports),
            force_domain: map_string_seq(sniffer, "force-domain").unwrap_or_default(),
            skip_domain: map_string_seq(sniffer, "skip-domain").unwrap_or_default(),
            raw_baseline: sniffer.clone(),
        }
    }

    pub(super) fn to_mapping(&self) -> Mapping {
        let mut sniffer = self.raw_baseline.clone();
        sniffer.insert("enable".into(), self.enable.into());
        sniffer.insert("force-dns-mapping".into(), self.force_dns_mapping.into());
        sniffer.insert("parse-pure-ip".into(), self.parse_pure_ip.into());
        sniffer.insert("override-destination".into(), self.override_destination.into());

        let mut sniff = sniffer
            .get("sniff")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default();

        let mut http = get_case_insensitive_map(&sniff, "HTTP").cloned().unwrap_or_default();
        http.insert("ports".into(), parse_sniffer_ports(&self.http_ports));
        http.insert("override-destination".into(), self.http_override_destination.into());
        remove_case_insensitive(&mut sniff, "HTTP");
        sniff.insert("HTTP".into(), http.into());

        let mut tls = get_case_insensitive_map(&sniff, "TLS").cloned().unwrap_or_default();
        tls.insert("ports".into(), parse_sniffer_ports(&self.tls_ports));
        remove_case_insensitive(&mut sniff, "TLS");
        sniff.insert("TLS".into(), tls.into());

        let mut quic = get_case_insensitive_map(&sniff, "QUIC").cloned().unwrap_or_default();
        quic.insert("ports".into(), parse_sniffer_ports(&self.quic_ports));
        remove_case_insensitive(&mut sniff, "QUIC");
        sniff.insert("QUIC".into(), quic.into());

        sniffer.insert("sniff".into(), sniff.into());

        let force_domains = split_comma_list(&self.force_domain);
        if force_domains.is_empty() {
            sniffer.remove("force-domain");
        } else {
            sniffer.insert("force-domain".into(), force_domains.into());
        }

        let skip_domains = split_comma_list(&self.skip_domain);
        if skip_domains.is_empty() {
            sniffer.remove("skip-domain");
        } else {
            sniffer.insert("skip-domain".into(), skip_domains.into());
        }

        sniffer
    }
}

fn parse_sniffer_ports(raw: &str) -> Value {
    let items: Vec<Value> = split_comma_list(raw)
        .into_iter()
        .map(|token| {
            if let Ok(port) = token.parse::<u16>() {
                Value::from(port)
            } else {
                Value::from(token)
            }
        })
        .collect();
    Value::Sequence(items)
}

pub(super) fn normalize_log_level(level: &str) -> &'static str {
    match level.trim().to_ascii_lowercase().as_str() {
        "debug" => "debug",
        "warn" | "warning" => "warning",
        "error" => "error",
        "silent" => "silent",
        _ => "info",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ControllerDraft {
    pub(super) enabled: bool,
    pub(super) address: String,
    pub(super) secret: String,
}

impl Default for ControllerDraft {
    fn default() -> Self {
        Self {
            enabled: false,
            address: crate::constants::network::DEFAULT_EXTERNAL_CONTROLLER.to_owned(),
            secret: String::new(),
        }
    }
}

impl ControllerDraft {
    /// The client info names a dialable address, so `0.0.0.0` would read back as loopback.
    pub(super) fn from_configs(verge: &IVerge, clash: &Mapping, clash_info: &ClashInfo) -> Self {
        Self {
            enabled: verge.enable_external_controller.unwrap_or(false),
            address: map_string(clash, "external-controller")
                .and_then(|address| normalize_controller_address(&address))
                .unwrap_or_else(|| clash_info.server.clone()),
            secret: clash_info.secret.clone().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CorsDraft {
    pub(super) allow_private_network: bool,
    pub(super) allow_origins: Vec<String>,
}

impl Default for CorsDraft {
    fn default() -> Self {
        Self {
            allow_private_network: true,
            allow_origins: vec![
                "https://yacd.metacubex.one".to_owned(),
                "https://metacubex.github.io".to_owned(),
                "https://board.zash.run.place".to_owned(),
            ],
        }
    }
}

impl CorsDraft {
    pub(super) fn from_mapping(config: &Mapping) -> Self {
        let Some(cors) = config.get("external-controller-cors").and_then(Value::as_mapping) else {
            return Self::default();
        };
        let allow_private_network = map_bool(cors, "allow-private-network", true);
        let allow_origins = cors
            .get("allow-origins")
            .and_then(Value::as_sequence)
            .map_or_else(Vec::new, |seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|origin| !origin.is_empty())
                    .map(str::to_owned)
                    .collect()
            });
        Self {
            allow_private_network,
            allow_origins,
        }
    }

    pub(super) fn to_mapping(&self) -> Mapping {
        let mut unique = Vec::new();
        for origin in &self.allow_origins {
            let trimmed = origin.trim();
            if !trimmed.is_empty() && !unique.iter().any(|existing| existing == trimmed) {
                unique.push(trimmed.to_owned());
            }
        }
        let mut cors = Mapping::new();
        cors.insert("allow-private-network".into(), self.allow_private_network.into());
        cors.insert("allow-origins".into(), unique.into());
        cors
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TunnelEntry {
    pub(super) network: Vec<String>,
    pub(super) address: String,
    pub(super) target: String,
    pub(super) proxy: Option<String>,
}

impl TunnelEntry {
    pub(super) fn list_from_mapping(config: &Mapping) -> Vec<Self> {
        let Some(seq) = config.get("tunnels").and_then(Value::as_sequence) else {
            return Vec::new();
        };
        seq.iter()
            .filter_map(|item| {
                let map = item.as_mapping()?;
                let address = map_string(map, "address")?;
                let target = map_string(map, "target")?;
                let network = map
                    .get("network")
                    .and_then(Value::as_sequence)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .filter(|items| !items.is_empty())
                    .unwrap_or_else(|| vec!["tcp".to_owned(), "udp".to_owned()]);
                let proxy = map_string(map, "proxy").filter(|name| !name.is_empty());
                Some(Self {
                    network,
                    address,
                    target,
                    proxy,
                })
            })
            .collect()
    }

    pub(super) fn list_to_yaml(entries: &[Self]) -> Value {
        Value::Sequence(
            entries
                .iter()
                .map(|entry| {
                    let mut map = Mapping::new();
                    map.insert("network".into(), entry.network.clone().into());
                    map.insert("address".into(), entry.address.clone().into());
                    map.insert("target".into(), entry.target.clone().into());
                    if let Some(proxy) = &entry.proxy {
                        map.insert("proxy".into(), proxy.clone().into());
                    }
                    Value::Mapping(map)
                })
                .collect(),
        )
    }
}

pub(super) fn build_host_options(interfaces: &[NetworkInterface], hostname: &str) -> Vec<String> {
    let mut options = vec!["127.0.0.1".to_owned(), "localhost".to_owned()];
    let hostname = hostname.trim();
    if !hostname.is_empty() && hostname != "localhost" && hostname != "127.0.0.1" {
        let local_name = if hostname.ends_with(".local") {
            hostname.to_owned()
        } else {
            format!("{hostname}.local")
        };
        push_unique(&mut options, local_name);
    }
    for iface in interfaces {
        for addr in &iface.addr {
            push_unique(&mut options, addr.ip().to_string());
        }
    }
    options
}

fn push_unique(list: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty() && !list.iter().any(|existing| existing == &candidate) {
        list.push(candidate);
    }
}

pub(super) fn resolve_displayed_mixed_port(
    live: Option<&BaseConfig>,
    runtime: &Mapping,
    verge: &IVerge,
    clash_info: &ClashInfo,
    desired: u16,
) -> u16 {
    if let Some(port) = live.map(|cfg| cfg.mixed_port).filter(|&p| p > 0) {
        return port;
    }
    if let Some(port) = map_u64(runtime, "mixed-port")
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)
    {
        return port;
    }
    if desired > 0 {
        return desired;
    }
    verge
        .verge_mixed_port
        .filter(|&p| p > 0)
        .unwrap_or(clash_info.mixed_port)
}

pub(super) fn resolve_tunnel_group_members(proxy_view: &ProxyViewV1, group_name: &str) -> Vec<(String, bool)> {
    let Some(group) = proxy_view.groups.iter().find(|g| g.name.as_str() == group_name) else {
        return Vec::new();
    };
    let mut seen = BTreeMap::<String, usize>::new();
    let mut members = Vec::new();
    for member in &group.members {
        let (name, interactable) = match member {
            clash_verge_proxy_view::ProxyMemberRef::Group { name } => (name.as_str(), true),
            clash_verge_proxy_view::ProxyMemberRef::Node { name, .. } => (name.as_str(), true),
            clash_verge_proxy_view::ProxyMemberRef::Unresolved { name, .. } => (name.as_str(), false),
        };
        if super::validation::is_chain_node_name(name) {
            continue;
        }
        let count = seen.entry(name.to_owned()).or_insert(0);
        *count += 1;
        if *count == 1 {
            members.push((name.to_owned(), interactable));
        }
    }
    members
}

fn map_bool(map: &Mapping, key: &str, default: bool) -> bool {
    map_bool_opt(map, key).unwrap_or(default)
}

fn map_bool_opt(map: &Mapping, key: &str) -> Option<bool> {
    map.get(key).and_then(Value::as_bool)
}

fn map_u64(map: &Mapping, key: &str) -> Option<u64> {
    map.get(key).and_then(|value| match value {
        Value::Number(num) => num.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    })
}

fn map_string(map: &Mapping, key: &str) -> Option<String> {
    map.get(key).and_then(value_to_inline_string)
}

fn map_string_seq(map: &Mapping, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_sequence).map(|seq| {
        seq.iter()
            .filter_map(value_to_inline_string)
            .collect::<Vec<_>>()
            .join(", ")
    })
}

fn map_ports_seq(map: &Mapping, key: &str) -> Option<String> {
    map_string_seq(map, key)
}

fn value_to_inline_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn get_case_insensitive_map<'a>(map: &'a Mapping, target: &str) -> Option<&'a Mapping> {
    map.iter().find_map(|(key, value)| {
        key.as_str()
            .filter(|name| name.eq_ignore_ascii_case(target))
            .and_then(|_| value.as_mapping())
    })
}

fn remove_case_insensitive(map: &mut Mapping, target: &str) {
    let matching_keys: Vec<Value> = map
        .keys()
        .filter(|key| key.as_str().is_some_and(|name| name.eq_ignore_ascii_case(target)))
        .cloned()
        .collect();
    for key in matching_keys {
        map.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_dns_diff_preserves_unknown_keys_and_legacy_layout() {
        let mut baseline = Mapping::new();
        baseline.insert("enable".into(), true.into());
        baseline.insert("custom-key".into(), "keep-me".into());
        let initial = dns_form_from_mapping(&baseline);
        let mut edited = initial.clone();
        edited.listen = "0.0.0.0:1053".to_owned();

        let next = build_visual_dns_config(&baseline, &initial, &edited);
        assert_eq!(next.get("custom-key").and_then(Value::as_str), Some("keep-me"));
        assert_eq!(next.get("listen").and_then(Value::as_str), Some("0.0.0.0:1053"));
        assert!(!next.contains_key("dns"));
    }

    #[test]
    fn nameserver_policy_and_hosts_round_trip() {
        let policy = parse_nameserver_policy(
            "+.arpa=10.0.0.1, rule-set:cn=https://doh.pub/dns-query;https://dns.alidns.com/dns-query",
        );
        let formatted = format_nameserver_policy(&policy);
        assert!(formatted.contains("+.arpa=10.0.0.1"));
        assert!(formatted.contains("rule-set:cn=https://doh.pub/dns-query;https://dns.alidns.com/dns-query"));

        let grouped = "geosite:private,cn=system;223.5.5.5\n+.a.com=https://a.test/dns?x=1, +.b.com=1.1.1.1,";
        let policy = parse_nameserver_policy(grouped);
        assert_eq!(policy.len(), 3);
        assert!(policy.contains_key("geosite:private,cn"));
        assert_eq!(parse_nameserver_policy(&format_nameserver_policy(&policy)), policy);
        assert_eq!(malformed_assignment(grouped), None);
        assert_eq!(malformed_assignment("a.com=1.1.1.1\nb.com"), Some("b.com"));
        assert_eq!(malformed_assignment("a.com=, b.com=1.1.1.1"), Some("a.com="));

        let hosts = parse_hosts("*.clash.dev=127.0.0.1, test.com=1.1.1.1;2.2.2.2");
        let hosts_text = format_hosts(&hosts);
        assert!(hosts_text.contains("*.clash.dev=127.0.0.1"));
        assert!(hosts_text.contains("test.com=1.1.1.1;2.2.2.2"));
    }

    #[test]
    fn pac_indicator_follows_the_loopback_server_even_with_a_custom_proxy_host() {
        let config = IVerge {
            proxy_host: Some("192.0.2.8".into()),
            proxy_auto_config: Some(true),
            ..IVerge::default()
        };
        let active = AutoProxy {
            enable: true,
            url: "http://127.0.0.1:4567/commands/pac".to_owned(),
        };
        assert!(compute_sysproxy_indicator(
            &config,
            None,
            Some(&active),
            Some(4567),
            7897
        ));
        assert!(!compute_sysproxy_indicator(
            &config,
            None,
            Some(&active),
            Some(4568),
            7897
        ));
    }

    #[test]
    fn saved_pac_script_follows_a_later_proxy_host_change() {
        let mut verge = IVerge {
            pac_file_content: Some(DEFAULT_PAC.into()),
            ..IVerge::default()
        };
        let mut draft = SysproxyDraft::from_verge(&verge);
        for host in ["192.168.1.2", "::1"] {
            draft.proxy_host = host.to_owned();
            let patch = draft.build_verge_patch(&verge, 30).unwrap_or_default();
            verge.patch_config(&patch);
            let script = verge.pac_file_content.clone().unwrap_or_default();
            assert!(script.contains(&format!("PROXY {}:%mixed-port%", format_proxy_host_for_save(host))));
            draft = SysproxyDraft::from_verge(&verge);
            assert_eq!(draft.pac_content, default_pac());
            assert!(draft.build_verge_patch(&verge, 30).is_none());
        }
    }

    #[test]
    fn controller_address_keeps_its_configured_listen_host() {
        let read = |address: &str| {
            let mut clash = Mapping::new();
            clash.insert("external-controller".into(), address.into());
            let info = ClashInfo {
                server: "127.0.0.1:9097".to_owned(),
                ..ClashInfo::default()
            };
            ControllerDraft::from_configs(&IVerge::default(), &clash, &info).address
        };
        assert_eq!(read("0.0.0.0:9090"), "0.0.0.0:9090");
        assert_eq!(read(":9090"), "127.0.0.1:9090");
        assert_eq!(read(""), "127.0.0.1:9097");
    }

    #[test]
    fn validation_error_cleaner_extracts_mihomo_messages() {
        let raw = "time=\"2026-01-01\" level=error msg=\"invalid nameserver\"\ntime=\"2026-01-01\" level=fatal msg=\"boot failed\"";
        assert_eq!(clean_validation_error(raw), "invalid nameserver, boot failed");
    }
}
