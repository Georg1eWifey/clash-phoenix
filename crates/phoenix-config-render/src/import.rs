use super::seq::{is_selector_group, proxy_name, use_seq};
use super::{BUILTIN_POLICIES, ImportError, SeqMap, use_merge};
use serde_yaml_ng::{Mapping, Value};
use std::collections::{HashMap, HashSet, hash_map::Entry};

fn names<'a>(profile: &'a Mapping, field: &'static str) -> impl Iterator<Item = &'a str> {
    profile
        .get(field)
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(proxy_name)
}

fn builtin(name: &str) -> bool {
    BUILTIN_POLICIES.contains(&name) || matches!(name, "GLOBAL" | "COMPATIBLE")
}

/// Returns the pasted nodes the profile does not have yet, each under a name that is free there.
/// Exported lists often repeat a name, and in a VMess link it is encoded where nobody can edit it.
pub fn new_nodes(
    profile: &Mapping,
    proxies: &SeqMap,
    groups: &SeqMap,
    nodes: Vec<Mapping>,
) -> Result<Vec<Mapping>, ImportError> {
    let mut used: HashMap<String, Option<Mapping>> = HashMap::new();
    for (field, edits) in [("proxies", proxies), ("proxy-groups", groups)] {
        let items = match profile.get(field) {
            None | Some(Value::Null) => &[][..],
            Some(Value::Sequence(items)) => items,
            Some(_) => return Err(ImportError::InvalidSection(field)),
        };
        // Otherwise a local node can disappear when its saved deletion is applied at runtime.
        used.extend(edits.delete.iter().map(|name| (name.clone(), None)));
        for item in items.iter().chain(&edits.prepend).chain(&edits.append) {
            if let Some(name) = proxy_name(item) {
                used.entry(name.to_owned())
                    .or_insert_with(|| item.as_mapping().cloned());
            }
        }
    }
    let mut added = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        let base = node
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or(ImportError::NameConflict)?
            .to_owned();
        let mut suffix = 1;
        loop {
            let name = if suffix == 1 {
                base.clone()
            } else {
                format!("{base} {suffix}")
            };
            suffix += 1;
            if builtin(&name) {
                continue;
            }
            node.insert("name".into(), name.as_str().into());
            match used.entry(name) {
                Entry::Vacant(entry) => {
                    entry.insert(Some(node.clone()));
                    added.push(node);
                    break;
                }
                Entry::Occupied(entry) if entry.get().as_ref() == Some(&node) => break,
                Entry::Occupied(_) => {}
            }
        }
    }
    if added.is_empty() {
        Err(ImportError::NameConflict)
    } else {
        Ok(added)
    }
}

pub fn add_local_nodes(profile: Mapping, nodes: Vec<Mapping>) -> Mapping {
    let additions = SeqMap {
        append: nodes.into_iter().map(Value::Mapping).collect(),
        ..SeqMap::default()
    };
    let mut profile = use_seq(additions, profile, "proxies");
    ensure_routing(&mut profile);
    profile
}

fn selector_name(used: &HashSet<&str>) -> String {
    let mut name = "PROXY".to_owned();
    let mut suffix = 1;
    while used.contains(name.as_str()) {
        suffix += 1;
        name = format!("PROXY {suffix}");
    }
    name
}

fn selector(name: &str, members: &[Value]) -> Value {
    let mut group = Mapping::new();
    group.insert("name".into(), name.into());
    group.insert("type".into(), "select".into());
    if members.is_empty() {
        group.insert("include-all".into(), true.into());
    } else {
        group.insert("proxies".into(), Value::Sequence(members.to_vec()));
    }
    Value::Mapping(group)
}

/// A proxy-only file needs both a selectable group and a rule that sends traffic there.
pub(super) fn ensure_routing(profile: &mut Mapping) {
    let groups = profile.get("proxy-groups").and_then(Value::as_sequence);
    let policy = if let Some(groups) = groups.filter(|g| !g.is_empty()) {
        let group = groups
            .iter()
            .find(|group| group.as_mapping().is_some_and(is_selector_group))
            .or_else(|| groups.first());
        let Some(name) = group.and_then(proxy_name) else { return };
        name.to_owned()
    } else {
        if profile
            .get("proxy-groups")
            .is_some_and(|v| !v.is_null() && !v.is_sequence())
        {
            return;
        }
        let name = selector_name(&names(profile, "proxies").collect());
        let members: Vec<_> = names(profile, "proxies").map(Value::from).collect();
        let mut group = selector(&name, &members);
        if profile.contains_key("proxy-providers") {
            group["include-all-providers"] = Value::Bool(true);
        }
        profile.insert("proxy-groups".into(), vec![group].into());
        name
    };
    if profile
        .get("rules")
        .is_none_or(|v| v.is_null() || v.as_sequence().is_some_and(Vec::is_empty))
    {
        profile.insert("rules".into(), vec![Value::String(format!("MATCH,{policy}"))].into());
    }
}

