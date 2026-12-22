use super::model::{DelayValue, Member, MemberEntry};
use crate::core::handle::Handle;
use futures::{StreamExt as _, stream::FuturesUnordered};
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tristr::alias::String as SharedName;

const CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_BATCH_CONCURRENCY: usize = 10;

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

    pub(in crate::ui) fn clear_testing_for_group(&mut self, group: &str) {
        if let Some(items) = self.entries.get_mut(group) {
            items.retain(|_, entry| entry.value != DelayValue::Testing);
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

#[derive(Clone, Debug)]
pub(in crate::ui) struct DelayTarget {
    pub(in crate::ui) member_name: String,
    provider_name: Option<SharedName>,
}

impl DelayTarget {
    pub(in crate::ui) fn of(member: Member<'_>) -> Option<Self> {
        member.supports_delay_check().then(|| Self {
            member_name: member.name.as_str().to_owned(),
            provider_name: member.provider().cloned(),
        })
    }

    pub(in crate::ui) fn from_member(member: &MemberEntry) -> Option<Self> {
        member.testable.then(|| Self {
            member_name: member.name.clone(),
            provider_name: member.provider.clone(),
        })
    }
}

pub(in crate::ui) struct ActiveBatch {
    pub(in crate::ui) run_id: u64,
    pub(in crate::ui) completed: usize,
    pub(in crate::ui) total: usize,
    pub(in crate::ui) cancel: Arc<AtomicBool>,
}

async fn attempt_delay(target: &DelayTarget, test_url: &str, timeout_ms: u32) -> DelayValue {
    let mihomo = Handle::mihomo();
    let deadline = Duration::from_millis(u64::from(timeout_ms).saturating_add(500));
    let response = tokio::time::timeout(deadline, async {
        match target.provider_name.as_deref() {
            Some(provider_name) => {
                mihomo
                    .healthcheck_node_in_provider(provider_name, &target.member_name, test_url, timeout_ms)
                    .await
            }
            None => {
                mihomo
                    .delay_proxy_by_name(&target.member_name, test_url, timeout_ms)
                    .await
            }
        }
    })
    .await;

    match response {
        Ok(Ok(proxy_delay)) => DelayValue::Measured(proxy_delay.delay).normalize(timeout_ms),
        Ok(Err(_)) => DelayValue::Error,
        Err(_) => DelayValue::Timeout,
    }
}

/// Measures latency for a single node, retrying once on timeout to absorb transient core spikes.
pub(in crate::ui) async fn measure_delay(target: &DelayTarget, test_url: &str, timeout_ms: u32) -> DelayValue {
    match attempt_delay(target, test_url, timeout_ms).await {
        DelayValue::Timeout => attempt_delay(target, test_url, timeout_ms).await,
        value => value,
    }
}

pub(in crate::ui) async fn run_batch_delay(
    targets: Vec<DelayTarget>,
    test_url: String,
    timeout_ms: u32,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<(String, DelayValue)>,
) {
    run_batch(targets, &cancel, &tx, |target| {
        let test_url = &test_url;
        async move {
            let value = attempt_delay(&target, test_url, timeout_ms).await;
            (target, value)
        }
    })
    .await;
}

/// Each timed-out node gets one retry. A retry frees its slot, so dead nodes do not halve the
/// throughput, while the batch stays within twice its concurrency.
async fn run_batch<F>(
    targets: Vec<DelayTarget>,
    cancel: &AtomicBool,
    tx: &async_channel::Sender<(String, DelayValue)>,
    attempt: impl Fn(DelayTarget) -> F + Sync,
) where
    F: Future<Output = (DelayTarget, DelayValue)> + Send,
{
    let probe = |target: DelayTarget, wait: Duration, retried: bool| {
        let attempt = &attempt;
        async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
                if cancel.load(Ordering::Acquire) {
                    return None;
                }
            }
            let (target, value) = attempt(target).await;
            Some((target, value, retried))
        }
    };
    let mut queue = targets.into_iter().enumerate();
    let mut running = FuturesUnordered::new();
    let mut retries = 0_usize;
    loop {
        while running.len() - retries.min(MAX_BATCH_CONCURRENCY) < MAX_BATCH_CONCURRENCY
            && let Some((index, target)) = queue.next()
        {
            let stagger = if index < MAX_BATCH_CONCURRENCY {
                index as u64 * 18
            } else {
                0
            };
            running.push(probe(target, Duration::from_millis(stagger), false));
        }
        let Some(Some((target, value, retried))) = running.next().await else {
            return;
        };
        retries -= usize::from(retried);
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if value == DelayValue::Timeout && !retried {
            retries += 1;
            running.push(probe(target, Duration::ZERO, true));
        } else if tx.send((target.member_name, value)).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(count: usize) -> Vec<DelayTarget> {
        (0..count)
            .map(|index| DelayTarget {
                member_name: index.to_string(),
                provider_name: None,
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn timed_out_nodes_retry_once_without_holding_up_the_batch() {
        let (tx, rx) = async_channel::unbounded();
        let (running, peak) = (
            std::sync::atomic::AtomicUsize::new(0),
            std::sync::atomic::AtomicUsize::new(0),
        );
        let started = tokio::time::Instant::now();
        run_batch(batch(40), &AtomicBool::new(false), &tx, |target| {
            let (running, peak) = (&running, &peak);
            async move {
                peak.fetch_max(running.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(10)).await;
                running.fetch_sub(1, Ordering::Relaxed);
                (target, DelayValue::Timeout)
            }
        })
        .await;
        drop(tx);

        let mut names: Vec<usize> = Vec::new();
        while let Ok((name, value)) = rx.try_recv() {
            assert_eq!(value, DelayValue::Timeout);
            names.extend(name.parse::<usize>());
        }
        names.sort_unstable();
        assert_eq!(names, (0..40).collect::<Vec<_>>());
        assert_eq!(peak.into_inner(), 2 * MAX_BATCH_CONCURRENCY);
        // Holding a slot for both attempts would take eight rounds.
        assert!(started.elapsed() < Duration::from_secs(52), "{:?}", started.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_stops_the_batch_before_the_next_probe() {
        let (tx, rx) = async_channel::unbounded();
        let cancel = AtomicBool::new(false);
        run_batch(batch(40), &cancel, &tx, |target| {
            cancel.store(true, Ordering::Release);
            async move { (target, DelayValue::Measured(5)) }
        })
        .await;
        assert!(rx.is_empty());
    }
}
