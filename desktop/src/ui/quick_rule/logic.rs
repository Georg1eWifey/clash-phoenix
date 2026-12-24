//! Rule matching and rule-extension rewriting for quick rules, ported from
//! `src/components/connection/connection-rule.ts`.

use std::net::IpAddr;

use anyhow::{Result, bail};
use phoenix_mihomo::models::ConnectionMetaData;
use serde::Deserialize as _;
use serde_yaml_ng::{Mapping, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Condition {
    pub(super) kind: &'static str,
    pub(super) value: String,
}

impl Condition {
    fn new(kind: &'static str, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Targets {
    pub(super) domain: Option<Condition>,
    pub(super) process: Option<Condition>,
    pub(super) source: Option<Condition>,
    pub(super) destination: Option<Condition>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExistingRule {
    pub(super) kind: String,
    pub(super) policy: String,
}

fn parse_ip(value: &str) -> Option<IpAddr> {
    value.parse().ok()
}

fn address_rule(address: &str, source: bool) -> Option<Condition> {
    let ip = address.trim();
    let prefix = match parse_ip(ip)? {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    ip_rule(&format!("{ip}/{prefix}"), source)
}

/// Validates an `IP/prefix` range and picks the matching rule type.
pub(super) fn ip_rule(value: &str, source: bool) -> Option<Condition> {
    let cidr = value.trim();
    if cidr.contains('%') {
        return None;
    }
    let (ip, prefix) = cidr.split_once('/')?;
    if prefix.is_empty() || prefix.len() > 3 || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix: u8 = prefix.parse().ok()?;
    let ipv4 = match parse_ip(ip)? {
        IpAddr::V4(_) if prefix <= 32 => true,
        IpAddr::V6(_) if prefix <= 128 => false,
        _ => return None,
    };
    let kind = if source {
        "SRC-IP-CIDR"
    } else if ipv4 {
        "IP-CIDR"
    } else {
        "IP-CIDR6"
    };
    Some(Condition::new(kind, cidr))
}

/// Mirrors validator's `isFQDN` with `require_tld: false` and default options.
fn is_fqdn(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts
        .last()
        .is_some_and(|tld| !tld.is_empty() && tld.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part.chars().count() <= 63
            && !part.starts_with('-')
            && !part.ends_with('-')
            && part.chars().all(|c| {
                (c.is_ascii_alphanumeric() || c == '-' || c >= '\u{a1}') && !('\u{ff01}'..='\u{ff5e}').contains(&c)
            })
    })
}

pub(super) fn targets(metadata: &ConnectionMetaData) -> Targets {
    let domain = [metadata.host.trim(), metadata.sniff_host.trim()]
        .into_iter()
        .find(|host| !host.is_empty() && parse_ip(host).is_none() && is_fqdn(host))
        .map(|host| Condition::new("DOMAIN", host));
    let process = if !metadata.process_path.trim().is_empty() {
        Some(Condition::new("PROCESS-PATH", metadata.process_path.as_str()))
    } else if !metadata.process.trim().is_empty() {
        Some(Condition::new("PROCESS-NAME", metadata.process.as_str()))
    } else {
        None
    };
    Targets {
        domain,
        process,
        source: address_rule(&metadata.source_ip, true),
        destination: address_rule(&metadata.destination_ip, false)
            .or_else(|| address_rule(&metadata.remote_destination, false)),
    }
}

/// Accepts the connection host itself or a parent domain with at least two labels.
pub(super) fn is_rule_domain(value: &str, host: &str) -> bool {
    let domain = value.trim();
    if domain.is_empty() || parse_ip(domain).is_some() || !is_fqdn(domain) {
        return false;
    }
    let normalized = domain.to_lowercase();
    let current = host.to_lowercase();
    normalized == current || (domain.split('.').count() >= 2 && current.ends_with(&format!(".{normalized}")))
}

pub(super) fn root_domain(host: &str) -> Option<String> {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    psl::domain_str(host.trim_end_matches('.')).map(str::to_owned)
}

const LIST_KEYS: [&str; 3] = ["prepend", "append", "delete"];

fn parse_extension(content: &str) -> Result<Mapping> {
    let mut documents = Vec::new();
    for document in serde_yaml_ng::Deserializer::from_str(content) {
        documents.push(Value::deserialize(document)?);
    }
    if documents.len() > 1 {
        bail!("The rule extension must contain a single YAML document.");
    }
    let config = match documents.pop() {
        None | Some(Value::Null) => Mapping::new(),
        Some(Value::Mapping(mapping)) => mapping,
        Some(_) => bail!("The rule extension must be a YAML mapping."),
    };
    for key in LIST_KEYS {
        match config.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::Sequence(items)) if items.iter().all(Value::is_string) => {}
            Some(_) => bail!("The rule extension contains an invalid rule list."),
        }
    }
    Ok(config)
}

fn string_list(config: &Mapping, key: &str) -> Vec<String> {
    match config.get(key) {
        Some(Value::Sequence(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

fn matches(raw: &str, target: &Condition) -> bool {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    let no_resolve = matches!(target.kind, "IP-CIDR" | "IP-CIDR6") && parts.len() == 4 && parts[3] == "no-resolve";
    if parts.len() != 3 && !no_resolve {
        return false;
    }
    if matches!(target.kind, "DOMAIN" | "DOMAIN-SUFFIX") {
        return parts[0] == target.kind && parts[1].to_lowercase() == target.value.to_lowercase();
    }
    parts[0] == target.kind && parts[1] == target.value
}

/// Prepend and append rules of a rule extension, in evaluation order.
pub(super) fn rules(content: &str) -> Result<Vec<String>> {
    let config = parse_extension(content)?;
    let mut rules = string_list(&config, "prepend");
    rules.extend(string_list(&config, "append"));
    Ok(rules)
}

pub(super) fn find(rules: &[String], target: &Condition) -> Option<ExistingRule> {
    rules.iter().find(|raw| matches(raw, target)).map(|raw| {
        let mut parts = raw.split(',').map(str::trim);
        let kind = parts.next().unwrap_or_default().to_owned();
        let policy = parts.nth(1).unwrap_or_default().to_owned();
        ExistingRule { kind, policy }
    })
}

/// Updates the first matching rule in place, dropping later duplicates, or
/// prepends a new rule when none matches.
pub(super) fn save(content: &str, target: &Condition, policy: &str) -> Result<String> {
    let mut config = parse_extension(content)?;
    let rule = format!("{},{},{policy}", target.kind, target.value);
    let mut replaced = None;
    for key in ["prepend", "append"] {
        let Some(Value::Sequence(items)) = config.get_mut(key) else {
            continue;
        };
        let mut next = Vec::with_capacity(items.len() + 1);
        for item in items.drain(..) {
            let raw = item.as_str().unwrap_or_default();
            if !matches(raw, target) {
                next.push(item);
            } else if replaced.is_none() {
                let updated = if raw.split(',').count() == 4 {
                    format!("{rule},no-resolve")
                } else {
                    rule.clone()
                };
                replaced = Some((raw.trim().to_owned(), updated.clone()));
                next.push(Value::String(updated));
            }
        }
        *items = next;
    }
    if let Some((old, new)) = replaced {
        let mut metadata = crate::config::rules::RuleMetadata::take(&mut config)?;
        metadata.rename(&old, &new);
        metadata.write(&mut config)?;
    } else {
        let mut prepend = vec![Value::String(rule)];
        if let Some(Value::Sequence(items)) = config.get("prepend") {
            prepend.extend(items.iter().cloned());
        }
        config.insert(Value::from("prepend"), Value::Sequence(prepend));
    }
    Ok(serde_yaml_ng::to_string(&config)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn domain(value: &str) -> Condition {
        Condition::new("DOMAIN", value)
    }

    #[test]
    fn targets_prefer_the_explicit_domain_then_the_sniffed_host() {
        let mut metadata = ConnectionMetaData {
            sniff_host: "s.example.org".into(),
            ..Default::default()
        };
        assert_eq!(targets(&metadata).domain, Some(domain("s.example.org")));
        metadata.host = "h.example.org".into();
        assert_eq!(targets(&metadata).domain, Some(domain("h.example.org")));
    }

    #[test]
    fn validates_ip_ranges() {
        assert_eq!(
            ip_rule("10.0.0.0/8", false),
            Some(Condition::new("IP-CIDR", "10.0.0.0/8"))
        );
        assert_eq!(ip_rule(" ::1/128 ", false), Some(Condition::new("IP-CIDR6", "::1/128")));
        assert_eq!(ip_rule("1.2.3.4/32", true).unwrap().kind, "SRC-IP-CIDR");
        for invalid in [
            "1.2.3.4",
            "1.2.3.4/33",
            "::1/129",
            "fe80::1%eth0/64",
            "1.2.3.4/+1",
            "a/1",
        ] {
            assert_eq!(ip_rule(invalid, false), None, "{invalid}");
        }
    }

    #[test]
    fn accepts_only_the_host_or_parent_domains() {
        assert!(is_rule_domain("WWW.Example.com", "www.example.com"));
        assert!(is_rule_domain("example.com", "www.example.com"));
        assert!(!is_rule_domain("com", "www.example.com"));
        assert!(!is_rule_domain("ample.com", "www.example.com"));
        assert!(!is_rule_domain("1.2.3.4", "1.2.3.4"));
        assert!(!is_rule_domain("example.com.", "www.example.com"));
    }

    #[test]
    fn finds_rules_case_insensitively_for_domains() {
        let rules =
            rules("prepend:\n  - DOMAIN,Example.com,DIRECT\nappend:\n  - IP-CIDR,1.1.1.1/32,Proxy,no-resolve\n")
                .unwrap();
        assert_eq!(find(&rules, &domain("example.com")).unwrap().policy, "DIRECT");
        let ip = Condition::new("IP-CIDR", "1.1.1.1/32");
        assert_eq!(find(&rules, &ip).unwrap().policy, "Proxy");
        assert!(find(&rules, &Condition::new("DOMAIN-SUFFIX", "example.com")).is_none());
    }

    #[test]
    fn policy_change_moves_note_and_switch() {
        let content = "append: ['DOMAIN,Example.com,DIRECT']\nnotes: {'DOMAIN,Example.com,DIRECT': work}\ndisabled: ['DOMAIN,Example.com,DIRECT']";
        let saved = save(content, &domain("example.com"), "Proxy").unwrap();
        let config = parse_extension(&saved).unwrap();
        assert_eq!(string_list(&config, "disabled"), ["DOMAIN,example.com,Proxy"]);
        assert_eq!(config["notes"]["DOMAIN,example.com,Proxy"], "work");
        assert_eq!(config["notes"].as_mapping().unwrap().len(), 1);
    }

    #[test]
    fn updates_in_place_and_removes_duplicates() {
        let content = "prepend:\n  - DOMAIN,a.com,DIRECT\nappend:\n  - IP-CIDR,1.1.1.1/32,DIRECT,no-resolve\n  - IP-CIDR,1.1.1.1/32,REJECT\n";
        let saved = save(content, &Condition::new("IP-CIDR", "1.1.1.1/32"), "Proxy").unwrap();
        let config = parse_extension(&saved).unwrap();
        assert_eq!(string_list(&config, "prepend"), ["DOMAIN,a.com,DIRECT"]);
        assert_eq!(string_list(&config, "append"), ["IP-CIDR,1.1.1.1/32,Proxy,no-resolve"]);
    }

    #[test]
    fn prepends_new_rules_and_keeps_other_keys() {
        let saved = save(
            "delete: []\nprepend:\n  - DOMAIN,a.com,DIRECT\n",
            &domain("b.com"),
            "REJECT",
        )
        .unwrap();
        let config = parse_extension(&saved).unwrap();
        assert_eq!(
            string_list(&config, "prepend"),
            ["DOMAIN,b.com,REJECT", "DOMAIN,a.com,DIRECT"]
        );
        assert!(config.contains_key("delete"));
        let saved = save("", &domain("b.com"), "DIRECT").unwrap();
        assert_eq!(rules(&saved).unwrap(), ["DOMAIN,b.com,DIRECT"]);
    }

    #[test]
    fn rejects_invalid_extensions() {
        assert!(rules("a: 1\n---\nb: 2\n").is_err());
        assert!(rules("- a\n").is_err());
        assert!(rules("prepend:\n  - 1\n").is_err());
        assert!(rules("prepend: ~\n").unwrap().is_empty());
    }
}
