//! Blocklists as rule sets of the core, and the rules that reject what they name.

use serde_yaml_ng::{Mapping, Value};
use sha2::{Digest as _, Sha256};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::iter::successors;
use std::net::IpAddr;

const PREFIX: &str = "phoenix-adblock-";
const USER_ALLOWED: &str = "phoenix-adblock-allowed-sites";

/// Filter options that still leave a rule about a whole domain. The core sees neither the page
/// that asks for a domain nor what it asks for, so rules with any other option are left out.
/// `third-party` and `popup` stay although the sites of those companies are then blocked too:
/// EasyList names the largest ad networks only that way.
const WHOLE_DOMAIN_OPTIONS: [&str; 9] = [
    "third-party",
    "3p",
    "popup",
    "document",
    "doc",
    "all",
    "network",
    "important",
    BAD_FILTER,
];
/// Withdraws the rule it is written on.
const BAD_FILTER: &str = "badfilter";

/// A blocklist in the text format the core reads domain sets from.
#[derive(Debug, PartialEq, Eq)]
pub struct DomainSets {
    /// How many domains are blocked.
    pub domains: usize,
    pub blocked: String,
    /// Exceptions the list makes below a domain it blocks.
    pub allowed: Option<String>,
}

/// A converted list, as paths the core can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlocklistFiles {
    /// Lowercase letters, digits and hyphens, which are safe inside a rule.
    pub id: String,
    pub blocked: String,
    pub allowed: Option<String>,
}

#[derive(Debug, Default)]
pub struct AdBlockSettings {
    pub lists: Vec<BlocklistFiles>,
    /// Domains that stay reachable whatever the lists say.
    pub allowed: Vec<String>,
}

/// A stable [`BlocklistFiles::id`] for a list known only by its address.
pub fn blocklist_id(address: &str) -> String {
    let digest = Sha256::digest(address.as_bytes());
    digest.iter().take(8).fold("custom-".to_owned(), |mut id, byte| {
        let _ = write!(id, "{byte:02x}");
        id
    })
}

/// `domain` followed by every domain above it.
fn with_parents(domain: &str) -> impl Iterator<Item = &str> {
    successors(Some(domain), |domain| domain.split_once('.').map(|(_, parent)| parent))
}

/// A single label is refused: it would block a whole top-level domain.
pub fn is_domain(name: &str) -> bool {
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    name.len() <= 253
        && name.split('.').all(label)
        && name
            .rsplit_once('.')
            .is_some_and(|(_, top)| top.bytes().any(|byte| byte.is_ascii_alphabetic()))
}

#[derive(Default)]
struct Domains<'a> {
    blocked: HashSet<&'a str>,
    allowed: HashSet<&'a str>,
    /// Filters taken back, each with whether it is an exception.
    withdrawn: HashSet<(&'a str, bool)>,
}

impl<'a> Domains<'a> {
    fn read(&mut self, line: &'a str) {
        let line = line.trim();
        if line.starts_with(['!', '#', '[']) {
            return;
        }
        let (rule, exception) = line.strip_prefix("@@").map_or((line, false), |rule| (rule, true));
        if let Some(rule) = rule.strip_prefix("||") {
            self.read_filter(rule, exception);
        } else if !exception {
            self.read_names(rule);
        }
    }

    /// `example.com^$third-party`, as in EasyList.
    fn read_filter(&mut self, rule: &'a str, exception: bool) {
        let (pattern, options) = rule.split_once('$').unwrap_or((rule, ""));
        let mut options = options.split(',').map(str::trim).filter(|option| !option.is_empty());
        let mut withdrawn = false;
        if !options.all(|option| {
            withdrawn |= option == BAD_FILTER;
            WHOLE_DOMAIN_OPTIONS.contains(&option)
        }) {
            return;
        }
        let Some(domain) = pattern
            .trim_end_matches('|')
            .strip_suffix('^')
            .filter(|name| is_domain(name))
        else {
            return;
        };
        if withdrawn {
            self.withdrawn.insert((domain, exception));
        } else if exception {
            self.allowed.insert(domain);
        } else {
            self.blocked.insert(domain);
        }
    }

    /// A line of a hosts file, a plain list of domains or a Clash rule set.
    fn read_names(&mut self, line: &'a str) {
        // `#` inside a word is a filter about parts of a page, such as `example.com##.banner`.
        let mut words = line
            .split_whitespace()
            .take_while(|word| !word.starts_with('#'))
            .peekable();
        let is_hosts = words
            .peek()
            .and_then(|word| word.parse::<IpAddr>().ok())
            .is_some_and(|address| address.is_unspecified() || address.is_loopback());
        if is_hosts || words.peek() == Some(&"-") {
            words.next();
        }
        let first = words.next();
        if !is_hosts && words.next().is_some() {
            return;
        }
        for name in first.into_iter().chain(words) {
            let name = name.trim_matches(['\'', '"']);
            let rule = ["domain-suffix,", "domain,"]
                .iter()
                .find_map(|kind| name.strip_prefix(kind));
            let name = match rule.map(|rule| rule.split_once(',')) {
                Some(Some((_, policy))) if !policy.starts_with("reject") => continue,
                Some(Some((domain, _))) => domain,
                Some(None) => rule.unwrap_or(name),
                None => name,
            };
            let name = ["+.", "*.", "."]
                .iter()
                .find_map(|wildcard| name.strip_prefix(wildcard))
                .unwrap_or(name);
            if is_domain(name) {
                self.blocked.insert(name);
            }
        }
    }
}