/// Copy static routing only. Local sequence edits precede the profile merge, as they do at runtime.
/// The destination gets its own groups and uses its own proxies, including after a remote refresh.
pub fn copy_routing(
    source: Mapping,
    rules: SeqMap,
    groups: SeqMap,
    merge: Mapping,
    destination: &Mapping,
    remote: bool,
) -> Result<Mapping, ImportError> {
    let source = use_seq(rules, source, "rules");
    let source = use_seq(groups, source, "proxy-groups");
    let mut source = use_merge(merge, source);
    let mut routing = Mapping::new();
    let rules = source.remove("rules").ok_or(ImportError::NoRules)?;
    if !rules.as_sequence().is_some_and(|rules| !rules.is_empty()) {
        return Err(ImportError::NoRules);
    }
    routing.insert("rules".into(), rules);
    for key in ["sub-rules", "rule-providers"] {
        if let Some(value) = source.remove(key).filter(|v| !v.is_null()) {
            if !value.is_mapping() {
                return Err(ImportError::InvalidSection(key));
            }
            routing.insert(key.into(), value);
        }
    }
    let nodes: HashSet<&str> = names(destination, "proxies").collect();
    let providers = destination
        .get("proxy-providers")
        .and_then(Value::as_mapping)
        .is_some_and(|p| !p.is_empty());
    if nodes.is_empty() && !providers {
        return Err(ImportError::NoNodes);
    }

    // Static files keep paste order. Dynamic memberships follow replacement downloads.
    let members = if remote || providers {
        Vec::new()
    } else {
        names(destination, "proxies").map(Value::from).collect()
    };
    let Some(Value::Sequence(mut groups)) = source.remove("proxy-groups") else {
        return Err(ImportError::InvalidSection("proxy-groups"));
    };
    let mut policies: HashSet<String> = HashSet::new();
    for group in &groups {
        let name = proxy_name(group).ok_or(ImportError::InvalidSection("proxy-groups"))?;
        // Mihomo allows an explicit GLOBAL selector to override its generated one.
        if name.is_empty()
            || (builtin(name) && name != "GLOBAL")
            || nodes.contains(name)
            || !policies.insert(name.to_owned())
        {
            return Err(ImportError::NameConflict);
        }
    }
    // An alias for a directly targeted node must not make its old group membership look nested.
    let mut taken = nodes;
    taken.extend(policies.iter().map(String::as_str));
    let aliases: Vec<_> = rule_targets(&routing)
        .filter(|name| !builtin(name) && taken.insert(name))
        .map(|name| selector(name, &members))
        .collect();
    let pool_name = selector_name(&taken);
    let mut needs_pool = groups.is_empty() && aliases.is_empty();
    for group in &mut groups {
        let group = group
            .as_mapping_mut()
            .ok_or(ImportError::InvalidSection("proxy-groups"))?;
        needs_pool |= rebind_members(group, &policies, &members, &pool_name);
    }
    groups.extend(aliases);
    if needs_pool {
        groups.push(selector(&pool_name, &members));
    }
    routing.insert("proxy-groups".into(), Value::Sequence(groups));
    Ok(routing)
}

