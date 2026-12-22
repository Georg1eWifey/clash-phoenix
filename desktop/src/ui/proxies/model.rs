use crate::config::{IProfiles, IVerge};
use crate::core::manager::RunningMode;
use crate::enhance::proxy_chain::PREFIX as CHAIN_NODE_PREFIX;
use crate::ui::kit::tr;
use chrono::{DateTime, Local, Utc};
use clash_verge_profile::ProxyChain;
use clash_verge_proxy_view::{
    ProxyCapabilities, ProxyGroupView, ProxyMemberRef, ProxyMemberUnresolvedReason, ProxyNodeSource, ProxyNodeView,
    ProxyViewV1, RecordId,
};
use regex::{Regex, RegexBuilder};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::delay::GroupDelays;

pub(in crate::ui) const DEFAULT_LATENCY_URL: &str = "http://cp.cloudflare.com/generate_204";
pub(in crate::ui) const DEFAULT_LATENCY_TIMEOUT_MS: u32 = 10_000;
pub(in crate::ui) const IMPLAUSIBLE_DELAY_MS: u32 = 100_000;
pub(in crate::ui) const AUTO_LAYOUT_COLUMN: u8 = 6;

const PRESET_POLICIES: [&str; 5] = ["DIRECT", "REJECT", "REJECT-DROP", "PASS", "COMPATIBLE"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ClashModeKind {
    Rule,
    Global,
    Direct,
}

impl ClashModeKind {
    pub(in crate::ui) const ALL: [Self; 3] = [Self::Rule, Self::Global, Self::Direct];

    pub(in crate::ui) const fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Global => "global",
            Self::Direct => "direct",
        }
    }

    pub(in crate::ui) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rule" => Some(Self::Rule),
            "global" => Some(Self::Global),
            "direct" => Some(Self::Direct),
            _ => None,
        }
    }

    pub(in crate::ui) fn label(self) -> String {
        match self {
            Self::Rule => tr("proxies.page.modes.rule", "Rule"),
            Self::Global => tr("proxies.page.modes.global", "Global"),
            Self::Direct => tr("proxies.page.modes.direct", "Direct"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::ui) enum SortKind {
    #[default]
    Default,
    Delay,
    Name,
}

impl SortKind {
    pub(in crate::ui) const fn next(self) -> Self {
        match self {
            Self::Default => Self::Delay,
            Self::Delay => Self::Name,
            Self::Name => Self::Default,
        }
    }

    pub(in crate::ui) fn tooltip(self) -> String {
        match self {
            Self::Default => tr("proxies.page.tooltips.sortDefault", "Sort by default"),
            Self::Delay => tr("proxies.page.tooltips.sortDelay", "Sort by delay"),
            Self::Name => tr("proxies.page.tooltips.sortName", "Sort by name"),
        }
    }

    pub(in crate::ui) fn short_label(self) -> String {
        match self {
            Self::Default => tr("proxies.page.tooltips.sortDefault", "Default"),
            Self::Delay => tr("proxies.page.tooltips.sortDelay", "Delay"),
            Self::Name => tr("proxies.page.tooltips.sortName", "Name"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DelayTier {
    Good,
    Primary,
    Warn,
    Bad,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum DelayValue {
    Untested,
    Testing,
    Measured(u32),
    Timeout,
    Error,
}

impl DelayValue {
    pub(in crate::ui) const fn normalize(self, timeout_ms: u32) -> Self {
        match self {
            Self::Measured(ms) => {
                if ms > IMPLAUSIBLE_DELAY_MS {
                    Self::Error
                } else if ms == 0 || ms >= timeout_ms {
                    Self::Timeout
                } else {
                    Self::Measured(ms)
                }
            }
            other => other,
        }
    }

    pub(in crate::ui) const fn from_history_delay(raw: u16, timeout_ms: u32) -> Self {
        if raw == 0 {
            Self::Timeout
        } else {
            Self::Measured(raw as u32).normalize(timeout_ms)
        }
    }

    /// Measured delays ascending, then timeouts, errors, running and untested members.
    const fn sort_key(self, timeout_ms: u32) -> (u8, u32) {
        match self.normalize(timeout_ms) {
            Self::Measured(ms) => (0, ms),
            Self::Timeout => (1, 0),
            Self::Error => (2, 0),
            Self::Testing => (3, 0),
            Self::Untested => (4, 0),
        }
    }

    pub(in crate::ui) fn compare(self, other: Self, timeout_ms: u32) -> Ordering {
        self.sort_key(timeout_ms).cmp(&other.sort_key(timeout_ms))
    }

    pub(in crate::ui) const fn tier(self, timeout_ms: u32) -> DelayTier {
        match self.normalize(timeout_ms) {
            Self::Untested | Self::Testing => DelayTier::Neutral,
            Self::Timeout | Self::Error => DelayTier::Bad,
            Self::Measured(ms) => {
                if ms >= 400 {
                    DelayTier::Warn
                } else if ms >= 250 {
                    DelayTier::Primary
                } else {
                    DelayTier::Good
                }
            }
        }
    }

    pub(in crate::ui) fn format_label(self, timeout_ms: u32) -> String {
        match self.normalize(timeout_ms) {
            Self::Untested => "-".to_owned(),
            Self::Testing => "...".to_owned(),
            Self::Timeout => tr("shared.labels.timeout", "Timeout"),
            Self::Error => tr("shared.feedback.errors.label", "Error"),
            Self::Measured(ms) => format!("{ms} ms"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::ui) struct GroupHeadState {
    pub(in crate::ui) sort: SortKind,
    pub(in crate::ui) show_detail: bool,
    pub(in crate::ui) filter_text: String,
    pub(in crate::ui) match_case: bool,
    pub(in crate::ui) match_whole_word: bool,
    pub(in crate::ui) use_regex: bool,
    pub(in crate::ui) test_url: String,
    pub(in crate::ui) show_url_bar: bool,
}

impl Default for GroupHeadState {
    fn default() -> Self {
        Self {
            sort: SortKind::Default,
            show_detail: true,
            filter_text: String::new(),
            match_case: false,
            match_whole_word: false,
            use_regex: false,
            test_url: String::new(),
            show_url_bar: false,
        }
    }
}

#[derive(Clone, Copy)]
enum MemberTarget<'a> {
    Group(&'a ProxyGroupView),
    Node(&'a ProxyNodeView),
    Unresolved(ProxyMemberUnresolvedReason),
}

/// A group member read in place. Rows and probes over thousands of nodes stay free of copies.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Member<'a> {
    pub(in crate::ui) index: usize,
    pub(in crate::ui) name: &'a tristr::alias::String,
    target: MemberTarget<'a>,
}

impl<'a> Member<'a> {
    fn new(view: &'a ProxyViewV1, index: usize, member: &'a ProxyMemberRef) -> Self {
        let target = match member {
            ProxyMemberRef::Group { name } => find_group(view, name).map(MemberTarget::Group),
            ProxyMemberRef::Node { record_id, .. } => view.records.get(record_id).map(MemberTarget::Node),
            ProxyMemberRef::Unresolved { reason, .. } => Some(MemberTarget::Unresolved(*reason)),
        };
        Self {
            index,
            name: member.name(),
            target: target.unwrap_or(MemberTarget::Unresolved(ProxyMemberUnresolvedReason::Missing)),
        }
    }

    pub(in crate::ui) const fn is_unresolved(self) -> bool {
        matches!(self.target, MemberTarget::Unresolved(_))
    }

    pub(in crate::ui) const fn is_group(self) -> bool {
        matches!(self.target, MemberTarget::Group(_))
    }

    pub(in crate::ui) fn is_idle_chain(self) -> bool {
        matches!(self.target, MemberTarget::Node(node) if node.proxy_type.as_str() == "Chain")
    }

    pub(in crate::ui) fn supports_delay_check(self) -> bool {
        !self.is_unresolved() && !self.is_idle_chain() && !PRESET_POLICIES.contains(&self.name.as_str())
    }

    /// The node type, or why the member could not be resolved.
    pub(in crate::ui) fn proxy_type(self) -> &'a str {
        match self.target {
            MemberTarget::Group(group) => group.proxy_type.as_str(),
            MemberTarget::Node(node) => node.proxy_type.as_str(),
            MemberTarget::Unresolved(ProxyMemberUnresolvedReason::Missing) => "missing",
            MemberTarget::Unresolved(ProxyMemberUnresolvedReason::Ambiguous) => "ambiguous",
            MemberTarget::Unresolved(ProxyMemberUnresolvedReason::ProviderUnavailable) => "provider-unavailable",
        }
    }

    pub(in crate::ui) const fn capabilities(self) -> Option<&'a ProxyCapabilities> {
        match self.target {
            MemberTarget::Group(group) => Some(&group.capabilities),
            MemberTarget::Node(node) => Some(&node.capabilities),
            MemberTarget::Unresolved(_) => None,
        }
    }

    pub(in crate::ui) const fn last_delay(self) -> Option<u16> {
        match self.target {
            MemberTarget::Group(group) => group.last_delay,
            MemberTarget::Node(node) => node.last_delay,
            MemberTarget::Unresolved(_) => None,
        }
    }

    /// The node a member group currently uses.
    pub(in crate::ui) fn group_now(self) -> Option<&'a str> {
        match self.target {
            MemberTarget::Group(group) => group.now.as_deref(),
            MemberTarget::Node(_) | MemberTarget::Unresolved(_) => None,
        }
    }

    pub(in crate::ui) const fn provider(self) -> Option<&'a tristr::alias::String> {
        match self.target {
            MemberTarget::Node(ProxyNodeView {
                source: ProxyNodeSource::Provider { provider_name, .. },
                ..
            }) => Some(provider_name),
            _ => None,
        }
    }

    fn entry(self) -> MemberEntry {
        let has = |flag: fn(&ProxyCapabilities) -> bool| self.capabilities().is_some_and(flag);
        MemberEntry {
            name: self.name.as_str().to_owned(),
            proxy_type: self.proxy_type().to_owned(),
            history_delay: self.last_delay(),
            udp: has(|c| c.udp),
            xudp: has(|c| c.xudp),
            tfo: has(|c| c.tfo),
            mptcp: has(|c| c.mptcp),
            smux: has(|c| c.smux),
            group: self.is_group(),
            unresolved: self.is_unresolved(),
            provider: self.provider().cloned(),
            testable: self.supports_delay_check(),
        }
    }
}

/// An owned member for views that outlive the snapshot, such as menus.
#[derive(Clone, Debug)]
pub(in crate::ui) struct MemberEntry {
    pub(in crate::ui) name: String,
    pub(in crate::ui) proxy_type: String,
    pub(in crate::ui) history_delay: Option<u16>,
    pub(in crate::ui) udp: bool,
    pub(in crate::ui) xudp: bool,
    pub(in crate::ui) tfo: bool,
    pub(in crate::ui) mptcp: bool,
    pub(in crate::ui) smux: bool,
    group: bool,
    unresolved: bool,
    pub(super) provider: Option<tristr::alias::String>,
    pub(super) testable: bool,
}

impl MemberEntry {
    pub(in crate::ui) const fn is_unresolved(&self) -> bool {
        self.unresolved
    }

    pub(in crate::ui) const fn is_group(&self) -> bool {
        self.group
    }
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct GroupSummary {
    pub(in crate::ui) name: String,
    pub(in crate::ui) proxy_type: String,
    pub(in crate::ui) now: Option<String>,
    pub(in crate::ui) fixed: Option<String>,
    pub(in crate::ui) member_count: usize,
    pub(in crate::ui) chain_active_path: Option<String>,
    pub(in crate::ui) now_history_delay: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ProxyEmptyReason {
    NoSubscriptions,
    InactiveSubscription,
    CoreUnavailable,
    NoProxyInfo,
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct ChainOverviewEntry {
    pub(in crate::ui) group_name: String,
    pub(in crate::ui) nodes: Vec<String>,
    pub(in crate::ui) active: bool,
    pub(in crate::ui) editable: bool,
}

pub(in crate::ui) fn is_chain_node_name(name: &str) -> bool {
    name.starts_with(CHAIN_NODE_PREFIX)
}

pub(in crate::ui) fn is_selectable_group_type(proxy_type: &str) -> bool {
    matches!(proxy_type, "Selector" | "URLTest" | "Fallback")
}

pub(in crate::ui) fn is_chain_editable_group_type(proxy_type: &str) -> bool {
    matches!(proxy_type, "Selector" | "URLTest")
}

pub(in crate::ui) fn is_chain_active(group: Option<&ProxyGroupView>, chain: &ProxyChain) -> bool {
    group
        .and_then(|item| item.now.as_deref())
        .is_some_and(|now| now == chain.name.as_str())
}

pub(in crate::ui) fn find_group<'a>(view: &'a ProxyViewV1, name: &str) -> Option<&'a ProxyGroupView> {
    if view.global.as_ref().is_some_and(|g| g.name.as_str() == name) {
        return view.global.as_ref();
    }
    view.groups.iter().find(|group| group.name.as_str() == name)
}

pub(in crate::ui) fn current_profile_chains(
    profiles: Option<&IProfiles>,
) -> Option<&BTreeMap<tristr::alias::String, ProxyChain>> {
    let profiles = profiles?;
    let current_uid = profiles.current.as_ref()?;
    let item = profiles.get_item(current_uid).ok()?;
    Some(&item.proxy_chains)
}

pub(in crate::ui) fn current_profile_uid(profiles: Option<&IProfiles>) -> Option<String> {
    let profiles = profiles?;
    let uid = profiles.current.as_ref()?;
    let item = profiles.get_item(uid).ok()?;
    item.uid.as_ref().map(|id| id.as_str().to_owned())
}

pub(in crate::ui) fn resolve_profile_empty_reason(profiles: Option<&IProfiles>) -> Option<ProxyEmptyReason> {
    let profiles = profiles?;
    let items = profiles.items.as_deref().unwrap_or(&[]);
    let mut has_subscription = false;
    let mut has_active_subscription = false;
    let current = profiles.current.as_deref();

    for item in items {
        if matches!(item.itype.as_deref(), Some("remote" | "local")) {
            has_subscription = true;
            if current.is_some() && item.uid.as_deref() == current {
                has_active_subscription = true;
            }
        }
    }

    if !has_subscription {
        Some(ProxyEmptyReason::NoSubscriptions)
    } else if !has_active_subscription {
        Some(ProxyEmptyReason::InactiveSubscription)
    } else {
        None
    }
}

pub(in crate::ui) fn resolve_empty_list_reason(running_mode: RunningMode, has_view_error: bool) -> ProxyEmptyReason {
    if running_mode == RunningMode::NotRunning || has_view_error {
        ProxyEmptyReason::CoreUnavailable
    } else {
        ProxyEmptyReason::NoProxyInfo
    }
}

/// The first member called `name`, trying the group's own selection first.
pub(in crate::ui) fn find_member<'a>(
    view: &'a ProxyViewV1,
    group: &'a ProxyGroupView,
    name: &str,
) -> Option<Member<'a>> {
    let index = group
        .current
        .filter(|_| group.now.as_deref() == Some(name))
        .or_else(|| group.members.iter().position(|member| member.name().as_str() == name))?;
    member_at(view, group, index)
}

fn summarize_group(
    view: &ProxyViewV1,
    group: &ProxyGroupView,
    chains: Option<&BTreeMap<tristr::alias::String, ProxyChain>>,
    optimistic_now: Option<&str>,
) -> GroupSummary {
    let effective_now = optimistic_now
        .map(str::to_owned)
        .or_else(|| group.now.as_ref().map(|n| n.as_str().to_owned()));
    let chain_active_path = chains
        .and_then(|map| map.get(group.name.as_str()))
        .filter(|chain| effective_now.as_deref() == Some(chain.name.as_str()))
        .map(|chain| {
            chain
                .nodes
                .iter()
                .map(|node| node.as_str())
                .collect::<Vec<_>>()
                .join(" -> ")
        });
    let now_history_delay = effective_now
        .as_deref()
        .and_then(|now| find_member(view, group, now)?.last_delay());
    GroupSummary {
        name: group.name.as_str().to_owned(),
        proxy_type: group.proxy_type.as_str().to_owned(),
        now: effective_now,
        fixed: group.fixed.as_ref().map(|f| f.as_str().to_owned()),
        member_count: group.members.len(),
        chain_active_path,
        now_history_delay,
    }
}

pub(in crate::ui) fn resolve_visible_groups(
    view: &ProxyViewV1,
    mode: ClashModeKind,
    show_hidden: bool,
    chains: Option<&BTreeMap<tristr::alias::String, ProxyChain>>,
    optimistic_selections: &HashMap<String, String>,
) -> (Vec<GroupSummary>, usize) {
    match mode {
        ClashModeKind::Direct => (Vec::new(), 0),
        ClashModeKind::Rule => {
            let source_groups = if view.groups.is_empty() {
                view.global.as_slice()
            } else {
                &view.groups
            };
            let mut hidden_count = 0usize;
            let mut result = Vec::with_capacity(source_groups.len());
            for group in source_groups {
                let is_hidden = group.hidden == Some(true);
                if is_hidden {
                    hidden_count += 1;
                    if !show_hidden {
                        continue;
                    }
                }
                let optimistic = optimistic_selections.get(group.name.as_str()).map(String::as_str);
                result.push(summarize_group(view, group, chains, optimistic));
            }
            (result, hidden_count)
        }
        ClashModeKind::Global => {
            let Some(global) = view.global.as_ref() else {
                return (Vec::new(), 0);
            };
            let global_opt = optimistic_selections.get(global.name.as_str()).map(String::as_str);
            let global_summary = summarize_group(view, global, chains, global_opt);
            let child = global_summary
                .now
                .as_deref()
                .and_then(|now| view.groups.iter().find(|group| group.name.as_str() == now))
                .map(|child| {
                    let child_opt = optimistic_selections.get(child.name.as_str()).map(String::as_str);
                    summarize_group(view, child, chains, child_opt)
                });
            (std::iter::once(global_summary).chain(child).collect(), 0)
        }
    }
}

pub(in crate::ui) fn members<'a>(
    view: &'a ProxyViewV1,
    group: &'a ProxyGroupView,
) -> impl Iterator<Item = Member<'a>> + Clone {
    group
        .members
        .iter()
        .enumerate()
        .map(|(index, member)| Member::new(view, index, member))
}

pub(in crate::ui) fn member_at<'a>(
    view: &'a ProxyViewV1,
    group: &'a ProxyGroupView,
    index: usize,
) -> Option<Member<'a>> {
    Some(Member::new(view, index, group.members.get(index)?))
}

pub(in crate::ui) fn resolve_group_members(view: &ProxyViewV1, group: &ProxyGroupView) -> Vec<MemberEntry> {
    members(view, group).map(Member::entry).collect()
}

/// The dashboard needs the selected path on every refresh. Resolve the other
/// members only when opening a picker or starting a group delay check.
pub(in crate::ui) fn current_member(view: &ProxyViewV1, group: &ProxyGroupView) -> Option<MemberEntry> {
    member_at(view, group, group.current?).map(Member::entry)
}

pub(in crate::ui) fn node_entry(index: usize, name: String, node: &ProxyNodeView) -> MemberEntry {
    let name = name.into();
    Member {
        index,
        name: &name,
        target: MemberTarget::Node(node),
    }
    .entry()
}

/// Nodes the runtime config defines itself. A chain cannot dial through a provider's nodes.
pub(in crate::ui) fn chainable_nodes<'a>(
    view: &ProxyViewV1,
    runtime_names: impl Iterator<Item = &'a str>,
) -> HashSet<RecordId> {
    runtime_names
        .filter(|name| !is_chain_node_name(name))
        .filter_map(|name| view.records.core(name).map(|(id, _)| id))
        .collect()
}

