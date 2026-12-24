//! Measures the download speed of one node, without changing any selection the user made.

use super::latency::{self, Target};
use crate::{config::Config, core::handle::Handle};
use anyhow::{Context as _, Result};
use phoenix_config_render::{SPEED_TEST_GROUP, SpeedTestListener, speed_test_provider_group};
use phoenix_logging::{Type, logging};
use phoenix_mihomo::models::{Proxies, Proxy};
use std::{collections::HashSet, net::TcpListener, sync::LazyLock, time::Duration};
use tokio::{sync::Mutex, time::Instant};

pub const DEFAULT_URL: &str = "https://speed.cloudflare.com/__down?bytes=52428800";

const MAX_BYTES: u64 = 50 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(8);
/// A node that delivers nothing for this long is given up on.
const PATIENCE: Duration = Duration::from_secs(10);
const REPORT_EVERY: Duration = Duration::from_millis(250);
/// Connections speed up over their first moments, which would hide what a fast node can do.
const WARM_UP: Duration = Duration::from_secs(1);

/// One port and password for as long as the app runs, so generated configs stay comparable.
static LISTENER: LazyLock<Option<SpeedTestListener>> = LazyLock::new(|| {
    let reserve = || -> Result<SpeedTestListener> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret)?;
        Ok(SpeedTestListener {
            port: TcpListener::bind("127.0.0.1:0")?.local_addr()?.port(),
            username: "phoenix".to_owned(),
            password: secret.iter().map(|byte| format!("{byte:02x}")).collect(),
        })
    };
    reserve()
        .inspect_err(|error| logging!(warn, Type::Config, "no port for the node speed test: {error:#}"))
        .ok()
});

/// Two tests at once would share the bandwidth, and only one group receives the downloads.
static TURN: Mutex<()> = Mutex::const_new(());

pub(crate) fn listener() -> Option<SpeedTestListener> {
    LISTENER.clone()
}

/// A profile may have a group of that name itself. Only the one added here is hidden.
fn is_own(group: &Proxy) -> bool {
    group.hidden == Some(true)
}

/// Keeps the groups behind the listener out of everything the user sees or picks from.
pub(crate) fn hide_groups(proxies: &mut Proxies) {
    let Some(own) = proxies.proxies.get(SPEED_TEST_GROUP).filter(|group| is_own(group)) else {
        return;
    };
    let providers = speed_test_provider_group("");
    let own: HashSet<String> = own
        .all
        .iter()
        .flatten()
        .filter(|name| name.starts_with(&providers))
        .cloned()
        .chain([SPEED_TEST_GROUP.to_owned()])
        .collect();
    proxies.proxies.retain(|name, _| !own.contains(name));
    for group in proxies.proxies.values_mut() {
        if let Some(members) = &mut group.all {
            members.retain(|name| !own.contains(name));
        }
    }
}

async fn select(group: &str, member: &str) -> Result<()> {
    Handle::mihomo()
        .select_node_for_group(group, member)
        .await
        .context("the core is not ready for speed tests")
}

#[derive(Default)]
struct Meter {
    received: u64,
    /// When the warm-up ended, and what had arrived by then.
    warm: Option<(Duration, u64)>,
}

impl Meter {
    const fn add(&mut self, bytes: u64, elapsed: Duration) {
        self.received = self.received.saturating_add(bytes);
        if self.warm.is_none() && elapsed.as_millis() >= WARM_UP.as_millis() {
            self.warm = Some((elapsed, self.received));
        }
    }

    /// Bytes per second. Leaves the warm-up out once there is as much time to measure after it.
    fn speed(&self, elapsed: Duration) -> u64 {
        let (time, bytes) = match self.warm {
            Some((start, before)) if elapsed >= start + WARM_UP => (elapsed - start, self.received - before),
            _ => (elapsed, self.received),
        };
        let seconds = time.as_secs_f64();
        if seconds > 0. {
            (bytes as f64 / seconds) as u64
        } else {
            0
        }
    }
}

