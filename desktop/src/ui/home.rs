//! Home dashboard: the original card grid of profile, current node, network, proxy mode,
//! traffic, website tests, IP, Clash and system information.

mod cards;
mod node;
mod traffic;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use phoenix_mihomo::proxy_view::ProxyViewV1;
use serde_json::Value;

use super::{
    Page, Snapshot,
    kit::{self, error, notice, run},
    locale::t,
    network_settings::{Snapshot as NetworkSnapshot, SystemProxySummary},
    pane::Pane,
    preferences::{TestSite, test_sites},
    proxies::model::{self as pm, DelayValue, MemberEntry},
    rules::{RuleBook, RuleSource},
    streams::{Meter, Sampled},
};
use crate::{
    config::IVerge,
    core::{handle::Handle, updater::SilentUpdater},
    desktop, feat,
    feat::latency::{self, BatchControl},
};
use traffic::Traffic;

const IP_REFRESH: Duration = Duration::from_secs(300);
const PRESET: [&str; 2] = ["DIRECT", "REJECT"];

fn visible(config: &IVerge, name: &str) -> bool {
    let fallback = name != "info";
    config
        .home_cards
        .as_ref()
        .and_then(|v| v.get(name))
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

#[derive(Default)]
struct CoreInfo {
    version: String,
    rules: Arc<RuleBook>,
    view: Option<Arc<ProxyViewV1>>,
    revision: u64,
    entries: Vec<node::Entry>,
    proxy: SystemProxySummary,
    loaded: bool,
}

struct LoadedInfo {
    version: String,
    rules: Arc<RuleBook>,
    view: Option<Arc<ProxyViewV1>>,
    proxy: SystemProxySummary,
}

#[derive(Debug, PartialEq, Eq)]
enum LoadDecision {
    Ignore,
    Retry,
    Apply,
}

fn load_decision(
    seq: u64,
    current: u64,
    source: &super::ProxySource,
    read: &super::proxy_source::ProxyRead,
) -> LoadDecision {
    if seq != current {
        LoadDecision::Ignore
    } else if source.accepts(read) {
        LoadDecision::Apply
    } else {
        LoadDecision::Retry
    }
}

async fn load_info(source: RuleSource, proxies: super::proxy_source::ProxyRead) -> LoadedInfo {
    let api = Handle::mihomo();
    let (version, rules, view, proxy) = tokio::join!(
        api.get_version(),
        source.load(),
        proxies.load(),
        NetworkSnapshot::system_proxy_summary()
    );
    let rules = rules.unwrap_or_default();
    LoadedInfo {
        version: version.map_or_else(|_| String::new(), |v| v.version),
        rules,
        view: view.ok(),
        proxy,
    }
}

use super::state::Preference;
use pm::SortKind as Sort;

const TUN_TAB: Preference<bool> = Preference::new("home.tunTab");
const SORT: Preference<Sort> = Preference::new("home.nodeSort");
const PICKED: Preference<HashMap<String, String>> = Preference::new("home.ruleTargets");
const AUTO_IP: Preference<bool> = Preference::new("home.autoIp");

type CardPair = (&'static str, Option<&'static str>);

#[derive(Default)]
struct Heartbeat {
    last: Option<Instant>,
}

impl Heartbeat {
    // A missing traffic frame must not stop the clock or the five-minute IP check.
    fn advance(&mut self, now: Instant, sample: bool) -> bool {
        if !sample
            && self
                .last
                .is_some_and(|last| now.duration_since(last) < Duration::from_millis(1500))
        {
            return false;
        }
        if sample {
            self.last = Some(now);
        }
        true
    }
}

fn ip_due(elapsed: Option<Duration>, automatic: bool, loading: bool) -> bool {
    automatic && !loading && elapsed.is_some_and(|age| age >= IP_REFRESH)
}

pub(super) struct Home {
    header: Pane<Self>,
    rows: HashMap<CardPair, Pane<Self>>,
    heartbeat: Heartbeat,
    snapshot: Snapshot,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    traffic: Entity<Traffic>,
    info: CoreInfo,
    rules: RuleSource,
    proxy_source: super::ProxySource,
    generation: u64,
    active: bool,
    mutation: bool,
    /// The network card tab: `false` for system proxy, `true` for TUN.
    tun_tab: bool,
    /// Entry group picked on the current-node card, per profile.
    picked: HashMap<String, String>,
    sort: Sort,
    delays: HashMap<String, HashMap<latency::Target, DelayValue>>,
    batch: Option<Arc<BatchControl>>,
    auto_delay: Option<Task<()>>,
    sites: Vec<TestSite>,
    timings: HashMap<String, Option<u32>>,
    icons: HashMap<String, gpui::ImageSource>,
    ip: Option<IpInfo>,
    ip_error: Option<String>,
    ip_loading: bool,
    show_ip: bool,
    auto_ip: bool,
    updating_profile: bool,
    restarting: bool,
    checking_update: bool,
    last_update_check: Option<String>,
    cards_draft: Option<serde_json::Map<String, Value>>,
    ticker: Option<Task<()>>,
    os: String,
}

impl Home {
    pub(super) fn new(
        snapshot: Snapshot,
        meter: Entity<Meter>,
        proxy_source: super::ProxySource,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&meter, |home, _, _: &Sampled, cx| home.tick(true, cx))
            .detach();
        cx.observe_self(|home, cx| {
            home.header.repaint(cx);
            for pane in home.rows.values() {
                pane.invalidate(cx);
            }
        })
        .detach();
        let traffic = cx.new(|cx| Traffic::new(meter, cx));
        Self {
            snapshot,
            scroll: ScrollHandle::new(),
            wheel: Default::default(),
            traffic,
            header: Pane::new(cx, |_, _, cx| {
                kit::page_header(t!("home.page.title"), cards::header(cx), cx)
            }),
            rows: HashMap::new(),
            heartbeat: Heartbeat::default(),
            rules: RuleSource::default(),
            proxy_source,
            info: CoreInfo::default(),
            generation: 0,
            active: false,
            mutation: false,
            tun_tab: TUN_TAB.get(cx).unwrap_or_default(),
            picked: PICKED.get(cx).unwrap_or_default(),
            sort: SORT.get(cx).unwrap_or_default(),
            delays: HashMap::new(),
            batch: None,
            auto_delay: None,
            sites: Vec::new(),
            timings: HashMap::new(),
            icons: HashMap::new(),
            ip: None,
            ip_error: None,
            ip_loading: false,
            show_ip: false,
            auto_ip: AUTO_IP.get(cx).unwrap_or(true),
            updating_profile: false,
            restarting: false,
            checking_update: false,
            last_update_check: None,
            cards_draft: None,
            ticker: None,
            os: crate::core::sysinfo::os_info(),
        }
    }

    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        self.active = false;
        self.generation = self.generation.wrapping_add(1);
        self.auto_delay = None;
        self.ticker = None;
        self.info.view = None;
        self.cancel_batch();
        self.traffic.update(cx, |view, _| view.stop());
    }

    pub(super) fn invalidate(&mut self, source: RuleSource) {
        self.generation = self.generation.wrapping_add(1);
        self.rules = source;
        self.info = CoreInfo::default();
    }

    pub(super) fn activate(&mut self, snapshot: Snapshot, source: RuleSource, cx: &mut Context<Self>) {
        self.active = true;
        self.rules = source;
        self.refresh(snapshot, cx);
    }

    fn refresh(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let changed =
            self.snapshot.profiles.current != snapshot.profiles.current || self.snapshot.mode != snapshot.mode;
        self.traffic.update(cx, |view, cx| view.sync(&snapshot, cx));
        self.generation = self.generation.wrapping_add(1);
        self.sites = test_sites(&snapshot.verge);
        self.timings
            .retain(|url, _| self.sites.iter().any(|site| site.url == *url));
        self.load_icons(cx);
        self.snapshot = snapshot;
        if changed || !self.snapshot.running() {
            self.info.view = None;
            self.delays.clear();
            self.cancel_batch();
            self.ip = None;
            self.ip_error = None;
            self.timings.clear();
        }
        self.auto_delay = None;
        // The watchdog only repaints after a gap in the traffic stream.
        let ticking = self.snapshot.running()
            && (visible(&self.snapshot.verge, "clashinfo") || visible(&self.snapshot.verge, "ip"));
        self.ticker = ticking.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |view, cx| view.tick(false, cx)).is_err() {
                        break;
                    }
                }
            })
        });
        let seq = self.generation;
        if self.snapshot.running() {
            self.load_core_info(seq, cx);
        } else {
            self.info = CoreInfo::default();
            run(
                cx,
                async { Ok(NetworkSnapshot::system_proxy_summary().await) },
                move |view, result, _| {
                    if seq == view.generation
                        && let Ok(proxy) = result
                    {
                        view.info.proxy = proxy;
                    }
                },
            );
        }
        cx.notify();
    }

    fn load_core_info(&self, seq: u64, cx: &Context<Self>) {
        let source = self.rules.clone();
        let generation = self.proxy_source.read();
        let proxies = generation.clone();
        run(
            cx,
            async move { Ok(load_info(source, proxies).await) },
            move |view, result, cx| {
                // Stop and refresh advance the page sequence. A source-only change still needs a result.
                match load_decision(seq, view.generation, &view.proxy_source, &generation) {
                    LoadDecision::Ignore => return,
                    LoadDecision::Retry => return view.load_core_info(seq, cx),
                    LoadDecision::Apply => {}
                }
                if let Ok(info) = result {
                    let entries = info
                        .view
                        .as_ref()
                        .map_or_else(Vec::new, |view| node::entries(view, &info.rules));
                    view.info = CoreInfo {
                        version: info.version,
                        rules: info.rules,
                        view: info.view,
                        revision: seq,
                        entries,
                        proxy: info.proxy,
                        loaded: true,
                    };
                    view.start_checks(cx);
                }
            },
        );
    }

    fn tick(&mut self, sample: bool, cx: &mut Context<Self>) {
        if !self.active || self.ticker.is_none() || !self.heartbeat.advance(Instant::now(), sample) {
            return;
        }
        let ip = visible(&self.snapshot.verge, "ip") && self.auto_ip;
        if ip_due(self.ip.as_ref().map(|info| info.checked.elapsed()), ip, self.ip_loading) {
            self.lookup_ip(cx);
        }
        let timed = |key| key == "clashinfo" || (key == "ip" && ip && self.ip.is_some());
        for (&(left, right), pane) in &self.rows {
            if timed(left) || right.is_some_and(timed) {
                pane.repaint(cx);
            }
        }
    }

    fn start_checks(&mut self, cx: &mut Context<Self>) {
        if desktop::is_preview() {
            return;
        }
        let verge = std::sync::Arc::clone(&self.snapshot.verge);
        if verge.enable_auto_delay_detection.unwrap_or(false) && visible(&verge, "proxy") {
            let minutes = verge.auto_delay_detection_interval_minutes.unwrap_or(5).max(1);
            self.test_current(cx);
            self.auto_delay = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(minutes.saturating_mul(60)))
                        .await;
                    if this.update(cx, |view, cx| view.test_current(cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        if visible(&verge, "ip") && self.ip.is_none() && self.ip_error.is_none() {
            self.lookup_ip(cx);
        }
    }

    fn write<E: Into<anyhow::Error>>(
        &mut self,
        cx: &mut Context<Self>,
        task: impl Future<Output = Result<(), E>> + Send + 'static,
    ) {
        if self.mutation {
            return;
        }
        self.mutation = true;
        run(
            cx,
            async move {
                task.await.map_err(Into::into)?;
                Ok(Snapshot::read().await)
            },
            |view, result, cx| {
                view.mutation = false;
                match result {
                    Ok(snapshot) => view.refresh(snapshot, cx),
                    Err(err) => error(err),
                }
            },
        );
        cx.notify();
    }

    fn profile_uid(&self) -> String {
        self.snapshot
            .profiles
            .current
            .as_deref()
            .unwrap_or_default()
            .to_string()
    }

    // MARK: current node

    fn is_direct(&self) -> bool {
        self.snapshot.mode.eq_ignore_ascii_case("direct")
    }
    fn is_global(&self) -> bool {
        self.snapshot.mode.eq_ignore_ascii_case("global")
    }

    fn members(&self, name: &str) -> Vec<MemberEntry> {
        let Some(view) = self.info.view.as_ref() else {
            return Vec::new();
        };
        pm::find_group(view, name).map_or_else(Vec::new, |group| pm::resolve_group_members(view, group))
    }

    /// The entry group shown on the card, and its selector chain.
    fn selection(&self) -> (String, Option<node::Entry>, Vec<node::Level>) {
        let Some(view) = self.info.view.as_ref() else {
            return (String::new(), None, Vec::new());
        };
        if self.is_direct() {
            return ("DIRECT".into(), None, node::direct(view));
        }
        if self.is_global() {
            let name = view
                .global
                .as_ref()
                .map_or_else(|| "GLOBAL".to_owned(), |g| g.name.to_string());
            let levels = node::chain(view, &name);
            return (name, None, levels);
        }
        let entries = &self.info.entries;
        let saved = self.picked.get(&self.profile_uid()).map(String::as_str);
        let Some(entry) = node::default_entry(entries, saved) else {
            return (String::new(), None, Vec::new());
        };
        let levels = node::chain(view, &entry.group);
        let entry = node::Entry {
            group: entry.group.clone(),
            rule_count: entry.rule_count,
            is_default: entry.is_default,
        };
        (entry.group.clone(), Some(entry), levels)
    }

    fn timeout(&self) -> u32 {
        pm::effective_latency_timeout(Some(&self.snapshot.verge))
    }

    fn delay_of(&self, group: &str, member: &MemberEntry) -> DelayValue {
        let timeout = self.timeout();
        self.delays
            .get(group)
            .and_then(|delays| delays.get(&latency::Target::from_member(member)?))
            .copied()
            .or_else(|| {
                member
                    .history_delay
                    .map(|raw| DelayValue::from_history_delay(raw, timeout))
            })
            .unwrap_or(DelayValue::Untested)
            .normalize(timeout)
    }

    fn test_url(&self, group: &str) -> String {
        let group_url = self
            .info
            .view
            .as_ref()
            .and_then(|v| pm::find_group(v, group))
            .and_then(|g| g.test_url.as_deref());
        pm::effective_test_url("", group_url, Some(&self.snapshot.verge))
    }

    fn pick_entry(&mut self, group: String, cx: &mut Context<Self>) {
        if self.is_global() || self.is_direct() {
            return;
        }
        self.picked.insert(self.profile_uid(), group);
        PICKED.set(&self.picked, cx);
        cx.notify();
    }

    fn select_member(&self, group: String, member: String, cx: &Context<Self>) {
        run(
            cx,
            async move { feat::switch_proxy_node(&group, &member, false).await },
            |_, result, _| {
                if let Err(err) = result {
                    error(err);
                }
            },
        );
    }

    fn test_current(&mut self, cx: &mut Context<Self>) {
        if self.is_direct() {
            return;
        }
        let (_, _, levels) = self.selection();
        let Some(level) = levels.last() else { return };
        let Some(target) = level.current.as_ref().and_then(latency::Target::from_member) else {
            return;
        };
        self.measure(level.group.clone(), vec![target], cx);
    }

    fn test_group(&mut self, cx: &mut Context<Self>) {
        if self.is_direct() {
            return;
        }
        let (_, _, levels) = self.selection();
        let Some(level) = levels.last() else { return };
        let targets = self
            .members(&level.group)
            .iter()
            .filter(|m| !PRESET.contains(&m.name.as_str()))
            .filter_map(latency::Target::from_member)
            .collect();
        self.measure(level.group.clone(), targets, cx);
    }

    fn cancel_batch(&mut self) {
        if let Some(batch) = self.batch.take() {
            batch.cancel();
            self.delays.retain(|_, delays| {
                delays.retain(|_, value| !matches!(value, DelayValue::Testing));
                !delays.is_empty()
            });
        }
    }

    fn measure(&mut self, group: String, targets: Vec<latency::Target>, cx: &mut Context<Self>) {
        if targets.is_empty() {
            return;
        }
        self.cancel_batch();
        let delays = self.delays.entry(group.clone()).or_default();
        for target in &targets {
            delays.insert(target.clone(), DelayValue::Testing);
        }
        let current = Arc::new(BatchControl::default());
        let worker = Arc::clone(&current);
        self.batch = Some(Arc::clone(&current));
        let (tx, rx) = async_channel::unbounded();
        let (test_url, timeout) = (self.test_url(&group), self.timeout());
        let concurrency = latency::concurrency(&self.snapshot.verge);
        tokio::spawn(async move {
            latency::measure_all(targets, test_url, timeout, concurrency, &worker, tx).await;
        });
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                if current.is_cancelled() {
                    return;
                }
                if this
                    .update(cx, |view, cx| {
                        if view.batch.as_ref().is_some_and(|active| Arc::ptr_eq(active, &current)) {
                            let delays = view.delays.entry(group.clone()).or_default();
                            for (node, probe) in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok()))
                            {
                                if let Some(probe) = probe {
                                    delays.insert(node, DelayValue::from_probe(probe));
                                }
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    // MARK: website tests

    fn test_site(&mut self, url: String, cx: &mut Context<Self>) {
        if matches!(self.timings.get(&url), Some(None)) {
            return;
        }
        self.timings.insert(url.clone(), None);
        let target = url.clone();
        run(
            cx,
            async move { Ok(feat::test_delay(&target).await) },
            move |this, result, _| {
                if this.timings.contains_key(&url) {
                    this.timings.insert(url, Some(result.unwrap_or(10_000)));
                }
            },
        );
        cx.notify();
    }

    /// Bundled SVG and data icons decode in place; remote icons go through the icon cache.
    fn load_icons(&mut self, cx: &Context<Self>) {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        for site in &self.sites {
            let icon = site.icon.trim();
            if icon.is_empty() || self.icons.contains_key(icon) {
                continue;
            }
            if icon.starts_with("<svg") {
                let image = gpui::Image::from_bytes(gpui::ImageFormat::Svg, icon.as_bytes().to_vec());
                self.icons.insert(icon.to_owned(), Arc::new(image).into());
            } else if let Some((meta, data)) = icon.strip_prefix("data:").and_then(|rest| rest.split_once(',')) {
                let format = match meta.split(';').next().unwrap_or_default() {
                    "image/svg+xml" => gpui::ImageFormat::Svg,
                    "image/jpeg" | "image/jpg" => gpui::ImageFormat::Jpeg,
                    "image/gif" => gpui::ImageFormat::Gif,
                    "image/webp" => gpui::ImageFormat::Webp,
                    "image/x-icon" | "image/vnd.microsoft.icon" => gpui::ImageFormat::Ico,
                    _ => gpui::ImageFormat::Png,
                };
                let bytes = if meta.ends_with(";base64") {
                    STANDARD.decode(data).ok()
                } else {
                    Some(percent_decode(data))
                };
                if let Some(bytes) = bytes {
                    self.icons
                        .insert(icon.to_owned(), Arc::new(gpui::Image::from_bytes(format, bytes)).into());
                }
            } else if icon.starts_with("http") {
                let (url, key) = (icon.to_owned(), icon.to_owned());
                let name = format!(
                    "test-{}",
                    url.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("icon")
                );
                run(
                    cx,
                    async move { feat::download_icon_cache(&url, &name).await },
                    move |view, result, _| {
                        if let Ok(path) = result {
                            view.icons.insert(key, path.into());
                        }
                    },
                );
            }
        }
    }

    // MARK: IP information

    fn lookup_ip(&mut self, cx: &mut Context<Self>) {
        if self.ip_loading {
            return;
        }
        self.ip_loading = true;
        let seq = self.generation;
        run(cx, lookup_ip(), move |this, result, _| {
            this.ip_loading = false;
            if seq != this.generation {
                return;
            }
            match result {
                Ok(ip) => {
                    this.ip = Some(ip);
                    this.ip_error = None;
                }
                Err(err) => this.ip_error = Some(err.to_string()),
            }
        });
        cx.notify();
    }

    // MARK: card actions

    fn update_profile(&mut self, cx: &mut Context<Self>) {
        let profiles = &self.snapshot.profiles;
        let Some(item) = profiles.current.as_ref().and_then(|uid| profiles.get_item(uid).ok()) else {
            return;
        };
        if self.updating_profile {
            return;
        }
        let (uid, option) = (item.uid.as_deref().unwrap_or_default().to_string(), item.option.clone());
        self.updating_profile = true;
        run(
            cx,
            async move {
                feat::refresh_profile(&uid, option.as_ref()).await?;
                Ok(Snapshot::read().await)
            },
            |view, result, cx| {
                view.updating_profile = false;
                match result {
                    Ok(snapshot) => view.refresh(snapshot, cx),
                    Err(err) => error(err),
                }
            },
        );
        cx.notify();
    }

    fn restart_core(&mut self, cx: &mut Context<Self>) {
        if self.restarting {
            return;
        }
        self.restarting = true;
        run(
            cx,
            async {
                feat::restart_core().await?;
                Ok(Snapshot::read().await)
            },
            |view, result, cx| {
                view.restarting = false;
                match result {
                    Ok(snapshot) => {
                        notice(t!("settings.feedback.notifications.clash.restartSuccess"));
                        view.refresh(snapshot, cx);
                    }
                    Err(err) => error(err),
                }
            },
        );
        cx.notify();
    }

    fn check_update(&mut self, cx: &mut Context<Self>) {
        if !SilentUpdater::available() {
            cx.open_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"));
            return;
        }
        if self.checking_update {
            return;
        }
        self.checking_update = true;
        run(
            cx,
            async { SilentUpdater::global().check_update().await },
            |view, result, _| {
                view.checking_update = false;
                view.last_update_check = Some(chrono::Local::now().format("%Y/%m/%d %H:%M:%S").to_string());
                match result {
                    Ok(None) => notice(t!("settings.components.verge.advanced.notifications.latestVersion")),
                    Ok(Some(_)) => {
                        notice(t!("shared.feedback.notifications.updateAvailable"));
                        desktop::navigate(Page::Settings);
                    }
                    Err(err) => error(format!("{err:#}")),
                }
            },
        );
        cx.notify();
    }

    fn open_cards_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut draft = self
            .snapshot
            .verge
            .home_cards
            .as_ref()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (key, _, _) in cards::CARD_SETTINGS {
            draft.insert(key.to_owned(), Value::Bool(visible(&self.snapshot.verge, key)));
        }
        self.cards_draft = Some(draft);
        cards::open_cards_dialog(cx.weak_entity(), window, cx);
    }

    fn save_cards(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.cards_draft.take() else { return };
        let mut cards = self
            .snapshot
            .verge
            .home_cards
            .clone()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        cards.extend(draft);
        // Nothing to remember for the default layout.
        if cards::is_default_order(&cards::card_order(Some(&Value::Object(cards.clone())))) {
            cards.remove(cards::ORDER);
        }
        self.write(
            cx,
            feat::patch_verge_config(IVerge {
                home_cards: Some(Value::Object(cards)),
                ..Default::default()
            }),
        );
    }
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = div()
            .id("home-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(self.wheel.listener(&self.scroll, cx))
            .child(self.grid(window, cx));
        let body = super::kit::scroll_frame(area, &self.scroll).size_full();
        kit::page_with_header(self.header.header(), body, cx)
    }
}

struct IpInfo {
    address: String,
    country: String,
    country_code: String,
    isp: String,
    organization: String,
    asn: String,
    location: String,
    timezone: String,
    checked: Instant,
}

fn ip_info(value: &Value) -> Option<IpInfo> {
    let address = value.get("ip")?.as_str()?.parse::<std::net::IpAddr>().ok()?.to_string();
    let text = |fields: &[&str]| {
        fields
            .iter()
            .find_map(|name| value.pointer(name)?.as_str().filter(|v| !v.is_empty()))
            .unwrap_or_default()
            .to_string()
    };
    let location = [
        text(&["/city", "/location/city"]),
        text(&["/region", "/location/state"]),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ");
    let asn = value
        .pointer("/asn")
        .and_then(Value::as_u64)
        .or_else(|| value.pointer("/connection/asn").and_then(Value::as_u64))
        .or_else(|| value.pointer("/asn/asn").and_then(Value::as_u64))
        .map_or_else(|| text(&["/asn"]), |n| format!("AS{n}"));
    Some(IpInfo {
        address,
        country: text(&["/country", "/country_name", "/location/country"]),
        country_code: text(&["/country_code", "/countryCode", "/location/country_code"]).to_ascii_uppercase(),
        isp: text(&["/isp", "/organization", "/connection/isp", "/org"]),
        organization: text(&[
            "/asn_organization",
            "/organization",
            "/connection/org",
            "/asn/org",
            "/org",
        ]),
        asn,
        location,
        timezone: text(&["/timezone", "/timezone/id", "/location/timezone"]),
        checked: Instant::now(),
    })
}

async fn lookup_ip() -> Result<IpInfo> {
    let listener = crate::feat::mixed_listener().await?;
    let mut proxy = reqwest::Proxy::all(format!("http://{}", listener.address))?;
    if let Some((username, password)) = listener.credentials {
        proxy = proxy.basic_auth(&username, &password);
    }
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .user_agent(concat!("Clash-Phoenix/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(5))
        .build()?;
    for url in [
        "https://api.ip.sb/geoip",
        "https://ipapi.co/json",
        "https://ipwho.is/",
        "https://api.ipapi.is/",
        "https://ip.api.skk.moe/cf-geoip",
        "https://get.geojs.io/v1/ip/geo.json",
    ] {
        if let Ok(response) = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            && let Ok(value) = response.json::<Value>().await
            && let Some(info) = ip_info(&value)
        {
            return Ok(info);
        }
    }
    anyhow::bail!("No IP information service could be reached through Mihomo")
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn an_inactive_provider_completion_only_retries_the_current_home_load() {
        let source = crate::ui::ProxySource::default();
        let pending = source.read();
        source.invalidate();
        assert_eq!(load_decision(7, 7, &source, &pending), LoadDecision::Retry);
        assert_eq!(load_decision(7, 7, &source, &source.read()), LoadDecision::Apply);
        assert_eq!(load_decision(7, 8, &source, &pending), LoadDecision::Ignore);
    }

    #[test]
    fn samples_suppress_the_watchdog_and_ip_refresh_needs_no_traffic_card() {
        let mut clock = Heartbeat::default();
        let now = Instant::now();
        assert!(clock.advance(now, true));
        assert!(!clock.advance(now + Duration::from_secs(1), false));
        assert!(clock.advance(now + Duration::from_secs(2), false));
        assert!(!ip_due(Some(IP_REFRESH - Duration::from_secs(1)), true, false));
        assert!(ip_due(Some(IP_REFRESH), true, false));
        assert!(!ip_due(Some(IP_REFRESH), false, false));
        assert!(!ip_due(Some(IP_REFRESH), true, true));
    }

    #[test]
    fn parses_ip_sb_shape() -> anyhow::Result<()> {
        let value = serde_json::json!({"ip":"1.2.3.4","country":"Japan","country_code":"jp","isp":"ISP",
            "asn_organization":"Org","asn":2516,"city":"Tokyo","region":"Tokyo","timezone":"Asia/Tokyo"});
        let info = ip_info(&value).context("missing IP info")?;
        assert_eq!(
            (info.country_code.as_str(), info.asn.as_str(), info.location.as_str()),
            ("JP", "AS2516", "Tokyo, Tokyo")
        );
        assert_eq!((info.isp.as_str(), info.organization.as_str()), ("ISP", "Org"));
        Ok(())
    }

    #[test]
    fn decodes_percent_encoded_data() {
        assert_eq!(percent_decode("%3Csvg%3E a"), b"<svg> a");
        assert_eq!(percent_decode("100%"), b"100%");
    }
}