/// Positions of the chainable nodes in `group`.
pub(in crate::ui) fn chain_candidates(group: &ProxyGroupView, chainable: &HashSet<RecordId>) -> Vec<(RecordId, usize)> {
    group
        .members
        .iter()
        .enumerate()
        .filter_map(|(index, member)| match member {
            ProxyMemberRef::Node { record_id, .. } if chainable.contains(record_id) => Some((*record_id, index)),
            _ => None,
        })
        .collect()
}

pub(in crate::ui) fn has_dialer_chain(view: &ProxyViewV1, exit: &ProxyNodeView, nodes: &[String]) -> bool {
    let Some(first) = nodes.first() else {
        return false;
    };
    let mut previous = exit.dialer_proxy.as_deref();
    for index in (1..nodes.len() - 1).rev() {
        let expected = format!("{} · {index}", exit.name.as_str());
        if previous != Some(expected.as_str()) {
            return false;
        }
        previous = view
            .records
            .core(&expected)
            .and_then(|(_, node)| node.dialer_proxy.as_deref());
    }
    previous == Some(first.as_str())
}

pub(in crate::ui) fn build_chain_overview(
    view: &ProxyViewV1,
    chains: Option<&BTreeMap<tristr::alias::String, ProxyChain>>,
) -> Vec<ChainOverviewEntry> {
    let Some(chains) = chains else {
        return Vec::new();
    };
    chains
        .iter()
        .map(|(name, chain)| {
            let group = find_group(view, name.as_str());
            ChainOverviewEntry {
                group_name: name.as_str().to_owned(),
                nodes: chain.nodes.iter().map(|node| node.as_str().to_owned()).collect(),
                active: is_chain_active(group, chain),
                editable: group.is_some_and(|g| is_chain_editable_group_type(g.proxy_type.as_str())),
            }
        })
        .collect()
}

