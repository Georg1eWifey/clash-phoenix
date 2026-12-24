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

#[derive(Default)]
pub(in crate::ui) struct DelayStore {
    entries: HashMap<String, HashMap<SharedName, DelayEntry>>,
}

impl DelayStore {
    pub(in crate::ui) fn group(&self, group: &str, timeout_ms: u32) -> GroupDelays<'_> {
        GroupDelays {
            entries: self.entries.get(group),
            now: Instant::now(),
            timeout_ms,
        }
    }

    pub(in crate::ui) fn set(&mut self, group: &str, name: &str, value: DelayValue) {
        let entry = DelayEntry {
            value,
            updated_at: Instant::now(),
        };
        let Some(items) = self.entries.get_mut(group) else {
            self.entries
                .insert(group.to_owned(), HashMap::from([(name.into(), entry)]));
            return;
        };
        if let Some(current) = items.get_mut(name) {
            *current = entry;
        } else {
            items.insert(name.into(), entry);
        }
    }

    pub(in crate::ui) fn mark_testing<'a>(&mut self, group: &str, members: impl Iterator<Item = Member<'a>>) {
        let entry = DelayEntry {
            value: DelayValue::Testing,
            updated_at: Instant::now(),
        };
        self.entries
            .entry(group.to_owned())
            .or_default()
            .extend(members.map(|member| (member.name.clone(), entry)));
    }

    /// Drops the unfinished checks of a batch. `keep` names the nodes that are checked on their own.
    pub(in crate::ui) fn clear_testing_for_group(&mut self, group: &str, keep: impl Fn(&str) -> bool) {
        if let Some(items) = self.entries.get_mut(group) {
            items.retain(|name, entry| entry.value != DelayValue::Testing || keep(name));
        }
    }

    pub(in crate::ui) fn clear_all_testing(&mut self) {
        self.entries.retain(|_, items| {
            items.retain(|_, entry| entry.value != DelayValue::Testing && entry.updated_at.elapsed() <= CACHE_TTL);
            !items.is_empty()
        });
    }
}

/// One group's delays as of a single instant, so entries cannot expire halfway through a sort.
#[derive(Clone, Copy)]
pub(in crate::ui) struct GroupDelays<'a> {
    entries: Option<&'a HashMap<SharedName, DelayEntry>>,
    now: Instant,
    pub(in crate::ui) timeout_ms: u32,
}

impl GroupDelays<'_> {
    pub(in crate::ui) fn of(&self, member: Member<'_>) -> DelayValue {
        if member.is_unresolved() || member.is_idle_chain() {
            return DelayValue::Untested;
        }
        self.named(member.name, member.last_delay())
    }

    pub(in crate::ui) fn named(&self, name: &str, history_delay: Option<u16>) -> DelayValue {
        let measured = self
            .entries
            .and_then(|entries| entries.get(name))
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

    #[test]
    fn a_finished_batch_leaves_nodes_checked_on_their_own_alone() {
        let mut delays = DelayStore::default();
        for name in ["queued", "by hand"] {
            delays.set("Pick", name, DelayValue::Testing);
        }
        delays.set("Pick", "done", DelayValue::Measured(40));
        delays.clear_testing_for_group("Pick", |name| name == "by hand");

        let group = delays.group("Pick", 5000);
        assert_eq!(group.named("queued", None), DelayValue::Untested);
        assert_eq!(group.named("by hand", None), DelayValue::Testing);
        assert_eq!(group.named("done", None), DelayValue::Measured(40));
    }
}
