use super::model::{DelayValue, Member, MemberEntry};
use crate::feat::latency::{BatchControl, Target};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tristr::alias::String as SharedName;

const CACHE_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug)]
struct DelayEntry {
    value: DelayValue,
    updated_at: Instant,
}

/// Delays by the provider of the node, empty for nodes of the config, and then by its name.
type GroupEntries = HashMap<SharedName, HashMap<SharedName, DelayEntry>>;

#[derive(Default)]
pub(in crate::ui) struct DelayStore {
    entries: HashMap<String, GroupEntries>,
}

impl DelayStore {
    pub(in crate::ui) fn group(&self, group: &str, timeout_ms: u32) -> GroupDelays<'_> {
        GroupDelays {
            entries: self.entries.get(group),
            now: Instant::now(),
            timeout_ms,
        }
    }

    pub(in crate::ui) fn set(&mut self, group: &str, node: &Target, value: DelayValue) {
        let entry = DelayEntry {
            value,
            updated_at: Instant::now(),
        };
        self.entries
            .entry(group.to_owned())
            .or_default()
            .entry(node.provider.as_deref().unwrap_or_default().into())
            .or_default()
            .insert(node.name.as_str().into(), entry);
    }

    pub(in crate::ui) fn mark_testing<'a>(&mut self, group: &str, members: impl Iterator<Item = Member<'a>>) {
        let entry = DelayEntry {
            value: DelayValue::Testing,
            updated_at: Instant::now(),
        };
        let items = self.entries.entry(group.to_owned()).or_default();
        for member in members {
            items
                .entry(member.provider().cloned().unwrap_or_default())
                .or_default()
                .insert(member.name.clone(), entry);
        }
    }

    /// Drops the unfinished checks of a batch. `keep` picks the ones that run on their own, by the
    /// provider and name of the node.
    pub(in crate::ui) fn clear_testing_for_group(&mut self, group: &str, keep: impl Fn(&str, &str) -> bool) {
        for (provider, nodes) in self.entries.get_mut(group).into_iter().flatten() {
            nodes.retain(|name, entry| entry.value != DelayValue::Testing || keep(provider, name));
        }
    }

    pub(in crate::ui) fn clear_all_testing(&mut self) {
        self.entries.retain(|_, items| {
            items.retain(|_, nodes| {
                nodes.retain(|_, entry| entry.value != DelayValue::Testing && entry.updated_at.elapsed() <= CACHE_TTL);
                !nodes.is_empty()
            });
            !items.is_empty()
        });
    }
}

/// One group's delays as of a single instant, so entries cannot expire halfway through a sort.
#[derive(Clone, Copy)]
pub(in crate::ui) struct GroupDelays<'a> {
    entries: Option<&'a GroupEntries>,
    now: Instant,
    pub(in crate::ui) timeout_ms: u32,
}

impl GroupDelays<'_> {
    pub(in crate::ui) fn of(&self, member: Member<'_>) -> DelayValue {
        if member.is_unresolved() || member.is_idle_chain() {
            return DelayValue::Untested;
        }
        let provider = member.provider().map(|name| name.as_str());
        self.node(member.name, provider, member.last_delay())
    }

    pub(in crate::ui) fn node(&self, name: &str, provider: Option<&str>, history_delay: Option<u16>) -> DelayValue {
        let measured = self
            .entries
            .and_then(|entries| entries.get(provider.unwrap_or_default())?.get(name))
            .filter(|entry| self.now.saturating_duration_since(entry.updated_at) <= CACHE_TTL);
        measured.map_or_else(
            || {
                history_delay.map_or(DelayValue::Untested, |raw| {
                    DelayValue::from_history_delay(raw, self.timeout_ms)
                })
            },
            |entry| entry.value.normalize(self.timeout_ms),
        )
    }
}

impl Target {
    pub(in crate::ui) fn of(member: Member<'_>) -> Option<Self> {
        member.supports_delay_check().then(|| Self {
            name: member.name.as_str().to_owned(),
            provider: member.provider().map(|name| name.as_str().to_owned()),
        })
    }

    pub(in crate::ui) fn from_member(member: &MemberEntry) -> Option<Self> {
        member.testable.then(|| Self {
            name: member.name.clone(),
            provider: member.provider.as_ref().map(|name| name.as_str().to_owned()),
        })
    }
}

pub(in crate::ui) struct ActiveBatch {
    pub(in crate::ui) run_id: u64,
    pub(in crate::ui) completed: usize,
    pub(in crate::ui) total: usize,
    pub(in crate::ui) control: Arc<BatchControl>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, provider: Option<&str>) -> Target {
        Target {
            name: name.to_owned(),
            provider: provider.map(str::to_owned),
        }
    }

    #[test]
    fn a_finished_batch_leaves_nodes_checked_on_their_own_alone() {
        let mut delays = DelayStore::default();
        for name in ["queued", "by hand"] {
            delays.set("Pick", &node(name, None), DelayValue::Testing);
        }
        delays.set("Pick", &node("by hand", Some("a")), DelayValue::Testing);
        delays.set("Pick", &node("done", None), DelayValue::Measured(40));
        delays.clear_testing_for_group("Pick", |provider, name| provider.is_empty() && name == "by hand");

        let group = delays.group("Pick", 5000);
        assert_eq!(group.node("queued", None, None), DelayValue::Untested);
        assert_eq!(group.node("by hand", None, None), DelayValue::Testing);
        assert_eq!(group.node("by hand", Some("a"), None), DelayValue::Untested);
        assert_eq!(group.node("done", None, None), DelayValue::Measured(40));
    }

    #[test]
    fn nodes_that_share_a_name_keep_their_own_results() {
        let mut delays = DelayStore::default();
        delays.set("Pick", &node("Same", Some("a")), DelayValue::Measured(40));
        delays.set("Pick", &node("Same", Some("b")), DelayValue::Timeout);

        let group = delays.group("Pick", 5000);
        assert_eq!(group.node("Same", Some("a"), None), DelayValue::Measured(40));
        assert_eq!(group.node("Same", Some("b"), None), DelayValue::Timeout);
        assert_eq!(group.node("Same", None, None), DelayValue::Untested);
    }
}