pub(in crate::ui) fn chain_available_groups(view: &ProxyViewV1) -> Vec<String> {
    view.groups
        .iter()
        .filter(|group| is_chain_editable_group_type(group.proxy_type.as_str()))
        .map(|group| group.name.as_str().to_owned())
        .collect()
}

enum DelayFilterOp {
    Eq,
    Lt,
    Gt,
}

enum DelayFilterTarget {
    Error,
    Timeout,
    Millis(u32),
}

fn parse_delay_filter(query: &str) -> Option<(DelayFilterOp, DelayFilterTarget)> {
    let lower = query.to_ascii_lowercase();
    let rest = lower.strip_prefix("delay")?;
    let (op, value_str) = if let Some(v) = rest.strip_prefix('=') {
        (DelayFilterOp::Eq, v)
    } else if let Some(v) = rest.strip_prefix('<') {
        (DelayFilterOp::Lt, v)
    } else {
        let v = rest.strip_prefix('>')?;
        (DelayFilterOp::Gt, v)
    };
    let target = match value_str.trim() {
        "error" => DelayFilterTarget::Error,
        "timeout" => DelayFilterTarget::Timeout,
        digits => DelayFilterTarget::Millis(digits.parse::<u32>().ok()?),
    };
    Some((op, target))
}

