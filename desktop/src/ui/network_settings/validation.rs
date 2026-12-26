use gpui::SharedString;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr as _;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const DEFAULT_TUN_STACK: &str = "mips";
const DEFAULT_TUN_MTU: u32 = 1500;
pub(super) const DEFAULT_DNS_HIJACK: &str = "any:53";
pub(super) const DEFAULT_PROXY_HOST: &str = "127.0.0.1";
pub(super) const DEFAULT_GUARD_DURATION: u64 = 30;
pub(super) const DEFAULT_MIXED_PORT: u16 = 7897;
pub(super) const DEFAULT_SOCKS_PORT: u16 = 7898;
pub(super) const DEFAULT_HTTP_PORT: u16 = 7899;
pub(super) const DEFAULT_REDIR_PORT: u16 = 7895;
pub(super) const DEFAULT_TPROXY_PORT: u16 = 7896;

#[cfg(target_os = "windows")]
pub(super) const DEFAULT_BYPASS: &str = "localhost;127.*;192.168.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;*.local;<local>";
#[cfg(target_os = "linux")]
pub(super) const DEFAULT_BYPASS: &str = "localhost,127.0.0.1,192.168.0.0/16,10.0.0.0/8,172.16.0.0/12,::1";
#[cfg(target_os = "macos")]
pub(super) const DEFAULT_BYPASS: &str = crate::constants::sysproxy::MACOS_DEFAULT_BYPASS;

pub(super) const fn bypass_separator() -> &'static str {
    if cfg!(target_os = "windows") { ";" } else { "," }
}

pub(super) const fn default_tun_device() -> &'static str {
    if cfg!(target_os = "macos") {
        "utun1024"
    } else {
        "Mihomo"
    }
}

/// Blank text stands for the default.
pub(super) fn parse_mtu(raw: &str) -> Result<u32, SharedString> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(DEFAULT_TUN_MTU);
    }
    raw.parse::<u32>()
        .ok()
        .filter(|mtu| (576..=65535).contains(mtu))
        .ok_or_else(|| "MTU must be an integer between 576 and 65535".into())
}

pub(super) fn parse_port(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u16>().ok().filter(|&port| port > 0)
}

pub(super) fn generate_random_port() -> u16 {
    const MIN_PORT: u32 = 1025;
    const SPAN: u32 = 65535 - MIN_PORT + 1;
    let seed = getrandom::u32().unwrap_or_else(|_| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(7897, |duration| duration.subsec_nanos())
    });
    (MIN_PORT + (seed % SPAN)) as u16
}