/// Keep nested groups and built-ins in place. A dynamic list normally expands at the end.
/// Use a named selector at the original position when that would promote a later choice (e.g. DIRECT).
fn rebind_members(group: &mut Mapping, policies: &HashSet<String>, nodes: &[Value], pool: &str) -> bool {
    let mut dynamic = group
        .remove("use")
        .and_then(|v| v.as_sequence().map(|items| !items.is_empty()))
        .unwrap_or(false);
    for key in ["include-all", "include-all-providers", "include-all-proxies"] {
        dynamic |= group.remove(key).and_then(|v| v.as_bool()).unwrap_or(false);
    }
    let mut members = match group.remove("proxies") {
        Some(Value::Sequence(members)) => members,
        _ => Vec::new(),
    };
    let mut first = None;
    let mut kept = 0;
    members.retain(|member| {
        let keep = member
            .as_str()
            .is_some_and(|name| builtin(name) || policies.contains(name));
        if keep {
            kept += 1;
        } else {
            first.get_or_insert(kept);
        }
        keep
    });
    let mut needs_pool = false;
    if dynamic || members.is_empty() || first.is_some() {
        for key in ["filter", "exclude-filter", "exclude-type"] {
            group.remove(key);
        }
        let at = first.unwrap_or(members.len());
        if !nodes.is_empty() {
            members.splice(at..at, nodes.iter().cloned());
        } else if at < members.len() {
            members.insert(at, Value::from(pool));
            needs_pool = true;
        } else {
            group.insert("include-all".into(), true.into());
        }
    }
    if !members.is_empty() {
        group.insert("proxies".into(), Value::Sequence(members));
    }
    needs_pool
}

