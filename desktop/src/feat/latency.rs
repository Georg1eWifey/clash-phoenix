//! Node latency checks shared by the pages and the tray.

use crate::{
    config::{Config, IVerge},
    core::handle::Handle,
};
use anyhow::Result;
use futures::{StreamExt as _, stream::FuturesUnordered};
use parking_lot::Mutex;
use phoenix_mihomo::models::{Proxies, Proxy, ProxyProviders, VehicleType};
use phoenix_mihomo::proxy_view::{ProxyGroupView, ProxyMemberRef, ProxyNodeSource, ProxyViewV1};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const DEFAULT_URL: &str = "http://cp.cloudflare.com/generate_204";
pub const DEFAULT_TIMEOUT_MS: u32 = 10_000;
pub const DEFAULT_CONCURRENCY: u16 = 32;
pub const MIN_CONCURRENCY: u16 = 1;
pub const MAX_CONCURRENCY: u16 = 128;
pub const IMPLAUSIBLE_DELAY_MS: u32 = 100_000;

/// The first checks of a batch start spread over this time, so they do not all resolve at once.
const RAMP: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Delay(u32),
    Timeout,
    Failed,
}

impl Probe {
    pub const fn from_delay(ms: u32, timeout_ms: u32) -> Self {
        if ms > IMPLAUSIBLE_DELAY_MS {
            Self::Failed
        } else if ms == 0 || ms >= timeout_ms {
            Self::Timeout
        } else {
            Self::Delay(ms)
        }
    }
}

/// A node as the app tells it apart. Its name alone can be that of several nodes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub name: String,
    pub provider: Option<String>,
}

pub fn is_valid_url(raw: &str) -> bool {
    url::Url::parse(raw.trim()).is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
}

pub fn default_url(verge: &IVerge) -> String {
    verge
        .default_latency_test
        .as_deref()
        .map(str::trim)
        .filter(|url| is_valid_url(url))
        .unwrap_or(DEFAULT_URL)
        .to_owned()
}

pub fn timeout_ms(verge: &IVerge) -> u32 {
    verge
        .default_latency_timeout
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_TIMEOUT_MS)
}

pub fn concurrency(verge: &IVerge) -> usize {
    verge
        .latency_concurrency
        .unwrap_or(DEFAULT_CONCURRENCY)
        .clamp(MIN_CONCURRENCY, MAX_CONCURRENCY)
        .into()
}

/// Steers a running batch from outside.
#[derive(Debug, Default)]
pub struct BatchControl {
    cancelled: AtomicBool,
    skipped: Mutex<HashSet<Target>>,
}

impl BatchControl {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Leaves a node to someone else, who already checks it or has its result.
    pub fn skip(&self, node: Target) {
        self.skipped.lock().insert(node);
    }

    pub fn skips(&self, node: &Target) -> bool {
        self.skipped.lock().contains(node)
    }
}

async fn attempt(target: &Target, test_url: &str, timeout_ms: u32) -> Probe {
    let mihomo = Handle::mihomo();
    let deadline = Duration::from_millis(u64::from(timeout_ms).saturating_add(500));
    let response = tokio::time::timeout(deadline, async {
        match target.provider.as_deref() {
            Some(provider) => {
                mihomo
                    .healthcheck_node_in_provider(provider, &target.name, test_url, timeout_ms)
                    .await
            }
            None => mihomo.delay_proxy_by_name(&target.name, test_url, timeout_ms).await,
        }
    })
    .await;
    match response {
        Ok(Ok(proxy)) => Probe::from_delay(proxy.delay, timeout_ms),
        Ok(Err(_)) => Probe::Failed,
        Err(_) => Probe::Timeout,
    }
}

/// Checks a single node, retrying once on timeout to absorb transient core spikes.
pub async fn measure(target: &Target, test_url: &str, timeout_ms: u32) -> Probe {
    match attempt(target, test_url, timeout_ms).await {
        Probe::Timeout => attempt(target, test_url, timeout_ms).await,
        probe => probe,
    }
}

/// Sends one message for each target, without a result for the skipped ones.
pub async fn measure_all(
    targets: Vec<Target>,
    test_url: String,
    timeout_ms: u32,
    concurrency: usize,
    control: &BatchControl,
    tx: async_channel::Sender<(Target, Option<Probe>)>,
) {
    run_batch(targets, concurrency, control, &tx, |target| {
        let test_url = &test_url;
        async move {
            let probe = attempt(&target, test_url, timeout_ms).await;
            (target, probe)
        }
    })
    .await;
}

