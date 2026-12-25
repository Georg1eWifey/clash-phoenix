// Adapted from clash-verge-rev/tauri-plugin-mihomo @ 43648f00f599762d7db96179d6737046cbf293b4 (GPL-3.0-only).

use std::{collections::HashMap, fmt::Display, sync::Arc};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::stream::WsWriteKind;

macro_rules! string_enum {
    (
        $(#[$enum_meta:meta])*
        pub enum $name:ident {
            $first_variant:ident => $first_value:literal,
            $($variant:ident => $value:literal,)*
        }
    ) => {
        $(#[$enum_meta])*
        pub enum $name {
            $first_variant,
            $($variant,)*
            Unknown(String),
        }

        impl $name {
            pub const fn as_str(&self) -> &str {
                match self {
                    Self::$first_variant => $first_value,
                    $(Self::$variant => $value,)*
                    Self::Unknown(value) => value.as_str(),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                struct Name;
                impl serde::de::Visitor<'_> for Name {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        formatter.write_str("a Mihomo enum name")
                    }

                    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<$name, E> {
                        Ok(match value {
                            $first_value => $name::$first_variant,
                            $($value => $name::$variant,)*
                            other => $name::Unknown(other.to_owned()),
                        })
                    }
                }
                deserializer.deserialize_str(Name)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$first_variant
            }
        }
    };
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "kebab-case"))]
pub struct BaseConfig {
    pub port: u16,
    pub socks_port: u16,
    pub redir_port: u16,
    pub tproxy_port: u16,
    pub mixed_port: u16,
    pub tun: TunConfig,
    pub tuic_server: TuicServer,
    pub ss_config: String,
    pub vmess_config: String,
    pub authentication: Option<Vec<String>>,
    pub skip_auth_prefixes: Option<Vec<String>>,
    pub lan_allowed_ips: Option<Vec<String>>,
    pub lan_disallowed_ips: Option<Vec<String>>,
    pub allow_lan: bool,
    pub bind_address: String,
    pub inbound_tfo: bool,
    pub inbound_mptcp: bool,
    pub mode: ClashMode,
    pub unified_delay: bool,
    pub log_level: LogLevel,
    pub ipv6: bool,
    pub interface_name: String,
    pub routing_mark: isize,
    pub geox_url: GeoXUrl,
    pub geo_auto_update: bool,
    pub geo_update_interval: isize,
    pub geodata_mode: bool,
    pub geodata_loader: String,
    pub geosite_matcher: String,
    pub tcp_concurrent: bool,
    pub find_process_mode: FindProcessMode,
    pub sniffing: bool,
    pub global_ua: String,
    pub etag_support: bool,
    pub keep_alive_interval: isize,
    pub keep_alive_idle: isize,
    pub disable_keep_alive: bool,

    #[serde(flatten, default)]
    pub unknown_fields: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "kebab-case"))]
pub struct TunConfig {
    pub enable: bool,
    pub device: String,
    pub stack: TunStack,
    pub dns_hijack: Vec<String>,
    pub auto_route: bool,
    pub auto_detect_interface: bool,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub mtu: Option<u32>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub gso: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub gso_max_size: Option<u32>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet4_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet6_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub iproute2_table_index: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub iproute2_rule_index: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub auto_redirect: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub auto_redirect_input_mark: Option<u32>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub auto_redirect_output_mark: Option<u32>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub auto_redirect_iproute2_fallback_rule_index: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub loopback_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub strict_route: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub route_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub route_address_set: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub route_exclude_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub route_exclude_address_set: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_interface: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_interface: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_uid: Option<Vec<u32>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_uid_range: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_uid: Option<Vec<u32>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_uid_range: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_src_port: Option<Vec<u16>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_src_port_range: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_dst_port: Option<Vec<u16>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_dst_port_range: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_android_user: Option<Vec<isize>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_package: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_package: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub include_mac_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exclude_mac_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub endpoint_independent_nat: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub udp_timeout: Option<i64>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub disable_icmp_forwarding: Option<bool>,

    pub file_descriptor: isize,

    // Deprecated `inet*` fields; see https://wiki.metacubex.one/config/inbound/tun/#_1
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet4_route_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet6_route_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet4_route_exclude_address: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub inet6_route_exclude_address: Option<Vec<String>>,

    // darwin special config
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub recvmsgx: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sendmsgx: Option<bool>,

