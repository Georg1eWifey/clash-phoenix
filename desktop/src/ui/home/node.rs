//! Current-node card model: rule entry groups and the selector chain below one of them.

use phoenix_mihomo::proxy_view::{ProxyGroupView, ProxyViewV1};

use crate::ui::proxies::model::{self as pm, MemberEntry};

pub(super) struct Entry {
    pub group: String,
    pub rule_count: usize,
    pub is_default: bool,
}

pub(super) struct Level {
    pub group: String,
    pub current: Option<MemberEntry>,
    pub member_count: usize,
}

fn selectable(group: &ProxyGroupView) -> bool {
    !group.hidden.unwrap_or(false) && pm::is_selectable_group_type(group.proxy_type.as_str())
}

/// Groups that rules route to, or every selectable group when no rule names one.
pub(super) fn entries(view: &ProxyViewV1, rules: &crate::ui::rules::RuleBook) -> Vec<Entry> {
    let counts = &rules.counts;
    let match_target = rules.default.as_deref();
    // The view keeps GLOBAL out of `groups`, yet rules may name it.
    let routed: Vec<Entry> = view
        .groups
        .iter()
        .chain(view.global.iter())
        .filter(|g| selectable(g))
        .filter_map(|g| {
            counts.get(g.name.as_str()).map(|&rule_count| Entry {
                group: g.name.to_string(),
                rule_count,
                is_default: Some(g.name.as_str()) == match_target,
            })
        })
        .collect();
    if !routed.is_empty() {
        return routed;
    }
    view.groups
        .iter()
        .filter(|g| selectable(g))
        .map(|g| Entry {
            group: g.name.to_string(),
            rule_count: 0,
            is_default: false,
        })
        .collect()
}

/// The saved choice when it is still an entry, else the MATCH target, else the busiest group.
pub(super) fn default_entry<'a>(entries: &'a [Entry], saved: Option<&str>) -> Option<&'a Entry> {
    saved
        .and_then(|name| entries.iter().find(|e| e.group == name))
        .or_else(|| entries.iter().find(|e| e.is_default))
        .or_else(|| {
            entries
                .iter()
                .reduce(|most, e| if most.rule_count >= e.rule_count { most } else { e })
        })
}

/// Follow each group's current member while it is another selectable group.
pub(super) fn chain(view: &ProxyViewV1, entry: &str) -> Vec<Level> {
    let mut levels: Vec<Level> = Vec::new();
    let mut next = pm::find_group(view, entry);
    while let Some(group) = next {
        if levels.iter().any(|level| level.group == group.name.as_str()) {
            break;
        }
        let current = pm::current_member(view, group);
        // A load-balance member has no single active node, so the chain ends on it.
        next = current
            .as_ref()
            .filter(|m| m.is_group() && pm::is_selectable_group_type(&m.proxy_type))
            .and_then(|m| pm::find_group(view, &m.name));
        levels.push(Level {
            group: group.name.to_string(),
            current,
            member_count: group.members.len(),
        });
    }
    levels
}

pub(super) fn direct(view: &ProxyViewV1) -> Vec<Level> {
    let Some(node) = view.direct.as_ref().and_then(|id| view.records.get(id.as_str())) else {
        return Vec::new();
    };
    let entry = pm::node_entry(0, node.name.to_string(), node);
    vec![Level {
        group: "DIRECT".into(),
        current: Some(entry),
        member_count: 0,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(group: &str, rule_count: usize, is_default: bool) -> Entry {
        Entry {
            group: group.into(),
            rule_count,
            is_default,
        }
    }

    #[test]
    fn default_entry_prefers_saved_then_match_then_busiest() {
        let list = [entry("A", 3, false), entry("B", 1, true), entry("C", 9, false)];
        assert_eq!(default_entry(&list, Some("C")).map(|e| e.group.as_str()), Some("C"));
        assert_eq!(default_entry(&list, Some("gone")).map(|e| e.group.as_str()), Some("B"));
        let list = [entry("A", 3, false), entry("C", 9, false)];
        assert_eq!(default_entry(&list, None).map(|e| e.group.as_str()), Some("C"));
        assert!(default_entry(&[], None).is_none());
    }
}