/// Each timed-out node gets one retry. A retry frees its slot, so dead nodes do not halve the
/// throughput, while the batch stays within twice its concurrency.
async fn run_batch<F>(
    targets: Vec<Target>,
    concurrency: usize,
    control: &BatchControl,
    tx: &async_channel::Sender<(Target, Option<Probe>)>,
    attempt: impl Fn(Target) -> F + Sync,
) where
    F: Future<Output = (Target, Probe)> + Send,
{
    let concurrency = concurrency.max(1);
    let probe = |target: Target, wait: Duration, retried: bool| {
        let attempt = &attempt;
        async move {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            if control.is_cancelled() {
                return None;
            }
            if control.skips(&target) {
                return Some((target, None, retried));
            }
            let (target, probe) = attempt(target).await;
            Some((target, Some(probe), retried))
        }
    };
    let mut queue = targets.into_iter().enumerate();
    let mut running = FuturesUnordered::new();
    let mut retries = 0_usize;
    loop {
        while running.len() - retries.min(concurrency) < concurrency
            && let Some((index, target)) = queue.next()
        {
            let wait = if index < concurrency {
                RAMP.mul_f64(index as f64 / concurrency as f64)
            } else {
                Duration::ZERO
            };
            running.push(probe(target, wait, false));
        }
        let Some(Some((target, result, retried))) = running.next().await else {
            return;
        };
        retries -= usize::from(retried);
        if control.is_cancelled() {
            return;
        }
        // The node may have been taken over while its check was running.
        let result = result.filter(|_| !control.skips(&target));
        if result == Some(Probe::Timeout) && !retried {
            retries += 1;
            running.push(probe(target, Duration::ZERO, true));
        } else if tx.send((target, result)).await.is_err() {
            return;
        }
    }
}

/// Built-in policies, which no check can measure, and chains that are not connected.
fn is_testable(name: &str, proxy_type: &str) -> bool {
    proxy_type != "Chain" && !matches!(name, "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE")
}

/// The distinct members of `groups`, collected by the address each group tests with.
fn nodes_by_url<'a>(
    view: &ProxyViewV1,
    groups: impl Iterator<Item = &'a ProxyGroupView>,
    fallback_url: &str,
) -> Vec<(String, Vec<Target>)> {
    let mut seen = HashSet::new();
    let mut seen_groups = HashSet::new();
    let mut batches: Vec<(String, Vec<Target>)> = Vec::new();
    for group in groups {
        let url = group
            .test_url
            .as_deref()
            .map(str::trim)
            .filter(|url| is_valid_url(url))
            .unwrap_or(fallback_url);
        for member in &group.members {
            let provider = match member {
                ProxyMemberRef::Group { name } if seen_groups.insert(name) => None,
                ProxyMemberRef::Node { name, record_id } => match view.records.get(record_id) {
                    Some(node) if is_testable(name, &node.proxy_type) && seen.insert(*record_id) => {
                        match &node.source {
                            ProxyNodeSource::Provider { provider_name, .. } => Some(provider_name.to_string()),
                            ProxyNodeSource::Core { .. } => None,
                        }
                    }
                    _ => continue,
                },
                _ => continue,
            };
            let target = Target {
                name: member.name().to_string(),
                provider,
            };
            match batches.iter_mut().find(|(known, _)| known == url) {
                Some((_, targets)) => targets.push(target),
                None => batches.push((url.to_owned(), vec![target])),
            }
        }
    }
    batches
}

/// Adds the nodes of providers, which the core lists apart, so their latest checks can be shown.
/// A name that two providers use stays out, since a group does not tell which one it means.
pub(crate) async fn add_provider_nodes(proxies: &mut Proxies) {
    let known = |name: &String| proxies.proxies.contains_key(name);
    if proxies
        .proxies
        .values()
        .flat_map(|group| group.all.iter().flatten())
        .all(known)
    {
        return;
    }
    if let Ok(providers) = Handle::mihomo().get_proxy_providers().await {
        merge_provider_nodes(proxies, providers);
    }
}

