use phoenix_mihomo::models::BaseConfig;
use phoenix_mihomo::proxy_view::{ProxyMemberRef, ProxyViewV1};
use serde_yaml_ng::{Mapping, Value};

use crate::config::{ClashInfo, DEFAULT_PAC, IVerge, mihomo_yaml};
use crate::core::listener::ListenerTransport;
use network_interface::NetworkInterface;
use sysproxy::{Autoproxy, Sysproxy};

use super::form::follow;
use super::validation::{
    DEFAULT_DNS_HIJACK, DEFAULT_GUARD_DURATION, DEFAULT_PROXY_HOST, DEFAULT_TUN_STACK, default_tun_device,
    format_proxy_host_for_save, normalize_bypass, normalize_controller_address, parse_mtu, split_comma_list,
    split_delimited_list,
};

const PAC_ENDPOINT: &str = "%proxy_host%:%mixed-port%";

/// The served default names loopback; the editor starts from the configured proxy host.
pub(super) fn default_pac() -> String {
    DEFAULT_PAC.replace("127.0.0.1:%mixed-port%", PAC_ENDPOINT)
}

// MARK: Declared YAML

/// How a form shows and stores one YAML value.
pub(super) trait Codec {
    type Shown;
    /// `None` for a value the form cannot show, which reads as the default.
    fn read(yaml: &Value) -> Option<Self::Shown>;
    /// `None` leaves the key out.
    fn write(shown: &Self::Shown) -> Option<Value>;
}

macro_rules! codecs {
    ($($(#[$meta:meta])* $name:ident -> $shown:ty { $read:expr, $write:expr })*) => {$(
        $(#[$meta])*
        pub(super) struct $name;
        impl Codec for $name {
            type Shown = $shown;
            fn read(yaml: &Value) -> Option<$shown> { ($read)(yaml) }
            fn write(shown: &$shown) -> Option<Value> { ($write)(shown) }
        }
    )*};
}

codecs! {
    Flag -> bool { Value::as_bool, |on: &bool| Some((*on).into()) }
    Text -> String { value_to_inline_string, |text: &String| Some(text.trim().into()) }
    /// Entries separated by commas or lines.
    List -> String { joined, |text: &String| Some(split_comma_list(text).into()) }
    /// A list that is not stored while it is empty.
    OptionalList -> String { joined, |text: &String| Some(split_comma_list(text)).filter(|items| !items.is_empty()).map(Into::into) }
    /// A list that accepts semicolons too.
    Routes -> String { joined, |text: &String| Some(split_delimited_list(text).into()) }
    /// Ports are stored as numbers and ranges as text.
    Ports -> String { joined, |text: &String| {
        let ports = split_comma_list(text).into_iter();
        Some(ports.map(|token| token.parse::<u16>().map_or_else(|_| token.into(), Value::from)).collect())
    } }
    Mtu -> String {
        |yaml: &Value| value_to_inline_string(yaml).filter(|text| text.trim().parse::<u64>().is_ok()),
        |text: &String| parse_mtu(text).ok().map(Into::into)
    }
    Policy -> String {
        |yaml: &Value| yaml.as_mapping().map(format_assignments),
        |text: &String| Some(parse_nameserver_policy(text).into())
    }
    Hosts -> String {
        |yaml: &Value| yaml.as_mapping().map(format_assignments),
        |text: &String| Some(parse_hosts(text).into())
    }
}

fn joined(yaml: &Value) -> Option<String> {
    let items: Vec<_> = yaml.as_sequence()?.iter().filter_map(value_to_inline_string).collect();
    Some(items.join(", "))
}

fn at<'a>(config: &'a Mapping, path: &str) -> Option<&'a Value> {
    match path.split_once('/') {
        Some((section, rest)) => at(config.get(section)?.as_mapping()?, rest),
        None => config.get(path),
    }
}

fn put(config: &mut Mapping, path: &str, value: Option<Value>) {
    let Some((section, rest)) = path.split_once('/') else {
        match value {
            Some(value) => config.insert(path.into(), value),
            None => config.remove(path),
        };
        return;
    };
    if !config.get(section).is_some_and(Value::is_mapping) {
        config.insert(section.into(), Mapping::new().into());
    }
    if let Some(section) = config.get_mut(section).and_then(Value::as_mapping_mut) {
        put(section, rest, value);
    }
}