fn domain_set(domains: HashSet<&str>) -> String {
    let mut domains: Vec<_> = domains.into_iter().collect();
    domains.sort_unstable();
    domains.iter().flat_map(|domain| ["+.", *domain, "\n"]).collect()
}

/// Converts an Adblock filter list, a hosts file, a list of domains or a Clash rule set. Each
/// domain also stands for everything below it. `None` when `text` names no domain to block.
pub fn convert_blocklist(text: &str) -> Option<DomainSets> {
    let text = text.to_ascii_lowercase();
    let mut domains = Domains::default();
    for line in text.lines() {
        domains.read(line);
    }
    let Domains {
        mut blocked,
        mut allowed,
        withdrawn,
    } = domains;
    allowed.retain(|domain| !withdrawn.contains(&(*domain, true)));
    blocked.retain(|domain| {
        !withdrawn.contains(&(*domain, false)) && !with_parents(domain).any(|parent| allowed.contains(parent))
    });
    allowed.retain(|domain| with_parents(domain).any(|parent| blocked.contains(parent)));
    (!blocked.is_empty()).then(|| DomainSets {
        domains: blocked.len(),
        blocked: domain_set(blocked),
        allowed: (!allowed.is_empty()).then(|| domain_set(allowed)),
    })
}

fn file_provider(path: &str) -> Value {
    let entry = |key: &str, value: &str| (Value::from(key), Value::from(value));
    Value::Mapping(Mapping::from_iter([
        entry("type", "file"),
        entry("behavior", "domain"),
        entry("format", "text"),
        entry("path", path),
    ]))
}

fn inline_provider(domains: &[String]) -> Value {
    let payload: Vec<Value> = domains.iter().map(|domain| format!("+.{domain}").into()).collect();
    Value::Mapping(Mapping::from_iter([
        ("type".into(), "inline".into()),
        ("behavior".into(), "domain".into()),
        ("payload".into(), Value::Sequence(payload)),
    ]))
}

/// Whether [`crate::render`] added `rule` for a blocklist, whose settings alone can remove it.
pub fn is_ad_block_rule(rule: &str) -> bool {
    rule.strip_prefix("AND,((")
        .unwrap_or(rule)
        .strip_prefix("RULE-SET,")
        .is_some_and(|rule| rule.starts_with(PREFIX))
}

