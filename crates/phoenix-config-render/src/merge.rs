use super::field::use_lowercase;
use serde_yaml_ng::{self, Mapping, Value};

fn deep_merge(a: &mut Value, b: Value) {
    match (a, b) {
        (Value::Mapping(a_map), Value::Mapping(b_map)) => {
            for (key, value) in b_map {
                if let Some(existing) = a_map.get_mut(&key) {
                    deep_merge(existing, value);
                } else {
                    a_map.insert(key, value);
                }
            }
        }
        (a, b) => *a = b,
    }
}

/// Two definitions of one provider must not mix, such as the URL of one with the format of the other.
fn merge_rule_providers(existing: &mut Mapping, overlay: Mapping) {
    for (name, provider) in overlay {
        let complete = ["type", "behavior"].iter().all(|key| provider.get(*key).is_some());
        match existing.get_mut(&name) {
            Some(current) if !complete => deep_merge(current, provider),
            _ => {
                existing.insert(name, provider);
            }
        }
    }
}

/// Extension keys of old Clash Verge versions. The core ignores them, so keeping them would hide that
/// they do nothing.
const RETIRED_KEYS: [&str; 6] = [
    "prepend-rules",
    "append-rules",
    "prepend-proxies",
    "append-proxies",
    "prepend-proxy-groups",
    "append-proxy-groups",
];

/// Takes the retired keys out of `merge` and returns those that held something.
pub(crate) fn take_retired_keys(merge: &mut Mapping) -> Vec<String> {
    let mut found = Vec::new();
    merge.retain(|key, value| {
        let Some(name) = key.as_str().map(str::to_ascii_lowercase) else {
            return true;
        };
        if !RETIRED_KEYS.contains(&name.as_str()) {
            return true;
        }
        if value.as_sequence().is_some_and(|items| !items.is_empty()) {
            found.push(name);
        }
        false
    });
    found
}

pub(crate) fn use_merge(merge: Mapping, mut config: Mapping) -> Mapping {
    for (key, value) in use_lowercase(merge) {
        match (config.get_mut(&key), value) {
            (Some(Value::Mapping(existing)), Value::Mapping(overlay)) if key.as_str() == Some("dns") => {
                existing.extend(overlay);
            }
            (Some(Value::Mapping(existing)), Value::Mapping(overlay)) if key.as_str() == Some("rule-providers") => {
                merge_rule_providers(existing, overlay);
            }
            (Some(existing), value) if key.as_str() != Some("hosts") => deep_merge(existing, value),
            (_, value) => {
                config.insert(key, value);
            }
        }
    }
    config
}

#[test]
fn rule_providers_are_replaced_by_a_full_definition_and_adjusted_by_a_partial_one() -> Result<(), serde_yaml_ng::Error>
{
    let config = "rule-providers: {ads: {type: http, behavior: domain, format: mrs, url: a}, cn: {type: http, behavior: domain, url: b}}";
    let merge = "rule-providers: {ads: {type: http, behavior: classical, url: c}, cn: {interval: 60}}";
    let result = use_merge(serde_yaml_ng::from_str(merge)?, serde_yaml_ng::from_str(config)?);
    let expected: Value = serde_yaml_ng::from_str(
        "{ads: {type: http, behavior: classical, url: c}, cn: {type: http, behavior: domain, url: b, interval: 60}}",
    )?;
    assert_eq!(result["rule-providers"], expected);
    Ok(())
}

#[test]
fn retired_keys_are_removed_and_reported_only_when_used() -> Result<(), serde_yaml_ng::Error> {
    let mut merge: Mapping =
        serde_yaml_ng::from_str("{Prepend-Rules: ['MATCH,DIRECT'], append-proxies: [], rules: [x], mode: rule}")?;
    assert_eq!(take_retired_keys(&mut merge), ["prepend-rules"]);
    assert_eq!(merge, serde_yaml_ng::from_str::<Mapping>("{rules: [x], mode: rule}")?);
    assert!(take_retired_keys(&mut merge).is_empty());
    Ok(())
}

#[test]
fn test_merge() -> Result<(), serde_yaml_ng::Error> {
    let merge = r"
    prepend-rules:
      - prepend
      - 1123123
    append-rules:
      - append
    prepend-proxies:
      - 9999
    append-proxies:
      - 1111
    rules:
      - replace
    proxy-groups: 
      - 123781923810
    tun:
      enable: true
    dns:
      enable: true
      nameserver-policy:
        new.example: 1.1.1.1
      fallback-filter:
        geoip: false
    hosts:
      new.example: 192.0.2.2
  ";

    let config = r"
    rules:
      - aaaaa
    script1: test
    tun:
      mtu: 1500
    dns:
      nameserver: [9.9.9.9]
      nameserver-policy:
        old.example: 8.8.8.8
      fallback-filter:
        geoip: true
        domain: [old.example]
    hosts:
      old.example: 192.0.2.1
  ";

    let merge = serde_yaml_ng::from_str::<Mapping>(merge)?;
    let config = serde_yaml_ng::from_str::<Mapping>(config)?;

    let result = use_merge(merge.clone(), config);
    assert_eq!(result["dns"]["nameserver-policy"], merge["dns"]["nameserver-policy"]);
    assert_eq!(result["dns"]["fallback-filter"], merge["dns"]["fallback-filter"]);
    assert_eq!(result["hosts"], merge["hosts"]);
    assert_eq!(result["dns"]["nameserver"], serde_yaml_ng::to_value(["9.9.9.9"])?);
    assert_eq!(result["tun"]["mtu"], Value::from(1500));
    assert_eq!(result["rules"], merge["rules"]);
    assert_eq!(result["script1"], Value::from("test"));

    let cleared = serde_yaml_ng::from_str::<Mapping>(
        "dns: {enable: false, nameserver-policy: {}, fallback-filter: {}, nameserver: []}\nhosts: {}",
    )?;
    let result = use_merge(cleared.clone(), result);
    assert_eq!(result["dns"], cleared["dns"]);
    assert_eq!(result["hosts"], cleared["hosts"]);

    Ok(())
}