fn matches_delay_filter(delay: DelayValue, timeout_ms: u32, op: &DelayFilterOp, target: &DelayFilterTarget) -> bool {
    let normalized = delay.normalize(timeout_ms);
    match (op, target) {
        (DelayFilterOp::Eq, DelayFilterTarget::Error) => normalized == DelayValue::Error,
        (DelayFilterOp::Eq, DelayFilterTarget::Timeout) => normalized == DelayValue::Timeout,
        (DelayFilterOp::Eq, DelayFilterTarget::Millis(ms)) => normalized == DelayValue::Measured(*ms),
        (DelayFilterOp::Lt, DelayFilterTarget::Millis(ms)) => {
            matches!(normalized, DelayValue::Measured(actual) if actual <= *ms)
        }
        (DelayFilterOp::Gt, DelayFilterTarget::Millis(ms)) => match normalized {
            DelayValue::Measured(actual) => actual >= *ms,
            DelayValue::Timeout | DelayValue::Error => true,
            DelayValue::Untested | DelayValue::Testing => false,
        },
        (DelayFilterOp::Lt, DelayFilterTarget::Timeout) => {
            matches!(normalized, DelayValue::Measured(_) | DelayValue::Timeout)
        }
        (DelayFilterOp::Gt, DelayFilterTarget::Timeout) => {
            matches!(normalized, DelayValue::Timeout | DelayValue::Error)
        }
        (DelayFilterOp::Lt, DelayFilterTarget::Error) => {
            matches!(
                normalized,
                DelayValue::Measured(_) | DelayValue::Timeout | DelayValue::Error
            )
        }
        (DelayFilterOp::Gt, DelayFilterTarget::Error) => normalized == DelayValue::Error,
    }
}