fn rule_targets(routing: &Mapping) -> impl Iterator<Item = &str> {
    let sub_rules = routing
        .get("sub-rules")
        .and_then(Value::as_mapping)
        .into_iter()
        .flat_map(Mapping::values);
    let provider_proxies = routing
        .get("rule-providers")
        .and_then(Value::as_mapping)
        .into_iter()
        .flat_map(Mapping::values)
        .filter_map(|provider| provider.get("proxy").and_then(Value::as_str));
    routing
        .get("rules")
        .into_iter()
        .chain(sub_rules)
        .filter_map(Value::as_sequence)
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|rule| {
            let (kind, rest) = rule.split_once(',')?;
            if kind.trim().eq_ignore_ascii_case("SUB-RULE") {
                return None;
            }
            rest.rsplit(',')
                .map(str::trim)
                .find(|field| !matches!(*field, "" | "no-resolve" | "src"))
        })
        .chain(provider_proxies.filter(|name| !name.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_yaml_ng::from_str;
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn new_profile_has_one_membership_per_node_and_a_working_default_route() -> TestResult {
        let nodes: Vec<Mapping> = from_str("[{name: PROXY}, {name: Second}]")?;
        let result = add_local_nodes(from_str("proxies: []\nproxy-groups: []\nrules: []")?, nodes);
        let group = &result["proxy-groups"][0];
        assert_eq!(result["rules"][0], "MATCH,PROXY 2");
        assert_eq!(group["name"], "PROXY 2");
        assert_eq!(group["type"], "select");
        assert_eq!(group["proxies"], from_str::<Value>("[PROXY, Second]")?);
        assert!(group.get("include-all").is_none());

        let profile: Mapping = from_str("proxy-groups: [{name: All, type: select, include-all: true}]")?;
        let updated = add_local_nodes(profile, from_str("[{name: A}]")?);
        assert!(updated["proxy-groups"][0].get("proxies").is_none());
        assert_eq!(updated["rules"][0], "MATCH,All");

        // The filter would hide A, leaving it out of every group.
        let profile = from_str("proxy-groups: [{name: HK, type: select, include-all: true, filter: HK}]")?;
        let filtered = add_local_nodes(profile, from_str("[{name: A}]")?);
        assert_eq!(filtered["proxy-groups"][0]["proxies"], from_str::<Value>("[A]")?);

        let profile = from_str("proxy-groups: [{name: Auto, type: fallback, proxies: [Main]}]")?;
        let ranked = add_local_nodes(profile, from_str("[{name: A}]")?);
        assert_eq!(ranked["proxy-groups"][0]["proxies"], from_str::<Value>("[Main, A]")?);
        Ok(())
    }

    #[test]
    fn pasted_nodes_get_free_names_and_known_ones_are_skipped() -> TestResult {
        let profile = from_str("proxies: [{name: A}]\nproxy-groups: [{name: B}]")?;
        let proxies = SeqMap {
            append: from_str("[{name: C}]")?,
            ..SeqMap::default()
        };
        let groups = SeqMap {
            prepend: from_str("[{name: D}]")?,
            ..SeqMap::default()
        };
        let paste: Vec<Mapping> = ["A", "B", "C", "D", "DIRECT", "GLOBAL", "new", "new"]
            .iter()
            .enumerate()
            .map(|(port, name)| from_str(&format!("{{name: {name}, port: {port}}}")))
            .collect::<Result<_, _>>()?;
        let added = new_nodes(&profile, &proxies, &groups, paste.clone())?;
        let names: Vec<_> = added.iter().map(|node| node["name"].as_str()).collect();
        assert_eq!(
            names,
            ["A 2", "B 2", "C 2", "D 2", "DIRECT 2", "GLOBAL 2", "new", "new 2"].map(Some)
        );

        // Pasting an updated list again adds only what changed.
        let proxies = SeqMap {
            append: added.into_iter().map(Value::Mapping).chain(proxies.append).collect(),
            ..SeqMap::default()
        };
        assert_eq!(
            new_nodes(&profile, &proxies, &groups, paste.clone()),
            Err(ImportError::NameConflict)
        );
        let extra: Mapping = from_str("{name: new, port: 99}")?;
        let updated = new_nodes(&profile, &proxies, &groups, [paste, vec![extra]].concat())?;
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0]["name"], "new 3");
        Ok(())
    }

    #[test]
    fn rule_copy_preserves_priority_nested_policies_and_provider_dependencies() -> TestResult {
        let source: Mapping = from_str(
            r"
proxies: [{name: Old, password: private}]
proxy-providers: {subscription: {url: private}}
proxy-groups:
  - {name: Main, type: select, proxies: [Auto, Old, DIRECT]}
  - {name: Auto, type: url-test, use: [subscription], filter: Old}
rules: ['DOMAIN,ad.invalid,REJECT', 'SUB-RULE,(NETWORK,TCP),Apps', 'MATCH,Main']
sub-rules: {Apps: ['RULE-SET,sites,Auto,no-resolve', 'MATCH,Old']}
dns: {enable: true}
",
        )?;
        let rules = SeqMap {
            prepend: vec!["DOMAIN,first.invalid,DIRECT".into()],
            delete: vec!["DOMAIN,ad.invalid,REJECT".into()],
            ..SeqMap::default()
        };
        let merge = from_str(
            "rule-providers: {sites: {type: inline, behavior: domain, payload: [example.com]}}\nsecret: private",
        )?;
        let destination = from_str("proxies: [{name: One}, {name: Two}]")?;
        let result = copy_routing(source, rules, SeqMap::default(), merge, &destination, false)?;
        assert_eq!(
            result["rules"],
            from_str::<Value>("['DOMAIN,first.invalid,DIRECT', 'SUB-RULE,(NETWORK,TCP),Apps', 'MATCH,Main']")?
        );
        assert_eq!(result["sub-rules"]["Apps"][0], "RULE-SET,sites,Auto,no-resolve");
        assert_eq!(result["rule-providers"]["sites"]["payload"][0], "example.com");
        assert_eq!(result.len(), 4);
        assert!(!serde_yaml_ng::to_string(&result)?.contains("private"));
        let groups = &result["proxy-groups"];
        assert_eq!(groups[0]["proxies"], from_str::<Value>("[Auto, One, Two, DIRECT]")?);
        assert_eq!(groups[1]["proxies"], from_str::<Value>("[One, Two]")?);
        assert!(groups[1].get("use").is_none() && groups[1].get("filter").is_none());
        assert_eq!(groups[2]["name"], "Old");
        assert_eq!(groups[2]["proxies"], from_str::<Value>("[One, Two]")?);
        Ok(())
    }

    #[test]
    fn copied_remote_groups_follow_refresh_without_promoting_direct() -> TestResult {
        let source =
            from_str("proxy-groups: [{name: PROXY, type: select, proxies: [Old, DIRECT]}]\nrules: ['MATCH,PROXY']")?;
        let destination = from_str("proxies: [{name: Now}]")?;
        let result = copy_routing(
            source,
            SeqMap::default(),
            SeqMap::default(),
            Mapping::new(),
            &destination,
            true,
        )?;
        let groups = &result["proxy-groups"];
        assert_eq!(groups[0]["proxies"], from_str::<Value>("[PROXY 2, DIRECT]")?);
        assert_eq!(groups[1]["name"], "PROXY 2");
        assert_eq!(groups[1]["include-all"], true);
        assert!(!serde_yaml_ng::to_string(groups)?.contains("Now"));
        Ok(())
    }
}