/// Downloads through `node` and returns its speed in bytes per second. `progress` receives the
/// speed so far. Dropping the future stops the download.
pub async fn run(node: &Target, progress: impl Fn(u64) + Send) -> Result<u64> {
    let listener = listener().context("no local port is free for the speed test")?;
    let url = Config::verge()
        .await
        .data_arc()
        .speed_test_url
        .as_deref()
        .map(str::trim)
        .filter(|url| latency::is_valid_url(url))
        .unwrap_or(DEFAULT_URL)
        .to_owned();

    let _turn = TURN.lock().await;
    let group = Handle::mihomo()
        .get_proxy_by_name(SPEED_TEST_GROUP)
        .await
        .context("the core is not ready for speed tests")?;
    anyhow::ensure!(is_own(&group), "the profile already uses the name {SPEED_TEST_GROUP}");
    if let Some(provider) = &node.provider {
        let group = speed_test_provider_group(provider);
        select(&group, &node.name).await?;
        select(SPEED_TEST_GROUP, &group).await?;
    } else {
        select(SPEED_TEST_GROUP, &node.name).await?;
    }
    let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{}", listener.port))?
        .basic_auth(&listener.username, &listener.password);
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .no_gzip()
        .user_agent(concat!("Clash-Phoenix/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut response = tokio::time::timeout(PATIENCE, client.get(url).send())
        .await
        .context("the node did not answer in time")??
        .error_for_status()?;

    let started = Instant::now();
    let mut meter = Meter::default();
    let mut reported = Duration::ZERO;
    while started.elapsed() < MAX_TIME && meter.received < MAX_BYTES {
        let Some(chunk) = tokio::time::timeout(PATIENCE, response.chunk())
            .await
            .context("the download stalled")??
        else {
            break;
        };
        let elapsed = started.elapsed();
        meter.add(chunk.len() as u64, elapsed);
        if elapsed.saturating_sub(reported) >= REPORT_EVERY {
            reported = elapsed;
            progress(meter.speed(elapsed));
        }
    }
    anyhow::ensure!(meter.received > 0, "the speed test file is empty");
    Ok(meter.speed(started.elapsed()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warm_up_does_not_count_once_the_test_ran_long_enough() {
        let mut meter = Meter::default();
        // A slow first second, then 10 MB/s.
        meter.add(1_000, Duration::from_millis(500));
        meter.add(1_000, Duration::from_millis(1_000));
        assert_eq!(meter.speed(Duration::from_millis(1_000)), 2_000);
        for tenth in 1..=20 {
            meter.add(1_000_000, Duration::from_millis(1_000 + tenth * 100));
        }
        assert_eq!(meter.speed(Duration::from_millis(3_000)), 10_000_000);
    }

    #[test]
    fn a_download_that_ends_early_counts_whole() {
        let mut meter = Meter::default();
        meter.add(500_000, Duration::from_millis(250));
        assert_eq!(meter.speed(Duration::from_millis(500)), 1_000_000);
        assert_eq!(Meter::default().speed(Duration::ZERO), 0);
    }

    #[test]
    fn the_listener_groups_are_hidden_everywhere() -> Result<()> {
        let mut proxies: Proxies = serde_json::from_str(
            r#"{"proxies":{
                "GLOBAL":{"type":"Selector","all":["DIRECT","A","phoenix-speed-test: x","phoenix-speed-test"]},
                "phoenix-speed-test":{"type":"Selector","all":["DIRECT","phoenix-speed-test: x","A"],"hidden":true},
                "phoenix-speed-test: x":{"type":"Selector","all":["B"],"hidden":true},
                "A":{"type":"Trojan"}
            }}"#,
        )?;
        hide_groups(&mut proxies);
        assert_eq!(proxies.proxies.len(), 2);
        let global = proxies.proxies.get("GLOBAL").and_then(|group| group.all.as_deref());
        assert_eq!(global, Some(["DIRECT".to_owned(), "A".to_owned()].as_slice()));

        let theirs = r#"{"proxies":{"phoenix-speed-test":{"type":"Selector","all":["A"],"hidden":false}}}"#;
        let mut proxies: Proxies = serde_json::from_str(theirs)?;
        hide_groups(&mut proxies);
        assert!(proxies.proxies.contains_key(SPEED_TEST_GROUP));
        Ok(())
    }
}