enum Filter<'a> {
    All,
    Delay(DelayFilterOp, DelayFilterTarget),
    Type(String),
    Pattern(Regex),
    Exact(&'a str),
    IgnoreCase(String),
}

impl<'a> Filter<'a> {
    /// `None` when the user's expression is not a valid pattern.
    fn parse(head: &'a GroupHeadState) -> Option<Self> {
        let query = head.filter_text.trim();
        if query.is_empty() {
            return Some(Self::All);
        }
        if let Some((op, target)) = parse_delay_filter(query) {
            return Some(Self::Delay(op, target));
        }
        if let Some((prefix, kind)) = query.split_once('=')
            && prefix.eq_ignore_ascii_case("type")
        {
            return Some(Self::Type(kind.trim().to_ascii_lowercase()));
        }
        let pattern = |text: &str| {
            RegexBuilder::new(text)
                .case_insensitive(!head.match_case)
                .build()
                .ok()
                .map(Self::Pattern)
        };
        if head.use_regex {
            pattern(query)
        } else if head.match_whole_word {
            pattern(&format!(r"\b{}\b", regex::escape(query)))
        } else {
            let folded = query.to_lowercase();
            // Folding a name only yields lowercase letters and, for İ, a combining dot. Other text needs no folding.
            let folds = !head.match_case && folded.contains(|c: char| c.is_lowercase() || c == '\u{307}');
            Some(if folds {
                Self::IgnoreCase(folded)
            } else {
                Self::Exact(query)
            })
        }
    }