    #[serde(flatten, default)]
    pub unknown_fields: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "kebab-case"))]
pub struct TuicServer {
    pub enable: bool,
    pub listen: String,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub token: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub users: Option<HashMap<String, String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub client_auth_type: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub client_auth_cert: Option<String>,

    pub certificate: String,
    pub private_key: String,
    pub ech_key: String,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub congestion_controller: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub max_idle_time: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub authentication_timeout: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub alpn: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub max_udp_relay_packet_size: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub max_datagram_frame_size: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cwnd: Option<isize>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bbr_profile: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub mux_option: Option<MuxOption>,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct MuxOption {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub padding: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub brutal: Option<BrutalOption>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct BrutalOption {
    pub enabled: bool,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub up: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub down: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
pub enum LogLevel {
    DEBUG,
    #[default]
    INFO,
    WARNING,
    ERROR,
    SILENT,
}

impl<'de> Deserialize<'de> for LogLevel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "DEBUG" | "debug" => Ok(Self::DEBUG),
            "INFO" | "info" => Ok(Self::INFO),
            "WARNING" | "warning" => Ok(Self::WARNING),
            "ERROR" | "error" => Ok(Self::ERROR),
            "SILENT" | "silent" => Ok(Self::SILENT),
            _ => Err(serde::de::Error::unknown_variant(
                &value,
                &[
                    "DEBUG", "INFO", "WARNING", "ERROR", "SILENT", "debug", "info", "warning", "error", "silent",
                ],
            )),
        }
    }
}

impl Display for LogLevel {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DEBUG => write!(f, "debug"),
            Self::INFO => write!(f, "info"),
            Self::WARNING => write!(f, "warning"),
            Self::ERROR => write!(f, "error"),
            Self::SILENT => write!(f, "silent"),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all(serialize = "camelCase", deserialize = "kebab-case"))]
pub struct GeoXUrl {
    pub geo_ip: String,
    pub mmdb: String,
    pub asn: String,
    pub geo_site: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
pub enum FindProcessMode {
    Strict,
    Always,
    #[default]
    Off,
}

impl<'de> Deserialize<'de> for FindProcessMode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "Strict" | "strict" => Ok(Self::Strict),
            "Always" | "always" => Ok(Self::Always),
            "Off" | "off" => Ok(Self::Off),
            _ => Err(serde::de::Error::unknown_variant(
                &value,
                &["Strict", "Always", "Off", "strict", "always", "off"],
            )),
        }
    }
}

/// Mihomo version metadata.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct MihomoVersion {
    pub meta: bool,
    pub version: String,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CoreUpdaterChannel {
    #[serde(rename = "release")]
    ReleaseChannel,
    #[serde(rename = "alpha")]
    AlphaChannel,
    #[serde(rename = "auto")]
    Auto,
}

impl Display for CoreUpdaterChannel {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReleaseChannel => write!(f, "release"),
            Self::AlphaChannel => write!(f, "alpha"),
            Self::Auto => write!(f, "auto"),
        }
    }
}

/// Clash routing mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClashMode {
    #[default]
    Rule,
    Global,
    Direct,
}

impl Display for ClashMode {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rule => write!(f, "rule"),
            Self::Global => write!(f, "global"),
            Self::Direct => write!(f, "direct"),
        }
    }
}

/// TUN stack type.
#[derive(Debug, PartialEq, Eq, Default)]
pub enum TunStack {
    #[default]
    Mixed,
    Gvisor,
    System,
    /// Preserves unrecognized stack values instead of failing deserialization.
    Unknown(String),
}

impl TunStack {
    pub const fn as_str(&self) -> &str {
        match self {
            Self::Mixed => "Mixed",
            Self::Gvisor => "gVisor",
            Self::System => "System",
            Self::Unknown(value) => value.as_str(),
        }
    }
}

impl Serialize for TunStack {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for TunStack {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "Mixed" => Self::Mixed,
            "gVisor" => Self::Gvisor,
            "System" => Self::System,
            _ => Self::Unknown(value),
        })
    }
}