/// Rejects what the lists name ahead of the rules in `config`, one rule for each list, so that the
/// core reports which list blocked a connection.
pub(crate) fn use_ad_block(mut config: Mapping, settings: &AdBlockSettings) -> Mapping {
    let usable =
        |key: &str, fits: fn(&Value) -> bool| config.get(key).is_none_or(|value| value.is_null() || fits(value));
    // The core rejects any other shape; replacing it would hide that.
    if settings.lists.is_empty() || !usable("rules", Value::is_sequence) || !usable("rule-providers", Value::is_mapping)
    {
        return config;
    }
    let mut providers = Mapping::new();
    let mut rules = Vec::new();
    if !settings.allowed.is_empty() {
        providers.insert(USER_ALLOWED.into(), inline_provider(&settings.allowed));
    }
    for list in &settings.lists {
        let name = format!("{PREFIX}{}", list.id);
        providers.insert(name.clone().into(), file_provider(&list.blocked));
        let mut exceptions = Vec::new();
        if !settings.allowed.is_empty() {
            exceptions.push(USER_ALLOWED.to_owned());
        }
        if let Some(path) = &list.allowed {
            let allowed = format!("{name}-allowed");
            providers.insert(allowed.clone().into(), file_provider(path));
            exceptions.push(allowed);
        }
        let rule = if exceptions.is_empty() {
            format!("RULE-SET,{name},REJECT")
        } else {
            let exceptions: String = exceptions
                .iter()
                .map(|allowed| format!(",(NOT,((RULE-SET,{allowed})))"))
                .collect();
            format!("AND,((RULE-SET,{name}){exceptions}),REJECT")
        };
        rules.push(Value::from(rule));
    }
    if let Some(existing) = config.get_mut("rule-providers").and_then(Value::as_mapping_mut) {
        existing.extend(providers);
    } else {
        config.insert("rule-providers".into(), providers.into());
    }
    if let Some(existing) = config.get_mut("rules").and_then(Value::as_sequence_mut) {
        rules.append(existing);
    }
    config.insert("rules".into(), rules.into());
    config
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{AdBlockSettings, BlocklistFiles, Mapping, convert_blocklist, is_ad_block_rule, use_ad_block};

    fn mapping(yaml: &str) -> Mapping {
        serde_yaml_ng::from_str(yaml).expect("test config should be valid")
    }

    #[test]
    fn only_filters_about_a_whole_domain_are_kept() {
        let list = "\
[Adblock Plus 2.0]
! Title: EasyList
||Ads.example^
||tracker.example^$third-party
||popup.example^$popup,third-party
||withdrawn.example^
||withdrawn.example^$badfilter
||still.withdrawn.example^
||page.example^$domain=news.example
||script.example^$script
||path.example/banner.js
||wild.*.example^
||127.0.0.1^
||top^
/banner/ads/*
news.example##.advert
@@||cdn.ads.example^
@@||kept.ads.example^
@@||kept.ads.example^$badfilter
@@||site.example^$generichide
@@||unrelated.example^
";
        let sets = convert_blocklist(list).expect("domains");
        assert_eq!(sets.domains, 4);
        assert_eq!(
            sets.blocked,
            "+.ads.example\n+.popup.example\n+.still.withdrawn.example\n+.tracker.example\n"
        );
        assert_eq!(sets.allowed.as_deref(), Some("+.cdn.ads.example\n"));
    }

    #[test]
    fn hosts_files_domain_lists_and_clash_rule_sets_read_the_same() {
        for list in [
            "# Title\r\n127.0.0.1 localhost\r\n0.0.0.0 a.example b.example # both\r\n::1 localhost\r\n",
            "a.example\n*.b.example\n",
            "payload:\n  - '+.a.example'\n  - DOMAIN-SUFFIX,b.example\n",
            "- DOMAIN,a.example,REJECT\n- DOMAIN-SUFFIX,c.example,DIRECT\n- .b.example\n",
        ] {
            let sets = convert_blocklist(list).expect("domains");
            assert_eq!(sets.blocked, "+.a.example\n+.b.example\n", "{list}");
            assert_eq!(sets.allowed, None);
        }
        for other in [
            "",
            "<!DOCTYPE html>\n<html lang=\"en\">",
            "192.0.2.1 a.example",
            "@@||a.example^",
        ] {
            assert_eq!(convert_blocklist(other), None, "{other}");
        }
    }

    #[test]
    fn an_exception_also_lifts_the_blocks_below_it() {
        let sets = convert_blocklist("||a.example^\n||x.b.example^\n@@||b.example^\n").expect("domains");
        assert_eq!((sets.blocked.as_str(), sets.allowed), ("+.a.example\n", None));
    }

    #[test]
    fn each_list_rejects_ahead_of_the_profile_except_for_allowed_sites() {
        let list = |id: &str, allowed: Option<&str>| BlocklistFiles {
            id: id.into(),
            blocked: format!("ad-block/{id}.txt"),
            allowed: allowed.map(Into::into),
        };
        let config = "rule-providers: {own: {type: inline}}\nrules: ['MATCH,PROXY']";
        let settings = AdBlockSettings {
            lists: vec![list("a", None), list("b", Some("ad-block/b.allowed.txt"))],
            allowed: Vec::new(),
        };
        let result = use_ad_block(mapping(config), &settings);
        assert_eq!(
            result["rules"],
            mapping(
                "rules: ['RULE-SET,phoenix-adblock-a,REJECT', \
                 'AND,((RULE-SET,phoenix-adblock-b),(NOT,((RULE-SET,phoenix-adblock-b-allowed)))),REJECT', 'MATCH,PROXY']"
            )["rules"]
        );
        let rules = result["rules"].as_sequence().expect("rules");
        let generated: Vec<_> = rules
            .iter()
            .map(|rule| rule.as_str().is_some_and(is_ad_block_rule))
            .collect();
        assert_eq!(generated, [true, true, false]);
        let providers = result["rule-providers"].as_mapping().expect("providers");
        assert_eq!(providers.len(), 4);
        assert_eq!(
            providers["phoenix-adblock-b-allowed"].as_mapping(),
            Some(&mapping(
                "{type: file, behavior: domain, format: text, path: ad-block/b.allowed.txt}"
            ))
        );

        let settings = AdBlockSettings {
            lists: vec![list("a", None)],
            allowed: vec!["shop.example".into()],
        };
        let result = use_ad_block(Mapping::new(), &settings);
        assert_eq!(
            result["rules"][0],
            "AND,((RULE-SET,phoenix-adblock-a),(NOT,((RULE-SET,phoenix-adblock-allowed-sites)))),REJECT"
        );
        assert_eq!(
            result["rule-providers"]["phoenix-adblock-allowed-sites"]["payload"][0],
            "+.shop.example"
        );
    }

    #[test]
    fn without_lists_or_with_malformed_rules_nothing_changes() {
        let list = BlocklistFiles {
            id: "a".into(),
            blocked: "a.txt".into(),
            allowed: None,
        };
        let settings = AdBlockSettings {
            lists: vec![list],
            allowed: Vec::new(),
        };
        for (config, settings) in [
            ("rules: ['MATCH,PROXY']", &AdBlockSettings::default()),
            ("rules: text", &settings),
            ("rule-providers: [a]", &settings),
        ] {
            assert_eq!(use_ad_block(mapping(config), settings), mapping(config));
        }
    }
}