    fn keeps(&self, member: Member<'_>, delays: &GroupDelays<'_>) -> bool {
        let name = member.name.as_str();
        match self {
            Self::All => true,
            Self::Delay(op, target) => matches_delay_filter(delays.of(member), delays.timeout_ms, op, target),
            Self::Type(needle) => member.proxy_type().to_ascii_lowercase().contains(needle),
            Self::Pattern(regex) => regex.is_match(name),
            Self::Exact(needle) => name.contains(needle),
            // The needle is lowercase, so a verbatim match needs no folded copy of the name.
            Self::IgnoreCase(needle) => name.contains(needle) || name.to_lowercase().contains(needle),
        }
    }
}

/// Whether new measurements can change which rows are shown, or their order.
pub(in crate::ui) fn rows_follow_delays(head: &GroupHeadState) -> bool {
    head.sort == SortKind::Delay || parse_delay_filter(head.filter_text.trim()).is_some()
}

/// Positions of the rows to show, in order. `None` when the filter is not a valid pattern.
pub(in crate::ui) fn filter_and_sort<'a>(
    members: impl Iterator<Item = Member<'a>>,
    head: &GroupHeadState,
    delays: &GroupDelays<'_>,
) -> Option<Vec<usize>> {
    let filter = Filter::parse(head)?;
    let members = members.filter(|member| filter.keeps(*member, delays));
    let mut rows: Vec<usize> = match head.sort {
        SortKind::Default => members.map(|member| member.index).collect(),
        SortKind::Delay => {
            let mut keyed: Vec<_> = members
                .map(|member| (delays.of(member).sort_key(delays.timeout_ms), member.index))
                .collect();
            keyed.sort_unstable();
            keyed.into_iter().map(|(_, index)| index).collect()
        }
        SortKind::Name => {
            let mut keyed: Vec<_> = members
                .map(|member| (member.name.to_lowercase(), member.name.as_str(), member.index))
                .collect();
            keyed.sort_unstable();
            keyed.into_iter().map(|(_, _, index)| index).collect()
        }
    };
    rows.shrink_to_fit();
    Some(rows)
}