/// A form over a config: each member with its codec, path and default.
macro_rules! yaml_form {
    ($name:ident { $($field:ident: $codec:ident at $path:literal = $default:expr;)* }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub(super) struct $name {
            $(pub(super) $field: <$codec as Codec>::Shown),*
        }

        follow!($name { $($field),* });

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default.into()),* }
            }
        }

        impl $name {
            fn read(config: &Mapping) -> Self {
                let defaults = Self::default();
                Self {
                    $($field: at(config, $path).and_then($codec::read).unwrap_or(defaults.$field)),*
                }
            }

            fn entries(&self) -> Vec<(&'static str, Option<Value>)> {
                vec![$(($path, $codec::write(&self.$field))),*]
            }

            pub(super) fn write(&self, config: &mut Mapping) {
                for (path, value) in self.entries() {
                    put(config, path, value);
                }
            }
        }
    };
}

yaml_form!(TunDraft {
    stack: Text at "tun/stack" = DEFAULT_TUN_STACK;
    device: Text at "tun/device" = default_tun_device();
    auto_route: Flag at "tun/auto-route" = true;
    route_exclude_address: Routes at "tun/route-exclude-address" = "";
    auto_redirect: Flag at "tun/auto-redirect" = false;
    auto_detect_interface: Flag at "tun/auto-detect-interface" = true;
    dns_hijack: List at "tun/dns-hijack" = DEFAULT_DNS_HIJACK;
    dns_mode: Text at "tun/dns-mode" = "";
    strict_route: Flag at "tun/strict-route" = false;
    mtu: Mtu at "tun/mtu" = "1500";
});

impl TunDraft {
    pub(super) fn from_mapping(config: &Mapping) -> Self {
        let mut draft = Self::read(config);
        draft.stack.make_ascii_lowercase();
        draft.auto_redirect &= cfg!(target_os = "linux") && draft.auto_route;
        draft
    }

    /// The config patch that stores the draft.
    pub(super) fn to_patch(&self) -> Mapping {
        let mut draft = self.clone();
        if draft.device.trim().is_empty() {
            default_tun_device().clone_into(&mut draft.device);
        }
        draft.auto_redirect &= draft.auto_route;
        let mut patch = Mapping::new();
        draft.write(&mut patch);
        if !cfg!(target_os = "linux") {
            put(&mut patch, "tun/auto-redirect", None);
        }
        patch
    }
}

// MARK: System proxy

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

follow!(SysproxyDraft {
    proxy_host,
    use_pac,
    enable_guard,
    guard_duration,
    use_default_bypass,
    enable_bypass_check,
    bypass,
    pac_content,
});

impl Default for SysproxyDraft {
    fn default() -> Self {
        Self::from_verge(&IVerge::default())
    }
}

impl SysproxyDraft {
    pub(super) fn from_verge(verge: &IVerge) -> Self {
        let host = proxy_host(verge);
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
        [
            patch.enable_proxy_guard.is_some(),
            patch.enable_bypass_check.is_some(),
            patch.proxy_guard_duration.is_some(),
            patch.system_proxy_bypass.is_some(),
            patch.proxy_auto_config.is_some(),
            patch.use_default_bypass.is_some(),
            patch.pac_file_content.is_some(),
            patch.proxy_host.is_some(),
        ]
        .contains(&true)
        .then_some(patch)
    }
}

pub(super) fn proxy_server(proxy: &Sysproxy) -> String {
    format!("{}:{}", proxy.host, proxy.port)
}

/// Whether the system uses this app as its proxy.
pub(super) fn compute_sysproxy_indicator(
    verge: &IVerge,
    sys_proxy: Option<&Sysproxy>,
    auto_proxy: Option<&Autoproxy>,
    embedded_port: Option<u16>,
    displayed_mixed_port: u16,
) -> bool {
    if verge.proxy_auto_config.unwrap_or(false) {
        auto_proxy
            .zip(embedded_port)
            .is_some_and(|(auto, port)| auto.enable && crate::utils::server::is_pac_url(&auto.url, port))
    } else {
        let expected = format!("{}:{displayed_mixed_port}", proxy_host(verge));
        sys_proxy.is_some_and(|proxy| proxy.enable && proxy_server(proxy) == expected)
    }
}