fn merge_provider_nodes(proxies: &mut Proxies, providers: ProxyProviders) {
    let mut nodes: HashMap<String, Option<Proxy>> = HashMap::new();
    for provider in providers.providers.into_values() {
        if provider.vehicle_type == VehicleType::Compatible {
            continue;
        }
        for node in provider.proxies {
            nodes
                .entry(node.name.clone())
                .and_modify(|known| *known = None)
                .or_insert(Some(node));
        }
    }
    for (name, node) in nodes {
        if let Some(node) = node {
            proxies.proxies.entry(name).or_insert(node);
        }
    }
}

/// Checks the nodes of `group`, or of every group the current mode shows. Returns how many
/// answered, and how many were checked. The core remembers the results.
pub async fn check_groups(group: Option<&str>) -> Result<(usize, usize)> {
    let view = super::get_proxy_view().await?;
    let verge = Config::verge().await.data_arc();
    let global = Config::clash()
        .await
        .data_arc()
        .get_mode()
        .is_some_and(|mode| mode == "global");
    let batches = {
        let all = view.global.iter().chain(&view.groups);
        let fallback = default_url(&verge);
        match group {
            Some(name) => nodes_by_url(&view, all.filter(|item| item.name.as_str() == name).take(1), &fallback),
            None if global => nodes_by_url(&view, view.global.iter(), &fallback),
            None => nodes_by_url(
                &view,
                view.groups.iter().filter(|item| item.hidden != Some(true)),
                &fallback,
            ),
        }
    };
    let (timeout, concurrency) = (timeout_ms(&verge), concurrency(&verge));
    let (mut reachable, mut tested) = (0, 0);
    for (url, targets) in batches {
        let (tx, rx) = async_channel::unbounded();
        measure_all(targets, url, timeout, concurrency, &BatchControl::default(), tx).await;
        while let Ok((_, probe)) = rx.try_recv() {
            tested += 1;
            reachable += usize::from(matches!(probe, Some(Probe::Delay(_))));
        }
    }
    Ok((reachable, tested))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const CONCURRENCY: usize = 10;

    fn node(name: &str, provider: Option<&str>) -> Target {
        Target {
            name: name.to_owned(),
            provider: provider.map(str::to_owned),
        }
    }

    fn batch(count: usize) -> Vec<Target> {
        (0..count).map(|index| node(&index.to_string(), None)).collect()
    }

    fn drain(rx: &async_channel::Receiver<(Target, Option<Probe>)>) -> Vec<(usize, Option<Probe>)> {
        let mut results: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|(target, probe)| Some((target.name.parse().ok()?, probe)))
            .collect();
        results.sort_unstable_by_key(|(index, _)| *index);
        results
    }

    #[tokio::test(start_paused = true)]
    async fn timed_out_nodes_retry_once_without_holding_up_the_batch() {
        let (tx, rx) = async_channel::unbounded();
        let (running, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let started = tokio::time::Instant::now();
        run_batch(batch(40), CONCURRENCY, &BatchControl::default(), &tx, |target| {
            let (running, peak) = (&running, &peak);
            async move {
                peak.fetch_max(running.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(10)).await;
                running.fetch_sub(1, Ordering::Relaxed);
                (target, Probe::Timeout)
            }
        })
        .await;

        let results = drain(&rx);
        assert_eq!(results.len(), 40);
        assert!(
            results
                .iter()
                .enumerate()
                .all(|(at, result)| *result == (at, Some(Probe::Timeout)))
        );
        assert_eq!(peak.into_inner(), 2 * CONCURRENCY);
        // Holding a slot for both attempts would take eight rounds.
        assert!(started.elapsed() < Duration::from_secs(52), "{:?}", started.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_stops_the_batch_before_the_next_probe() {
        let (tx, rx) = async_channel::unbounded();
        let control = BatchControl::default();
        run_batch(batch(40), CONCURRENCY, &control, &tx, |target| {
            control.cancel();
            async move { (target, Probe::Delay(5)) }
        })
        .await;
        assert!(rx.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_node_checked_by_hand_is_counted_but_not_measured_again() {
        let (tx, rx) = async_channel::unbounded();
        let control = BatchControl::default();
        let attempts = Mutex::new(Vec::new());
        // Node 1 is taken over while its own check runs, node 30 while it still waits.
        run_batch(batch(40), CONCURRENCY, &control, &tx, |target| {
            attempts.lock().push(target.name.clone());
            let control = &control;
            async move {
                if target.name == "1" {
                    control.skip(node("1", None));
                    control.skip(node("30", None));
                    // Another node of that name is not meant.
                    control.skip(node("5", Some("provider")));
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                (target, Probe::Delay(5))
            }
        })
        .await;

        let results = drain(&rx);
        assert_eq!(results.len(), 40);
        for (index, probe) in results {
            assert_eq!(probe.is_none(), matches!(index, 1 | 30), "node {index}");
        }
        let attempts = attempts.into_inner();
        assert_eq!(attempts.len(), 39);
        assert!(!attempts.iter().any(|name| name == "30"));
    }

    #[tokio::test]
    async fn the_tray_checks_each_node_once_with_the_address_of_its_group() -> Result<()> {
        let proxies = r#"{"proxies":{
            "Auto":{"type":"URLTest","all":["A","B"],"testUrl":"https://auto.example/204"},
            "Pick":{"type":"Selector","all":["Auto","A","C","DIRECT","Idle"],"testUrl":""},
            "A":{"type":"Trojan"},"B":{"type":"Trojan"},"C":{"type":"Trojan"},
            "DIRECT":{"type":"Direct"},"Idle":{"type":"Chain"}
        }}"#;
        let config = serde_yaml_ng::from_str("proxy-groups: [{name: Auto}, {name: Pick}]")?;
        let view = phoenix_mihomo::proxy_view::load_proxy_view(
            Some(&config),
            std::future::ready(Ok(serde_json::from_str(proxies)?)),
            std::future::ready(Ok(serde_json::from_str(r#"{"providers":{}}"#)?)),
        )
        .await?;
        let batches: Vec<(String, Vec<String>)> = nodes_by_url(&view, view.groups.iter(), "https://default.example")
            .into_iter()
            .map(|(url, targets)| (url, targets.into_iter().map(|target| target.name).collect()))
            .collect();
        assert_eq!(
            batches,
            [
                (
                    "https://auto.example/204".to_owned(),
                    vec!["A".to_owned(), "B".to_owned()]
                ),
                (
                    "https://default.example".to_owned(),
                    vec!["Auto".to_owned(), "C".to_owned()]
                ),
            ]
        );
        Ok(())
    }

    #[test]
    fn provider_nodes_are_added_unless_their_name_is_ambiguous() -> Result<()> {
        let mut proxies: Proxies = serde_json::from_str(r#"{"proxies":{"Own":{"type":"Trojan","name":"Own"}}}"#)?;
        let node = |name: &str, delay: u32| serde_json::json!({"name": name, "type": "Trojan", "history": [{"time": "", "delay": delay}]});
        let provider =
            |kind: &str, nodes: &[serde_json::Value]| serde_json::json!({"vehicleType": kind, "proxies": nodes});
        let providers = serde_json::from_value(serde_json::json!({"providers": {
            "a": provider("HTTP", &[node("Only", 7), node("Twin", 8), node("Own", 9)]),
            "b": provider("File", &[node("Twin", 10)]),
            "Pick": provider("Compatible", &[node("Copy", 11)]),
        }}))?;
        merge_provider_nodes(&mut proxies, providers);
        let last = |name: &str| {
            proxies
                .proxies
                .get(name)
                .map(|node| node.history.last().map(|check| check.delay))
        };
        assert_eq!(last("Only"), Some(Some(7)));
        assert_eq!(last("Own"), Some(None));
        assert_eq!((last("Twin"), last("Copy")), (None, None));
        Ok(())
    }

    #[test]
    fn implausible_and_late_delays_are_not_measurements() {
        assert_eq!(Probe::from_delay(80, 5000), Probe::Delay(80));
        assert_eq!(Probe::from_delay(0, 5000), Probe::Timeout);
        assert_eq!(Probe::from_delay(5000, 5000), Probe::Timeout);
        assert_eq!(Probe::from_delay(IMPLAUSIBLE_DELAY_MS + 1, 5000), Probe::Failed);
    }

    #[test]
    fn concurrency_stays_in_range() {
        let with = |value| {
            concurrency(&IVerge {
                latency_concurrency: value,
                ..IVerge::default()
            })
        };
        assert_eq!(with(None), usize::from(DEFAULT_CONCURRENCY));
        assert_eq!(with(Some(0)), 1);
        assert_eq!(with(Some(u16::MAX)), usize::from(MAX_CONCURRENCY));
    }
}