pub(in crate::ui) fn is_valid_test_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    url::Url::parse(trimmed).is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
}

pub(in crate::ui) fn default_latency_url(verge: Option<&IVerge>) -> String {
    verge
        .and_then(|cfg| cfg.default_latency_test.as_deref())
        .map(str::trim)
        .filter(|url| is_valid_test_url(url))
        .unwrap_or(DEFAULT_LATENCY_URL)
        .to_owned()
}

pub(in crate::ui) fn effective_latency_timeout(verge: Option<&IVerge>) -> u32 {
    verge
        .and_then(|cfg| cfg.default_latency_timeout)
        .filter(|value| *value > 0)
        .map_or(DEFAULT_LATENCY_TIMEOUT_MS, |value| value as u32)
}

pub(in crate::ui) fn effective_test_url(custom_url: &str, group_url: Option<&str>, verge: Option<&IVerge>) -> String {
    let custom = custom_url.trim();
    if is_valid_test_url(custom) {
        return custom.to_owned();
    }
    if let Some(group_url) = group_url.map(str::trim).filter(|url| is_valid_test_url(url)) {
        return group_url.to_owned();
    }
    default_latency_url(verge)
}

pub(in crate::ui) fn calculate_columns(viewport_width_px: f32, config_col: Option<u8>, has_side_pane: bool) -> usize {
    if let Some(col) = config_col
        && (1..=5).contains(&col)
    {
        return usize::from(col);
    }
    let effective = if has_side_pane {
        (viewport_width_px - 260.0).max(260.0)
    } else {
        viewport_width_px
    };
    if effective > 1500.0 {
        5
    } else if effective > 1160.0 {
        4
    } else if effective > 840.0 {
        3
    } else if effective >= 480.0 {
        2
    } else {
        1
    }
}

pub(in crate::ui) fn format_bytes(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_owned();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit_index = 0usize;
    while value >= 1024.0 && unit_index + 1 < UNITS.len() {
        value /= 1024.0;
        unit_index += 1;
    }
    if unit_index == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit_index])
    }
}

pub(in crate::ui) fn format_expire(expire_secs: i64) -> String {
    if expire_secs <= 0 {
        return "-".to_owned();
    }
    DateTime::<Utc>::from_timestamp(expire_secs, 0).map_or_else(
        || "-".to_owned(),
        |dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string(),
    )
}

pub(in crate::ui) fn format_relative_time(raw: Option<&str>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "-".to_owned();
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return raw.to_owned();
    };
    let elapsed = Utc::now().signed_duration_since(parsed.with_timezone(&Utc));
    let secs = elapsed.num_seconds();
    if secs < 0 {
        return parsed.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
    }
    if secs < 60 {
        return format!("{secs}s ago");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = hours / 24;
    if days < 30 {
        return format!("{days}d ago");
    }
    parsed.with_timezone(&Local).format("%Y-%m-%d").to_string()
}

pub(in crate::ui) fn strategy_tooltip(proxy_type: &str) -> Option<String> {
    match proxy_type.to_ascii_lowercase().as_str() {
        "selector" | "select" => Some(tr(
            "proxies.components.enums.strategies.select",
            "Select proxy manually",
        )),
        "urltest" | "url-test" => Some(tr(
            "proxies.components.enums.strategies.url-test",
            "Select proxy based on URL test delay",
        )),
        "fallback" => Some(tr(
            "proxies.components.enums.strategies.fallback",
            "Switch to another proxy on error",
        )),
        "loadbalance" | "load-balance" => Some(tr(
            "proxies.components.enums.strategies.load-balance",
            "Distribute proxy based on load balancing",
        )),
        "relay" => Some(tr(
            "proxies.components.enums.strategies.relay",
            "Pass through the defined proxy chain",
        )),
        _ => None,
    }
}

pub(in crate::ui) fn policy_tooltip(name: &str) -> Option<String> {
    match name {
        "DIRECT" => Some(tr(
            "proxies.components.enums.policies.DIRECT",
            "Data goes directly outbound (DIRECT)",
        )),
        "REJECT" => Some(tr(
            "proxies.components.enums.policies.REJECT",
            "Intercepts requests (REJECT)",
        )),
        "REJECT-DROP" => Some(tr(
            "proxies.components.enums.policies.REJECT-DROP",
            "Discards requests (REJECT-DROP)",
        )),
        "PASS" => Some(tr(
            "proxies.components.enums.policies.PASS",
            "Skips this rule when matched (PASS)",
        )),
        _ => None,
    }
}