pub(super) fn proxy_host(verge: &IVerge) -> &str {
    verge
        .proxy_host
        .as_deref()
        .filter(|host| !host.is_empty())
        .unwrap_or(DEFAULT_PROXY_HOST)
}

// MARK: DNS

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DnsConfirmationPending {
    pub(super) profile_uid: String,
    pub(super) source: String,
}

pub(super) const ENHANCED_MODES: &[(&str, &str)] = &[("fake-ip", "fake-ip"), ("redir-host", "redir-host")];
pub(super) const FILTER_MODES: &[(&str, &str)] = &[("blacklist", "blacklist"), ("whitelist", "whitelist")];

yaml_form!(DnsFormValues {
    enable: Flag at "dns/enable" = true;
    listen: Text at "dns/listen" = ":53";
    enhanced_mode: Text at "dns/enhanced-mode" = "fake-ip";
    fake_ip_range: Text at "dns/fake-ip-range" = "198.18.0.1/16";
    fake_ip_range6: Text at "dns/fake-ip-range6" = "fdfe:dcba:9876::1/64";
    fake_ip_filter_mode: Text at "dns/fake-ip-filter-mode" = "blacklist";
    prefer_h3: Flag at "dns/prefer-h3" = false;
    respect_rules: Flag at "dns/respect-rules" = false;
    use_hosts: Flag at "dns/use-hosts" = false;
    use_system_hosts: Flag at "dns/use-system-hosts" = false;
    ipv6: Flag at "dns/ipv6" = true;
    fake_ip_filter: List at "dns/fake-ip-filter" = "*.lan, *.local, *.arpa, time.*.com, ntp.*.com, \
        +.market.xiaomi.com, localhost.ptlogin2.qq.com, *.msftncsi.com, www.msftconnecttest.com";
    default_nameserver: List at "dns/default-nameserver" =
        "system, 223.6.6.6, 8.8.8.8, 2400:3200::1, 2001:4860:4860::8888";
    nameserver: List at "dns/nameserver" = "8.8.8.8, https://doh.pub/dns-query, https://dns.alidns.com/dns-query";
    nameserver_policy: Policy at "dns/nameserver-policy" = "";
    direct_nameserver_follow_policy: Flag at "dns/direct-nameserver-follow-policy" = false;
    fallback_geoip: Flag at "dns/fallback-filter/geoip" = true;
    fallback_geoip_code: Text at "dns/fallback-filter/geoip-code" = "CN";
    fallback_ipcidr: List at "dns/fallback-filter/ipcidr" = "240.0.0.0/4, 0.0.0.0/32";
    fallback_domain: List at "dns/fallback-filter/domain" = "+.google.com, +.facebook.com, +.youtube.com";
    fallback: List at "dns/fallback" = "";
    proxy_server_nameserver: List at "dns/proxy-server-nameserver" = "";
    direct_nameserver: List at "dns/direct-nameserver" = "";
    hosts: Hosts at "hosts" = "";
});

pub(super) fn default_dns_config_mapping() -> Mapping {
    let mut config = Mapping::new();
    DnsFormValues::default().write(&mut config);
    config
}

pub(super) fn serialize_mapping_yaml(mapping: &Mapping) -> String {
    mihomo_yaml::serialize_for_export(mapping)
        .or_else(|_| serde_yaml_ng::to_string(mapping))
        .unwrap_or_default()
}

/// Older files hold the `dns` keys at the root, next to `hosts`.
fn is_legacy_dns_config(config: &Mapping) -> bool {
    !config.contains_key("dns")
        && config
            .keys()
            .any(|key| key.as_str().is_some_and(|name| name != "hosts"))
}

/// The config in the current layout.
fn nested_dns_config(config: &Mapping) -> Mapping {
    let mut dns = config.clone();
    if !is_legacy_dns_config(config) {
        return dns;
    }
    let hosts = dns.remove("hosts");
    let mut nested = Mapping::new();
    nested.insert("dns".into(), dns.into());
    nested.extend(hosts.map(|hosts| ("hosts".into(), hosts)));
    nested
}