pub(super) fn split_delimited_list(raw: &str) -> Vec<String> {
    raw.split([',', '\n', ';', '\r'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn split_comma_list(raw: &str) -> Vec<String> {
    raw.split([',', '\n', '\r'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn strip_brackets(value: &str) -> &str {
    value.strip_circumfix('[', ']').unwrap_or(value)
}

fn is_valid_ip_cidr(raw: &str) -> bool {
    let cidr = raw.trim();
    let Some((address, prefix)) = cidr.rsplit_once('/') else {
        return false;
    };
    if address.is_empty() || prefix.is_empty() || !prefix.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    let Ok(prefix_len) = prefix.parse::<u8>() else {
        return false;
    };
    match IpAddr::from_str(address) {
        Ok(IpAddr::V4(_)) => prefix_len <= 32,
        Ok(IpAddr::V6(_)) => prefix_len <= 128,
        Err(_) => false,
    }
}

pub(super) fn are_valid_ip_cidrs(items: &[String]) -> bool {
    items.iter().all(|item| is_valid_ip_cidr(item))
}

fn is_valid_hostname(raw: &str) -> bool {
    let host = raw.trim();
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let mut has_label = false;
    for label in host.split('.') {
        has_label = true;
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-') {
            return false;
        }
    }
    has_label
}

pub(super) fn is_valid_proxy_host(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let unbracketed = strip_brackets(trimmed);
    Ipv4Addr::from_str(unbracketed).is_ok() || Ipv6Addr::from_str(unbracketed).is_ok() || is_valid_hostname(trimmed)
}

pub(super) fn format_proxy_host_for_save(raw: &str) -> String {
    let trimmed = raw.trim();
    if Ipv6Addr::from_str(trimmed).is_ok() && !trimmed.starts_with('[') && !trimmed.ends_with(']') {
        format!("[{trimmed}]")
    } else {
        trimmed.to_owned()
    }
}

/// The controller address as the app reloads it. A bare `:port` means loopback here,
/// while the core would listen on every interface.
pub(super) fn normalize_controller_address(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let candidate = if trimmed.starts_with(':') {
        format!("127.0.0.1{trimmed}")
    } else {
        trimmed.to_owned()
    };
    SocketAddr::from_str(&candidate)
        .ok()
        .filter(|socket| socket.port() > 0)
        .map(|socket| socket.to_string())
}

pub(super) fn normalize_host(raw: &str) -> Option<String> {
    let host = raw.trim();
    if host.is_empty() {
        return None;
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Some("localhost".to_owned());
    }
    let unbracketed = strip_brackets(host);
    if IpAddr::from_str(unbracketed).is_ok() {
        return Some(unbracketed.to_owned());
    }
    is_valid_hostname(host).then(|| host.to_owned())
}

pub(super) fn normalize_listen_host(raw: &str) -> Option<String> {
    let host = normalize_host(raw)?;
    if host == "localhost" {
        return Some(host);
    }
    match IpAddr::from_str(&host).ok()? {
        IpAddr::V4(addr) => (addr.is_unspecified() || addr.is_loopback() || addr.is_private()).then_some(host),
        IpAddr::V6(addr) => {
            let first = addr.segments()[0];
            let is_unique_local = (first & 0xfe00) == 0xfc00;
            let is_link_local = (first & 0xffc0) == 0xfe80;
            (addr.is_unspecified() || addr.is_loopback() || is_unique_local || is_link_local).then_some(host)
        }
    }
}

pub(super) fn format_host_port(host: &str, port: u16) -> String {
    if Ipv6Addr::from_str(strip_brackets(host)).is_ok() {
        format!("[{}]:{port}", strip_brackets(host))
    } else {
        format!("{host}:{port}")
    }
}

/// One separator between entries; the editor also accepts one entry per line.
pub(super) fn normalize_bypass(raw: &str) -> String {
    raw.split(['\n', '\r'])
        .flat_map(|line| line.split(bypass_separator()))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>()
        .join(bypass_separator())
}

pub(super) fn is_valid_bypass(raw: &str) -> bool {
    is_valid_bypass_for(raw, cfg!(target_os = "windows"))
}

fn is_valid_bypass_for(raw: &str, is_windows: bool) -> bool {
    if raw.is_empty() {
        return true;
    }
    let separator = if is_windows { ';' } else { ',' };
    let trimmed_trailing = raw.strip_suffix(separator).unwrap_or(raw);
    if trimmed_trailing.is_empty() {
        return false;
    }
    for (index, segment) in trimmed_trailing.split(separator).enumerate() {
        let token = if index > 0 {
            segment.strip_prefix(' ').unwrap_or(segment)
        } else {
            segment
        };
        if token.is_empty() || !is_valid_bypass_part(token, is_windows) {
            return false;
        }
    }
    true
}

fn is_valid_bypass_part(part: &str, is_windows: bool) -> bool {
    if matches!(part, "localhost" | "<local>" | "localdomain") {
        return true;
    }
    if is_valid_bypass_ipv4(part, is_windows) || is_valid_bypass_ipv6(part, is_windows) {
        return true;
    }
    is_valid_bypass_domain(part)
}

fn is_valid_bypass_ipv4(part: &str, is_windows: bool) -> bool {
    let (addr, prefix) = match part.split_once('/') {
        Some((addr, prefix)) if !is_windows => (addr, Some(prefix)),
        Some(_) => return false,
        None => (part, None),
    };
    if let Some(prefix) = prefix {
        if prefix.is_empty() || prefix.len() > 2 || !prefix.chars().all(|ch| ch.is_ascii_digit()) {
            return false;
        }
        if !prefix.parse::<u8>().is_ok_and(|p| p <= 32) {
            return false;
        }
    }
    let mut octets = 0usize;
    for octet in addr.split('.') {
        octets += 1;
        if octet.is_empty() || octet.len() > 3 || !octet.chars().all(|ch| ch.is_ascii_digit()) {
            return false;
        }
    }
    octets == 4
}

fn is_valid_bypass_ipv6(part: &str, is_windows: bool) -> bool {
    let (addr, prefix) = match part.split_once('/') {
        Some((addr, prefix)) if !is_windows => (addr, Some(prefix)),
        Some(_) => return false,
        None => (part, None),
    };
    if let Some(prefix) = prefix {
        if prefix.is_empty() || prefix.len() > 3 || !prefix.chars().all(|ch| ch.is_ascii_digit()) {
            return false;
        }
        if !prefix.parse::<u8>().is_ok_and(|p| p <= 128) {
            return false;
        }
    }
    addr.contains(':')
        && addr.chars().all(|ch| ch.is_ascii_hexdigit() || ch == ':')
        && !addr.ends_with(':')
        && Ipv6Addr::from_str(addr).is_ok()
}

fn is_valid_bypass_domain(part: &str) -> bool {
    if part == "*" {
        return true;
    }
    let mut labels = part.split('.').peekable();
    while let Some(label) = labels.next() {
        let is_last = labels.peek().is_none();
        if is_last {
            // Wildcards may also lead the last label, as in `*epicgames*`.
            let core = label.trim_start_matches('*');
            if core.is_empty() {
                return !label.is_empty();
            }
            let core = core.strip_suffix('*').unwrap_or(core);
            if core.len() < 2 || core.len() > 64 {
                return false;
            }
            if !core.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                return false;
            }
        } else {
            if label.is_empty() {
                return false;
            }
            if !label
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '*'))
            {
                return false;
            }
        }
    }
    true
}

pub(super) fn is_chain_node_name(name: &str) -> bool {
    name.starts_with("🔗\u{2009}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cidr_validation_accepts_ipv4_and_ipv6_and_rejects_invalid() {
        assert!(is_valid_ip_cidr("192.168.0.0/16"));
        assert!(is_valid_ip_cidr("10.0.0.0/8"));
        assert!(is_valid_ip_cidr("fd00::/8"));
        assert!(is_valid_ip_cidr("::1/128"));
        assert!(!is_valid_ip_cidr("192.168.0.1"));
        assert!(!is_valid_ip_cidr("192.168.0.0/33"));
        assert!(!is_valid_ip_cidr("fd00::/129"));
        assert!(!is_valid_ip_cidr("not-an-ip/24"));
    }

    #[test]
    fn bypass_validation_matches_platform_rules() {
        assert!(is_valid_bypass_for("localhost;127.*;192.168.*;*.local;<local>", true));
        assert!(!is_valid_bypass_for("192.168.0.0/16", true));
        assert!(is_valid_bypass_for(
            "localhost,127.0.0.1,192.168.0.0/16,::1,*.local,<local>",
            false
        ));
        assert!(!is_valid_bypass_for("localhost;;127.0.0.1", true));
        for pattern in ["*", "*epicgames*", "*skk.moe", "skk.*", "sponsor.cdn.skk.moe", "*.*"] {
            assert!(is_valid_bypass_for(pattern, true), "{pattern}");
        }
        assert!(!is_valid_bypass_for("example.", true));
        let separator = bypass_separator();
        assert_eq!(
            normalize_bypass(&format!("localhost\n *.local{separator}\r\n10.0.0.1{separator}")),
            ["localhost", "*.local", "10.0.0.1"].join(separator)
        );
    }

    #[test]
    fn listen_host_validation_restricts_to_local_and_private_addresses() {
        assert_eq!(normalize_listen_host("localhost").as_deref(), Some("localhost"));
        assert_eq!(normalize_listen_host("0.0.0.0").as_deref(), Some("0.0.0.0"));
        assert_eq!(normalize_listen_host("127.0.0.1").as_deref(), Some("127.0.0.1"));
        assert_eq!(normalize_listen_host("192.168.1.2").as_deref(), Some("192.168.1.2"));
        assert_eq!(normalize_listen_host("[::1]").as_deref(), Some("::1"));
        assert_eq!(normalize_listen_host("8.8.8.8"), None);
        assert_eq!(normalize_listen_host("example.com"), None);
    }

    #[test]
    fn host_port_and_proxy_host_formatting_bracket_ipv6() {
        assert_eq!(format_host_port("::1", 7897), "[::1]:7897");
        assert_eq!(format_host_port("127.0.0.1", 7897), "127.0.0.1:7897");
        assert_eq!(format_proxy_host_for_save("::1"), "[::1]");
        assert_eq!(format_proxy_host_for_save("127.0.0.1"), "127.0.0.1");
        assert_eq!(
            normalize_controller_address(" 0.0.0.0:9097 ").as_deref(),
            Some("0.0.0.0:9097")
        );
        assert_eq!(normalize_controller_address(":9097").as_deref(), Some("127.0.0.1:9097"));
        assert_eq!(normalize_controller_address("127.0.0.1:0"), None);
        assert_eq!(normalize_controller_address(""), None);
    }
}