pub(in crate::ui) fn tr_count(key: &str, fallback: &str, count: usize) -> String {
    tr(key, fallback).replace("{{count}}", &count.to_string())
}

pub(in crate::ui) fn tr_name(key: &str, fallback: &str, name: &str) -> String {
    tr(key, fallback).replace("{{name}}", name)
}

pub(in crate::ui) fn tr_name_message(key: &str, fallback: &str, name: &str, message: &str) -> String {
    tr(key, fallback)
        .replace("{{name}}", name)
        .replace("{{message}}", message)
}

pub(in crate::ui) fn tr_message(key: &str, fallback: &str, message: &str) -> String {
    tr(key, fallback).replace("{{message}}", message)
}

#[cfg(test)]
mod filter_tests {
    use super::{DelayValue, GroupHeadState, SortKind, filter_and_sort, find_group, find_member, members};
    use crate::ui::proxies::delay::DelayStore;
    use clash_verge_proxy_view::{DelayHistory, ProxyCapabilities, ProxySnapshot, ProxyViewInput, ProxyViewV1};

    fn proxy(all: Option<&[&str]>, history: &[u16]) -> ProxySnapshot {
        ProxySnapshot {
            dialer_proxy: None,
            name: "".into(),
            proxy_type: if all.is_some() { "Selector" } else { "Trojan" }.into(),
            all: all.map(|names| names.iter().map(|name| (*name).into()).collect()),
            fixed: None,
            hidden: None,
            icon: None,
            now: all.map(|_| "香港 B".into()),
            test_url: None,
            id: None,
            history: history
                .iter()
                .map(|delay| DelayHistory {
                    time: "".into(),
                    delay: *delay,
                })
                .collect(),
            capabilities: ProxyCapabilities {
                udp: false,
                xudp: false,
                tfo: false,
                mptcp: false,
                smux: false,
            },
        }
    }

    fn view() -> ProxyViewV1 {
        let nodes: [(&str, &[u16]); 6] = [
            ("tokyo", &[]),
            ("香港 B", &[90, 300]),
            ("Tokyo", &[0]),
            ("香港 a", &[300]),
            ("DIRECT", &[]),
            ("busy", &[10]),
        ];
        let names = nodes.map(|(name, _)| name);
        let mut proxies: std::collections::HashMap<_, _> = nodes
            .into_iter()
            .map(|(name, history)| (name.into(), proxy(None, history)))
            .collect();
        proxies.insert("Pick".into(), proxy(Some(&names), &[]));
        ProxyViewInput {
            runtime_group_order: vec!["Pick".into()],
            group_scopes: Default::default(),
            proxies,
            providers: None,
        }
        .into_view()
    }

    #[test]
    fn rows_keep_member_order_among_equals_and_live_delays_replace_history() -> anyhow::Result<()> {
        let view = view();
        let group = find_group(&view, "Pick").ok_or_else(|| anyhow::anyhow!("missing group"))?;
        let mut delays = DelayStore::default();
        delays.set("Pick", "busy", DelayValue::Testing);
        delays.set("Other", "tokyo", DelayValue::Measured(1));
        let rows = |filter_text: &str, sort: SortKind| {
            let head = GroupHeadState {
                filter_text: filter_text.into(),
                sort,
                ..GroupHeadState::default()
            };
            filter_and_sort(members(&view, group), &head, &delays.group("Pick", 1500))
        };

        assert_eq!(rows("", SortKind::Delay), Some(vec![1, 3, 2, 5, 0, 4]));
        assert_eq!(rows("", SortKind::Name), Some(vec![5, 4, 2, 0, 3, 1]));
        assert_eq!(rows("香港", SortKind::Default), Some(vec![1, 3]));
        assert_eq!(rows("TOKYO", SortKind::Default), Some(vec![0, 2]));
        assert_eq!(rows("delay>200", SortKind::Default), Some(vec![1, 2, 3]));
        assert_eq!(find_member(&view, group, "香港 B").map(|member| member.index), Some(1));
        assert_eq!(
            find_member(&view, group, "busy").and_then(|member| member.last_delay()),
            Some(10)
        );
        Ok(())
    }

    #[test]
    fn accepts_multibyte_queries_crossing_the_type_prefix_boundary() {
        let head = GroupHeadState {
            filter_text: "東京".into(),
            ..GroupHeadState::default()
        };
        let rows = filter_and_sort(std::iter::empty(), &head, &DelayStore::default().group("", 1500));
        assert_eq!(rows, Some(Vec::new()));
    }
}