pub(super) fn dns_form_from_mapping(config: &Mapping) -> DnsFormValues {
    let mut form = DnsFormValues::read(&nested_dns_config(config));
    for (mode, known) in [
        (&mut form.enhanced_mode, ENHANCED_MODES),
        (&mut form.fake_ip_filter_mode, FILTER_MODES),
    ] {
        if known.iter().all(|(value, _)| mode != value) {
            known[0].0.clone_into(mode);
        }
    }
    form
}

/// Writes only what was edited, so untouched YAML keys and the legacy layout stay as they are.
pub(super) fn build_visual_dns_config(baseline: &Mapping, before: &DnsFormValues, after: &DnsFormValues) -> Mapping {
    let mut next = nested_dns_config(baseline);
    for ((path, before), (_, after)) in before.entries().into_iter().zip(after.entries()) {
        if before != after {
            put(&mut next, path, after);
        }
    }
    if is_legacy_dns_config(baseline)
        && let Some(Value::Mapping(mut dns)) = next.remove("dns")
    {
        dns.extend(next);
        return dns;
    }
    next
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

fn split_servers(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|server| !server.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn parse_nameserver_policy(raw: &str) -> Mapping {
    let entries = parse_assignments(raw).0.into_iter();
    entries
        .map(|(domain, servers)| (domain.into(), split_servers(servers).into()))
        .collect()
}

pub(super) fn parse_hosts(raw: &str) -> Mapping {
    let entries = parse_assignments(raw).0.into_iter();
    entries
        .map(|(domain, value)| {
            let value = if value.contains(';') {
                split_servers(value).into()
            } else {
                value.into()
            };
            (domain.into(), value)
        })
        .collect()
}

/// The text both parsers read back.
pub(super) fn format_assignments(entries: &Mapping) -> String {
    let entries = entries.iter().filter_map(|(key, value)| {
        let value = match value {
            Value::Sequence(items) => {
                let items: Vec<_> = items.iter().filter_map(value_to_inline_string).collect();
                items.join(";")
            }
            other => value_to_inline_string(other).unwrap_or_default(),
        };
        (!value.is_empty()).then_some(format!("{}={value}", key.as_str()?))
    });
    entries.collect::<Vec<_>>().join(", ")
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

// MARK: Mihomo options

yaml_form!(SnifferDraft {
    enable: Flag at "sniffer/enable" = false;
    force_dns_mapping: Flag at "sniffer/force-dns-mapping" = true;
    parse_pure_ip: Flag at "sniffer/parse-pure-ip" = true;
    override_destination: Flag at "sniffer/override-destination" = false;
    http_ports: Ports at "sniffer/sniff/HTTP/ports" = "80, 8080-8880";
    http_override_destination: Flag at "sniffer/sniff/HTTP/override-destination" = true;
    tls_ports: Ports at "sniffer/sniff/TLS/ports" = "443, 8443";
    quic_ports: Ports at "sniffer/sniff/QUIC/ports" = "443, 8443";
    force_domain: OptionalList at "sniffer/force-domain" = "";
    skip_domain: OptionalList at "sniffer/skip-domain" = "";
});

/// The `sniffer` section on its own, with protocol names in the case the form uses.
fn sniffer_section(config: &Mapping) -> Mapping {
    let mut section = Mapping::new();
    let Some(sniffer) = config.get("sniffer").filter(|sniffer| sniffer.is_mapping()) else {
        return section;
    };
    section.insert("sniffer".into(), sniffer.clone());
    if let Some(sniff) = at(config, "sniffer/sniff").and_then(Value::as_mapping) {
        let protocols: Mapping = sniff
            .iter()
            .map(|(name, options)| {
                let name = name
                    .as_str()
                    .map_or_else(|| name.clone(), |name| name.to_ascii_uppercase().into());
                (name, options.clone())
            })
            .collect();
        put(&mut section, "sniffer/sniff", Some(protocols.into()));
    }
    section
}

impl SnifferDraft {
    pub(super) fn from_config(config: &Mapping, live: Option<&BaseConfig>) -> Self {
        let mut draft = Self::read(&sniffer_section(config));
        if at(config, "sniffer/enable").and_then(Value::as_bool).is_none() {
            draft.enable = live.is_some_and(|live| live.sniffing);
        }
        draft
    }

    /// The config patch that stores the draft and keeps the keys of `config` the form does not edit.
    pub(super) fn to_patch(&self, config: &Mapping) -> Mapping {
        let mut patch = sniffer_section(config);
        self.write(&mut patch);
        patch
    }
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

follow!(ControllerDraft {
    enabled,
    address,
    secret
});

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
            address: clash
                .get("external-controller")
                .and_then(value_to_inline_string)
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

follow!(CorsDraft {
    allow_private_network,
    allow_origins
});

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
        let origins = cors.get("allow-origins").and_then(Value::as_sequence);
        Self {
            allow_private_network: cors
                .get("allow-private-network")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            allow_origins: origins
                .into_iter()
                .flatten()
                .filter_map(|origin| Some(origin.as_str()?.trim().to_owned()))
                .filter(|origin| !origin.is_empty())
                .collect(),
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

// MARK: Tunnels

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TunnelNetwork {
    Tcp,
    Udp,
    TcpUdp,
}

impl TunnelNetwork {
    pub(super) const fn transports(self) -> &'static [ListenerTransport] {
        match self {
            Self::Tcp => &[ListenerTransport::Tcp],
            Self::Udp => &[ListenerTransport::Udp],
            Self::TcpUdp => &[ListenerTransport::Tcp, ListenerTransport::Udp],
        }
    }

    pub(super) fn yaml_names(self) -> Vec<String> {
        let names = self.transports().iter().map(|transport| match transport {
            ListenerTransport::Tcp => "tcp",
            ListenerTransport::Udp => "udp",
        });
        names.map(str::to_owned).collect()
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
        let entries = config.get("tunnels").and_then(Value::as_sequence).into_iter().flatten();
        entries
            .filter_map(|entry| {
                let text = |key: &str| entry.get(key).and_then(value_to_inline_string);
                let network: Vec<_> = entry
                    .get("network")
                    .and_then(Value::as_sequence)
                    .into_iter()
                    .flatten()
                    .filter_map(|name| name.as_str().map(str::to_owned))
                    .collect();
                Some(Self {
                    network: if network.is_empty() {
                        TunnelNetwork::TcpUdp.yaml_names()
                    } else {
                        network
                    },
                    address: text("address")?,
                    target: text("target")?,
                    proxy: text("proxy").filter(|name| !name.is_empty()),
                })
            })
            .collect()
    }

    pub(super) fn list_to_yaml(entries: &[Self]) -> Value {
        let entries = entries.iter().map(|entry| {
            let mut map = Mapping::new();
            map.insert("network".into(), entry.network.clone().into());
            map.insert("address".into(), entry.address.clone().into());
            map.insert("target".into(), entry.target.clone().into());
            map.extend(entry.proxy.clone().map(|proxy| ("proxy".into(), proxy.into())));
            Value::Mapping(map)
        });
        Value::Sequence(entries.collect())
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
    if let Some(port) = runtime
        .get("mixed-port")
        .and_then(|port| value_to_inline_string(port)?.trim().parse().ok())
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

/// Members of a proxy group by name, with whether a tunnel can use them.
pub(super) fn resolve_tunnel_group_members(proxy_view: &ProxyViewV1, group_name: &str) -> Vec<(String, bool)> {
    let mut members: Vec<(String, bool)> = Vec::new();
    let group = proxy_view.groups.iter().find(|group| group.name.as_str() == group_name);
    for member in group.into_iter().flat_map(|group| &group.members) {
        let (name, usable) = match member {
            ProxyMemberRef::Group { name } => (name.as_str(), true),
            ProxyMemberRef::Node { name, .. } => (name.as_str(), true),
            ProxyMemberRef::Unresolved { name, .. } => (name.as_str(), false),
        };
        if !super::validation::is_chain_node_name(name) && members.iter().all(|(known, _)| known != name) {
            members.push((name.to_owned(), usable));
        }
    }
    members
}

fn value_to_inline_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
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
        let formatted = format_assignments(&policy);
        assert!(formatted.contains("+.arpa=10.0.0.1"));
        assert!(formatted.contains("rule-set:cn=https://doh.pub/dns-query;https://dns.alidns.com/dns-query"));

        let grouped = "geosite:private,cn=system;223.5.5.5\n+.a.com=https://a.test/dns?x=1, +.b.com=1.1.1.1,";
        let policy = parse_nameserver_policy(grouped);
        assert_eq!(policy.len(), 3);
        assert!(policy.contains_key("geosite:private,cn"));
        assert_eq!(parse_nameserver_policy(&format_assignments(&policy)), policy);
        assert_eq!(malformed_assignment(grouped), None);
        assert_eq!(malformed_assignment("a.com=1.1.1.1\nb.com"), Some("b.com"));
        assert_eq!(malformed_assignment("a.com=, b.com=1.1.1.1"), Some("a.com="));

        let hosts = parse_hosts("*.clash.dev=127.0.0.1, test.com=1.1.1.1;2.2.2.2");
        let hosts_text = format_assignments(&hosts);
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
        let active = Autoproxy {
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

    #[test]
    fn dns_edits_keep_unknown_keys_beside_the_changed_ones() {
        let config = parse_dns_yaml(
            "log-level: info\ndns:\n  nameserver: [1.1.1.1]\n  cache-algorithm: arc\n  fallback-filter:\n    geosite: [gfw]\n",
        )
        .unwrap_or_default();
        let before = dns_form_from_mapping(&config);
        assert_eq!(before.nameserver, "1.1.1.1");
        assert_eq!(build_visual_dns_config(&config, &before, &before), config);

        let mut after = before.clone();
        after.fallback_geoip = false;
        after.hosts = "a.test=127.0.0.1".to_owned();
        let next = build_visual_dns_config(&config, &before, &after);
        assert_eq!(at(&next, "dns/cache-algorithm").and_then(Value::as_str), Some("arc"));
        assert_eq!(at(&next, "log-level").and_then(Value::as_str), Some("info"));
        assert!(at(&next, "dns/fallback-filter/geosite").is_some_and(Value::is_sequence));
        assert_eq!(at(&next, "dns/fallback-filter/geoip"), Some(&false.into()));
        assert_eq!(at(&next, "hosts/a.test").and_then(Value::as_str), Some("127.0.0.1"));
        // Defaults the file does not name are not written into it.
        assert_eq!(at(&next, "dns/listen"), None);
    }

    #[test]
    fn declared_forms_read_back_what_they_store() {
        let dns = default_dns_config_mapping();
        assert_eq!(dns_form_from_mapping(&dns), DnsFormValues::default());

        let tun = TunDraft {
            stack: "gvisor".to_owned(),
            mtu: " 9000 ".to_owned(),
            device: String::new(),
            route_exclude_address: "10.0.0.0/8; fd00::/8".to_owned(),
            ..TunDraft::default()
        };
        let patch = tun.to_patch();
        assert_eq!(at(&patch, "tun/mtu"), Some(&9000.into()));
        assert_eq!(at(&patch, "tun/auto-redirect").is_some(), cfg!(target_os = "linux"));
        let stored = TunDraft::from_mapping(&patch);
        assert_eq!(
            (stored.device.as_str(), stored.mtu.as_str()),
            (default_tun_device(), "9000")
        );
        assert_eq!(stored.route_exclude_address, "10.0.0.0/8, fd00::/8");
        assert_eq!(TunDraft::from_mapping(&stored.to_patch()), stored);
    }

    #[test]
    fn sniffer_edits_keep_unknown_keys_and_lowercase_protocols() {
        let config = parse_dns_yaml(
            "sniffer:\n  enable: true\n  force-domain: [a.test]\n  skip-src-address: [10.0.0.0/8]\n  sniff:\n    http: {ports: [80, 81-90], custom: 1}\n",
        )
        .unwrap_or_default();
        let mut draft = SnifferDraft::from_config(&config, None);
        assert_eq!((draft.enable, draft.http_ports.as_str()), (true, "80, 81-90"));
        draft.force_domain.clear();
        draft.tls_ports = "443".to_owned();
        let patch = draft.to_patch(&config);
        assert_eq!(at(&patch, "sniffer/sniff/HTTP/custom"), Some(&1.into()));
        assert_eq!(at(&patch, "sniffer/sniff/http"), None);
        assert_eq!(at(&patch, "sniffer/sniff/TLS/ports"), Some(&vec![443].into()));
        assert!(at(&patch, "sniffer/skip-src-address").is_some());
        assert_eq!(at(&patch, "sniffer/force-domain"), None);
        assert_eq!(SnifferDraft::from_config(&patch, None), draft);
    }
}
