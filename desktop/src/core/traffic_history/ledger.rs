use crate::utils::connections_stream::ConnectionFrame;
use chrono::{DateTime, NaiveDate, Utc};
use phoenix_mihomo::models::ConnectionMetaData;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::IpAddr,
};

const SITES: usize = 2_000;
const APPS: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Bytes {
    pub down: u64,
    pub up: u64,
}

impl Bytes {
    pub const fn total(self) -> u64 {
        self.down.saturating_add(self.up)
    }

    pub const fn add(&mut self, other: Self) {
        self.down = self.down.saturating_add(other.down);
        self.up = self.up.saturating_add(other.up);
    }
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
struct Usage {
    direct: Bytes,
    proxied: Bytes,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    #[default]
    All,
    Proxied,
    Direct,
}

impl Usage {
    const fn bytes(self, route: Route) -> Bytes {
        match route {
            Route::Direct => self.direct,
            Route::Proxied => self.proxied,
            Route::All => {
                let mut all = self.direct;
                all.add(self.proxied);
                all
            }
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Breakdown {
    named: HashMap<String, Usage>,
    other: Usage,
}

impl Breakdown {
    fn add(&mut self, name: String, direct: bool, delta: Bytes) {
        let usage = self.named.entry(name).or_default();
        if direct {
            usage.direct.add(delta);
        } else {
            usage.proxied.add(delta);
        }
    }

    fn fold(&mut self, limit: usize) {
        if self.named.len() < limit {
            return;
        }
        // Partition once per frame, including both routes in the ranking.
        let mut entries: Vec<_> = self.named.drain().collect();
        entries.select_nth_unstable_by_key(limit - 1, |(_, usage)| {
            std::cmp::Reverse(usage.bytes(Route::All).total())
        });
        for (_, usage) in entries.drain(limit - 1..) {
            self.other.direct.add(usage.direct);
            self.other.proxied.add(usage.proxied);
        }
        self.named.extend(entries);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Day {
    sites: Breakdown,
    apps: Breakdown,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct History {
    days: BTreeMap<NaiveDate, Day>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    #[default]
    Sites,
    Apps,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Period {
    #[default]
    Today,
    Week,
    Month,
}

impl Period {
    const fn days(self) -> i64 {
        match self {
            Self::Today => 1,
            Self::Week => 7,
            Self::Month => 30,
        }
    }

    fn contains(self, today: NaiveDate, day: NaiveDate) -> bool {
        (0..self.days()).contains(&(today - day).num_days())
    }
}

impl History {
    pub(super) fn prune(&mut self, today: NaiveDate) -> bool {
        let count = self.days.len();
        self.days.retain(|&day, _| Period::Month.contains(today, day));
        self.days.len() != count
    }

    // None denotes overflow. An empty string is an unknown name, and "Other" can be a real process.
    pub(super) fn totals(
        &self,
        today: NaiveDate,
        period: Period,
        group: Group,
        route: Route,
    ) -> Vec<(Option<String>, Bytes)> {
        let mut result = HashMap::<Option<&str>, Bytes>::new();
        for (&date, day) in &self.days {
            if !period.contains(today, date) {
                continue;
            }
            let usage = match group {
                Group::Sites => &day.sites,
                Group::Apps => &day.apps,
            };
            for (name, item) in &usage.named {
                result.entry(Some(name)).or_default().add(item.bytes(route));
            }
            result.entry(None).or_default().add(usage.other.bytes(route));
        }
        result
            .into_iter()
            .filter(|(_, value)| value.total() > 0)
            .map(|(name, value)| (name.map(str::to_owned), value))
            .collect()
    }
}

fn site(metadata: &ConnectionMetaData) -> String {
    for host in [&metadata.host, &metadata.sniff_host] {
        let host = host.trim().trim_end_matches('.');
        if !host.is_empty()
            && host.parse::<IpAddr>().is_err()
            && let Some(domain) = psl::domain_str(host)
        {
            return domain.to_lowercase();
        }
    }
    metadata.destination_ip.clone()
}

fn app(metadata: &ConnectionMetaData) -> String {
    if metadata.process.trim().is_empty() {
        metadata
            .process_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned()
    } else {
        metadata.process.clone()
    }
}

/// A stream reconnect keeps this session. Stopping recording or clearing history discards it.
pub(super) struct Session {
    began: DateTime<Utc>,
    previous: HashMap<String, (String, Bytes)>,
    /// Names the config gives to its own `type: direct` nodes.
    pub(super) direct_nodes: HashSet<String>,
}

impl Session {
    pub(super) fn new(began: DateTime<Utc>) -> Self {
        Self {
            began,
            previous: HashMap::new(),
            direct_nodes: HashSet::new(),
        }
    }

    pub(super) fn record(&mut self, history: &mut History, frame: &ConnectionFrame, today: NaiveDate) -> bool {
        let mut changed = history.prune(today);
        let connections = &frame.connections;
        let mut current = HashMap::with_capacity(connections.len());
        for connection in connections {
            let id = &connection.id;
            if current.contains_key(id) {
                continue;
            }
            let now = Bytes {
                down: connection.download,
                up: connection.upload,
            };
            let baseline = match self.previous.get(id) {
                Some((start, counters)) if *start == connection.start => *counters,
                _ if DateTime::parse_from_rfc3339(&connection.start).is_ok_and(|start| start >= self.began) => {
                    Bytes::default()
                }
                _ => now,
            };
            current.insert(id.clone(), (connection.start.clone(), now));
            let delta = Bytes {
                down: now.down.saturating_sub(baseline.down),
                up: now.up.saturating_sub(baseline.up),
            };
            if delta.total() == 0 {
                continue;
            }
            let direct = match connection.chains.first().map(String::as_str) {
                Some("REJECT" | "REJECT-DROP") => continue,
                Some("DIRECT") => true,
                Some(node) => self.direct_nodes.contains(node),
                None => false,
            };
            let day = history.days.entry(today).or_default();
            day.sites.add(site(&connection.metadata), direct, delta);
            day.apps.add(app(&connection.metadata), direct, delta);
            changed = true;
        }
        self.previous = current;
        if let Some(day) = history.days.get_mut(&today) {
            day.sites.fold(SITES);
            day.apps.fold(APPS);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;
    use phoenix_mihomo::models::Connection;

    fn frame(id: &str, second: i64, down: u64, up: u64, outbound: &str) -> ConnectionFrame {
        ConnectionFrame {
            connections: vec![std::sync::Arc::new(Connection {
                id: id.into(),
                start: (DateTime::UNIX_EPOCH + chrono::Duration::seconds(second)).to_rfc3339(),
                download: down,
                upload: up,
                chains: vec![outbound.into(), "DIRECT".into()],
                metadata: ConnectionMetaData {
                    host: "one.Example.co.uk.".into(),
                    process_path: r"C:\Apps\browser.exe".into(),
                    ..Default::default()
                },
                ..Default::default()
            })],
            ..Default::default()
        }
    }

    #[test]
    fn baseline_growth_reconnect_reset_and_reused_id() {
        let today = DateTime::UNIX_EPOCH.date_naive();
        let mut history = History::default();
        let mut session = Session::new(DateTime::UNIX_EPOCH);
        let mut receive = |start, down, up| {
            session.record(&mut history, &frame("id", start, down, up, "DIRECT"), today);
            history
                .totals(today, Period::Today, Group::Sites, Route::All)
                .first()
                .map_or_default(|(_, bytes)| *bytes)
        };
        assert_eq!(receive(-1, 80, 50), Bytes::default());
        assert_eq!(receive(-1, 90, 51), Bytes { down: 10, up: 1 });
        // Reopening the socket does not begin a new session. Replay then catch up.
        assert_eq!(receive(-1, 90, 51), Bytes { down: 10, up: 1 });
        assert_eq!(receive(-1, 150, 99), Bytes { down: 70, up: 49 });
        assert_eq!(receive(-1, 1, 100), Bytes { down: 70, up: 50 });
        assert_eq!(receive(-1, 5, 101), Bytes { down: 74, up: 51 });
        assert_eq!(receive(1, 20, 8), Bytes { down: 94, up: 59 });
        assert_eq!(receive(1, 20, 8), Bytes { down: 94, up: 59 });
    }

    #[test]
    fn splits_final_outbound_and_falls_back_to_sniffed_domain_and_file_name() {
        let today = DateTime::UNIX_EPOCH.date_naive();
        let mut history = History::default();
        let mut session = Session::new(DateTime::UNIX_EPOCH);
        for (outbound, amount) in [("Proxy", 2), ("DIRECT", 5), ("REJECT", 90), ("REJECT-DROP", 91)] {
            session.record(&mut history, &frame(outbound, 0, amount, 1, outbound), today);
        }
        for (group, name) in [(Group::Sites, "example.co.uk"), (Group::Apps, "browser.exe")] {
            for (route, down, up) in [(Route::All, 7, 2), (Route::Proxied, 2, 1), (Route::Direct, 5, 1)] {
                assert_eq!(
                    history.totals(today, Period::Today, group, route),
                    vec![(Some(name.into()), Bytes { down, up })]
                );
            }
        }
        let mut metadata = ConnectionMetaData {
            host: "192.0.2.1".into(),
            sniff_host: "www.example.org".into(),
            destination_ip: "192.0.2.2".into(),
            process_path: "/usr/bin/app".into(),
            ..Default::default()
        };
        assert_eq!(site(&metadata), "example.org");
        assert_eq!(app(&metadata), "app");
        metadata.sniff_host.clear();
        metadata.process = "Name".into();
        assert_eq!(site(&metadata), "192.0.2.2");
        assert_eq!(app(&metadata), "Name");
    }

    #[test]
    fn a_direct_node_of_the_config_is_not_proxied() {
        let today = DateTime::UNIX_EPOCH.date_naive();
        let mut history = History::default();
        let mut session = Session::new(DateTime::UNIX_EPOCH);
        session.direct_nodes = HashSet::from(["Plain".to_owned()]);
        for (id, outbound, amount) in [("a", "Plain", 5), ("b", "Node", 2)] {
            session.record(&mut history, &frame(id, 0, amount, 0, outbound), today);
        }
        for (route, down) in [(Route::Direct, 5), (Route::Proxied, 2)] {
            assert_eq!(history.totals(today, Period::Today, Group::Apps, route)[0].1.down, down);
        }
    }

    #[test]
    fn local_day_rollover_and_retention_include_today() {
        let first = DateTime::UNIX_EPOCH.date_naive();
        let mut history = History::default();
        let mut session = Session::new(DateTime::UNIX_EPOCH);
        for n in 0..=30 {
            session.record(&mut history, &frame("id", 0, n + 1, 0, "DIRECT"), first + Days::new(n));
        }
        let today = first + Days::new(30);
        for (period, down) in [(Period::Today, 1), (Period::Week, 7), (Period::Month, 30)] {
            assert_eq!(history.totals(today, period, Group::Sites, Route::All)[0].1.down, down);
        }
        assert_eq!(history.days.len(), 30);
        assert!(!history.days.contains_key(&first));
        assert!(history.prune(today + Days::new(30)));
        assert!(history.days.is_empty());
    }

    #[test]
    fn folding_keeps_largest_names_and_both_routes() {
        let mut breakdown = Breakdown::default();
        for n in 1..=5 {
            breakdown.add(n.to_string(), n % 2 == 0, Bytes { down: n, up: 0 });
        }
        breakdown.fold(3);
        assert_eq!(breakdown.named.len(), 2);
        assert!(breakdown.named.contains_key("5") && breakdown.named.contains_key("4"));
        assert_eq!(breakdown.other.direct.down, 2);
        assert_eq!(breakdown.other.proxied.down, 4);
    }
}