impl Display for TunStack {
    #[inline]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Proxy groups response.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Groups {
    pub proxies: Vec<Proxy>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Proxy {
    // Group fields
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub all: Option<Vec<String>>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub expected_status: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub fixed: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub hidden: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub icon: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub now: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub test_url: Option<String>,

    // Single proxy field
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub id: Option<String>,

    // Basic fields
    pub alive: bool,
    pub history: Vec<DelayHistory>,
    pub extra: HashMap<String, Extra>,
    pub name: String,
    pub udp: bool,
    pub uot: bool,
    #[serde(rename = "type")]
    pub proxy_type: ProxyType,
    pub xudp: bool,
    pub tfo: bool,
    pub mptcp: bool,
    pub smux: bool,
    pub interface: String,

    #[serde(rename(serialize = "dialerProxy", deserialize = "dialer-proxy"))]
    pub dialer_proxy: String,

    #[serde(rename(serialize = "routingMark", deserialize = "routing-mark"))]
    pub routing_mark: i32,

    #[serde(rename(serialize = "providerName", deserialize = "provider-name"))]
    pub provider_name: String,
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ProxyType {
        Direct => "Direct",
        Reject => "Reject",
        RejectDrop => "RejectDrop",
        Compatible => "Compatible",
        Pass => "Pass",
        PassRule => "PassRule",
        Dns => "Dns",
        Shadowsocks => "Shadowsocks",
        ShadowsocksR => "ShadowsocksR",
        Snell => "Snell",
        Socks5 => "Socks5",
        Http => "Http",
        Vmess => "Vmess",
        Vless => "Vless",
        Trojan => "Trojan",
        Hysteria => "Hysteria",
        Hysteria2 => "Hysteria2",
        WireGuard => "WireGuard",
        Tuic => "Tuic",
        Ssh => "Ssh",
        Mieru => "Mieru",
        Masque => "Masque",
        AnyTLS => "AnyTLS",
        Relay => "Relay",
        Sudoku => "Sudoku",
        TrustTunnel => "TrustTunnel",
        OpenVPN => "OpenVPN",
        Tailscale => "Tailscale",
        GostRelay => "GostRelay",
        Selector => "Selector",
        Fallback => "Fallback",
        URLTest => "URLTest",
        LoadBalance => "LoadBalance",
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Extra {
    pub alive: bool,
    pub history: Vec<DelayHistory>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct DelayHistory {
    pub time: String,
    pub delay: u16,
}

/// Proxies response.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Proxies {
    pub proxies: HashMap<String, Proxy>,
}

/// Proxy delay test result.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ProxyDelay {
    pub delay: u32,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ProxyProviders {
    pub providers: HashMap<String, ProxyProvider>,
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ProviderType {
        Proxy => "Proxy",
        Rule => "Rule",
    }
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum VehicleType {
        File => "File",
        HTTP => "HTTP",
        Compatible => "Compatible",
        Inline => "Inline",
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProxyProvider {
    pub name: String,
    #[serde(rename = "type")]
    pub provider_type: ProviderType,
    pub vehicle_type: VehicleType,
    pub proxies: Vec<Proxy>,
    pub test_url: String,
    pub expected_status: String,
    pub updated_at: Option<String>,
    pub subscription_info: Option<SubScriptionInfo>,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "PascalCase")]
pub struct SubScriptionInfo {
    pub upload: i64,
    pub download: i64,
    pub total: i64,
    pub expire: i64,
}

/// Rules response.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Rules {
    pub rules: Vec<Rule>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Rule {
    #[serde(rename = "type")]
    pub rule_type: RuleType,
    pub payload: String,
    pub proxy: String,
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RuleType {
        Domain => "Domain",
        DomainSuffix => "DomainSuffix",
        DomainKeyword => "DomainKeyword",
        DomainRegex => "DomainRegex",
        DomainWildcard => "DomainWildcard",
        GeoSite => "GeoSite",
        GeoIP => "GeoIP",
        SrcGeoIP => "SrcGeoIP",
        IPASN => "IPASN",
        SrcIPASN => "SrcIPASN",
        IPCIDR => "IPCIDR",
        SrcIPCIDR => "SrcIPCIDR",
        IPSuffix => "IPSuffix",
        SrcIPSuffix => "SrcIPSuffix",
        SrcPort => "SrcPort",
        DstPort => "DstPort",
        InPort => "InPort",
        DSCP => "DSCP",
        InUser => "InUser",
        InName => "InName",
        InType => "InType",
        ProcessName => "ProcessName",
        ProcessPath => "ProcessPath",
        ProcessNameRegex => "ProcessNameRegex",
        ProcessPathRegex => "ProcessPathRegex",
        ProcessNameWildcard => "ProcessNameWildcard",
        ProcessPathWildcard => "ProcessPathWildcard",
        Match => "Match",
        RuleSet => "RuleSet",
        Network => "Network",
        Uid => "Uid",
        SubRules => "SubRules",
        AND => "AND",
        OR => "OR",
        NOT => "NOT",
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct RuleProviders {
    pub providers: HashMap<String, RuleProvider>,
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RuleBehavior {
        Domain => "Domain",
        IpCidr => "IPCIDR",
        Classical => "Classical",
    }
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RuleFormat {
        Yaml => "YamlRule",
        Text => "TextRule",
        Mrs => "MrsRule",
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct RuleProvider {
    pub behavior: RuleBehavior,
    pub format: RuleFormat,
    pub name: String,
    pub rule_count: u32,
    #[serde(rename = "type")]
    pub provider_type: ProviderType,
    pub updated_at: String,
    pub vehicle_type: VehicleType,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

/// Active connections snapshot.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Connections {
    pub download_total: u64,
    pub upload_total: u64,
    pub connections: Option<Vec<Connection>>,
    pub memory: u64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    pub metadata: ConnectionMetaData,
    pub upload: u64,
    pub download: u64,
    pub start: String,
    pub chains: Vec<String>,
    #[serde(default)]
    pub provider_chains: Option<Vec<String>>,
    pub rule: String,
    pub rule_payload: String,
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Network {
        TCP => "tcp",
        UDP => "udp",
        ALLNet => "all",
    }
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ConnectionType {
        HTTP => "HTTP",
        HTTPS => "HTTPS",
        SOCKS4 => "Socks4",
        SOCKS5 => "Socks5",
        SHADOWSOCKS => "ShadowSocks",
        SNELL => "Snell",
        VMESS => "Vmess",
        VLESS => "Vless",
        REDIR => "Redir",
        TPROXY => "TProxy",
        TROJAN => "Trojan",
        TUNNEL => "Tunnel",
        TUN => "Tun",
        TUIC => "Tuic",
        HYSTERIA2 => "Hysteria2",
        ANYTLS => "AnyTLS",
        MIERU => "Mieru",
        SUDOKU => "Sudoku",
        TRUSTTUNNEL => "TrustTunnel",
        INNER => "Inner",
    }
}

string_enum! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum DNSMode {
        Normal => "normal",
        FakeIP => "fake-ip",
        Mapping => "redir-host",
        Hosts => "hosts",
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ConnectionMetaData {
    pub network: Network,

    #[serde(rename = "type")]
    pub connection_type: ConnectionType,

    #[serde(rename = "sourceIP")]
    pub source_ip: String,

    #[serde(rename = "destinationIP")]
    pub destination_ip: String,

    #[serde(rename = "sourceGeoIP")]
    pub source_geo_ip: Option<Vec<String>>,

    #[serde(rename = "destinationGeoIP")]
    pub destination_geo_ip: Option<Vec<String>>,

    #[serde(rename = "sourceIPASN")]
    pub source_ip_asn: String,

    #[serde(rename = "destinationIPASN")]
    pub destination_ip_asn: String,

    pub source_port: String,
    pub destination_port: String,

    #[serde(rename = "inboundIP")]
    pub inbound_ip: String,

    pub inbound_port: String,
    pub inbound_name: String,
    pub inbound_user: String,
    pub host: String,
    pub dns_mode: DNSMode,
    pub uid: u32,
    pub process: String,
    pub process_path: String,
    pub special_proxy: String,
    pub special_rules: String,
    pub remote_destination: String,
    pub dscp: u8,
    pub sniff_host: String,
}

/// The part of a `/connections` frame that traffic accounting reads, decoded without the rest.
#[derive(Debug, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct TrafficConnectionFrame {
    pub connections: Option<Vec<TrafficConnection>>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct TrafficConnection {
    pub id: String,
    pub metadata: TrafficConnectionMetadata,
    pub upload: u64,
    pub download: u64,
    pub start: String,
    pub chains: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TrafficConnectionMetadata {
    #[serde(rename = "destinationIP")]
    pub destination_ip: String,
    pub host: String,
    pub process: String,
    pub process_path: String,
    pub sniff_host: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Traffic {
    pub up: u64,
    pub down: u64,
    #[serde(rename = "upTotal")]
    pub up_total: u64,
    #[serde(rename = "downTotal")]
    pub down_total: u64,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Memory {
    pub inuse: u64,
    pub oslimit: u64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Log {
    #[serde(rename = "type")]
    pub log_type: String,
    pub payload: String,

    #[serde(flatten, default)]
    pub extra: HashMap<String, Value>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ErrorResponse {
    pub message: String,
}

pub type WsConnectionId = Uuid;

#[derive(Default)]
struct ConnectionManagerInner {
    writers: RwLock<HashMap<WsConnectionId, Arc<tokio::sync::Mutex<WsWriteKind>>>>,
    cancellations: RwLock<HashMap<WsConnectionId, tokio::sync::oneshot::Sender<()>>>,
}

#[derive(Default, Clone)]
pub struct ConnectionManager(Arc<ConnectionManagerInner>);

impl ConnectionManager {
    pub(crate) fn insert_writer(
        &self,
        id: WsConnectionId,
        writer: Arc<tokio::sync::Mutex<WsWriteKind>>,
        cancel: tokio::sync::oneshot::Sender<()>,
    ) {
        self.0.writers.write().insert(id, writer);
        self.0.cancellations.write().insert(id, cancel);
    }

    pub(crate) fn get_writer(&self, id: &WsConnectionId) -> Option<Arc<tokio::sync::Mutex<WsWriteKind>>> {
        self.0.writers.read().get(id).map(Arc::clone)
    }

    pub(crate) fn contains_writer(&self, id: &WsConnectionId) -> bool {
        self.0.writers.read().contains_key(id)
    }

    pub(crate) fn remove_writer(&self, id: &WsConnectionId) {
        self.0.writers.write().remove(id);
    }

    pub(crate) fn untrack(&self, id: &WsConnectionId) {
        self.0.writers.write().remove(id);
        self.0.cancellations.write().remove(id);
    }

    pub(crate) fn cancel(&self, id: &WsConnectionId) {
        let cancel_tx = self.0.cancellations.write().remove(id);
        if let Some(cancel_tx) = cancel_tx {
            let _ = cancel_tx.send(());
        }
    }

    pub(crate) fn clear_all(&self) {
        self.0.writers.write().clear();
        // This includes entries that have only a cancellation handle.
        let cancellations = std::mem::take(&mut *self.0.cancellations.write());
        for cancel_tx in cancellations.into_values() {
            let _ = cancel_tx.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Connections, TrafficConnectionFrame};

    #[test]
    fn a_traffic_frame_reads_what_the_full_frame_reads() -> Result<(), serde_json::Error> {
        let frame = r#"{"downloadTotal":1,"uploadTotal":2,"memory":3,"added":[1],"connections":[{
            "id":"a","upload":5,"download":6,"start":"2026-12-25T00:00:00Z","chains":["node","PROXY"],
            "providerChains":null,"rule":"Match","rulePayload":"","added":{"nested":true},
            "metadata":{"network":"tcp","type":"HTTPS","destinationIP":"1.1.1.1","destinationGeoIP":["AU"],
                "host":"example.com","sniffHost":"sniffed.example","process":"app.exe",
                "processPath":"C:\\app.exe","dscp":0,"added":"later"}
        }]}"#;
        let full = serde_json::from_str::<Connections>(frame)?
            .connections
            .unwrap_or_default();
        let slim = serde_json::from_str::<TrafficConnectionFrame>(frame)?
            .connections
            .unwrap_or_default();
        assert_eq!((full.len(), slim.len()), (1, 1));
        let (full, slim) = (&full[0], &slim[0]);
        assert_eq!(
            (&slim.id, &slim.start, &slim.chains),
            (&full.id, &full.start, &full.chains)
        );
        assert_eq!((slim.upload, slim.download), (5, 6));
        assert_eq!((full.upload, full.download), (5, 6));
        assert_eq!(slim.metadata.destination_ip, "1.1.1.1");
        assert_eq!(slim.metadata.destination_ip, full.metadata.destination_ip);
        assert_eq!(
            (&*slim.metadata.host, &*slim.metadata.sniff_host),
            ("example.com", "sniffed.example")
        );
        assert_eq!(
            (&*slim.metadata.process, &*slim.metadata.process_path),
            ("app.exe", r"C:\app.exe")
        );

        let idle: TrafficConnectionFrame = serde_json::from_str(r#"{"connections":null}"#)?;
        assert_eq!(idle.connections, None);
        Ok(())
    }
}
