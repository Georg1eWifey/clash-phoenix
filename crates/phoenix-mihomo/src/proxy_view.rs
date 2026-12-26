//! The proxies of the controller as the app shows them, resolved against the runtime configuration.

mod groups;
mod records;

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::sync::Arc;

pub use groups::{parent_selector, runtime_groups, tray_group_order};
pub use records::{ProxyRecords, RecordId, RecordKey};
use serde::{Serialize, Serializer};
use serde_yaml_ng::Mapping;
use tristr::alias::String;

use crate::models::{Proxies, Proxy, ProxyProvider, ProxyProviders, SubScriptionInfo, VehicleType};

pub struct ProxyViewInput {
    pub runtime_group_order: Vec<String>,
    pub group_scopes: BTreeMap<String, GroupScope>,
    pub proxies: Proxies,
    /// `None` when the core could not list them.
    pub providers: Option<ProxyProviders>,
}

/// Resolves both responses against `config`. Only a failure to list the proxies is an error.
pub async fn load_proxy_view(
    config: Option<&Mapping>,
    proxies: impl Future<Output = crate::Result<Proxies>>,
    providers: impl Future<Output = crate::Result<ProxyProviders>>,
) -> crate::Result<ProxyViewV1> {
    let (runtime_group_order, group_scopes) = runtime_groups(config);
    let (proxies, providers) = tokio::join!(proxies, providers);
    Ok(ProxyViewInput {
        runtime_group_order,
        group_scopes,
        proxies: proxies?,
        providers: providers.ok(),
    }
    .into_view())
}

/// The providers a group draws from (Mihomo order) and its `exclude-type` entries.
pub struct GroupScope {
    pub providers: Vec<String>,
    pub exclude_types: Vec<String>,
    /// Members a group with providers names itself. Its `filter` does not apply to them.
    pub proxies: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyViewV1 {
    pub schema_version: u8,
    pub order_source: ProxyViewOrderSource,
    pub provider_state: ProxyViewProviderState,
    pub global: Option<ProxyGroupView>,
    /// Name of the built-in DIRECT node, a key of `records`.
    pub direct: Option<String>,
    pub groups: Vec<ProxyGroupView>,
    pub records: ProxyRecords,
    pub providers: Vec<ProxyProviderView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyViewOrderSource {
    Runtime,
    Fallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyViewProviderState {
    Ready,
    Unavailable,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ProxyCapabilities {
    pub udp: bool,
    pub xudp: bool,
    pub tfo: bool,
    pub mptcp: bool,
    pub smux: bool,
}

impl ProxyCapabilities {
    const fn of(proxy: &Proxy) -> Self {
        Self {
            udp: proxy.udp,
            xudp: proxy.xudp,
            tfo: proxy.tfo,
            mptcp: proxy.mptcp,
            smux: proxy.smux,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyGroupView {
    pub name: String,
    #[serde(rename = "type")]
    pub proxy_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_url: Option<String>,
    /// Latest delay in the Core's history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delay: Option<u16>,
    #[serde(flatten)]
    pub capabilities: ProxyCapabilities,
    pub members: ProxyMembers,
    /// Position of `now` in `members`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<usize>,
}

/// Groups that list the same members share one allocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyMembers(Arc<[ProxyMemberRef]>);

impl ProxyMembers {
    pub fn as_slice(&self) -> &[ProxyMemberRef] {
        &self.0
    }
}

impl Deref for ProxyMembers {
    type Target = [ProxyMemberRef];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> IntoIterator for &'a ProxyMembers {
    type Item = &'a ProxyMemberRef;
    type IntoIter = std::slice::Iter<'a, ProxyMemberRef>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<const N: usize> PartialEq<[ProxyMemberRef; N]> for ProxyMembers {
    fn eq(&self, other: &[ProxyMemberRef; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Serialize for ProxyMembers {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyNodeView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialer_proxy: Option<String>,
    pub name: String,
    #[serde(rename = "type")]
    pub proxy_type: String,
    /// Latest delay in the Core's history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delay: Option<u16>,
    #[serde(flatten)]
    pub capabilities: ProxyCapabilities,
    pub source: ProxyNodeSource,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProxyNodeSource {
    Core {
        #[serde(rename = "proxyName")]
        proxy_name: String,
    },
    Provider {
        #[serde(rename = "providerName")]
        provider_name: String,
        #[serde(rename = "proxyName")]
        proxy_name: String,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProxyMemberRef {
    Group {
        name: String,
    },
    Node {
        name: String,
        #[serde(rename = "recordId")]
        record_id: RecordId,
    },
    Unresolved {
        name: String,
        reason: ProxyMemberUnresolvedReason,
    },
}

impl ProxyMemberRef {
    pub const fn name(&self) -> &String {
        match self {
            Self::Group { name } | Self::Node { name, .. } | Self::Unresolved { name, .. } => name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ProxyMemberUnresolvedReason {
    #[serde(rename = "missing")]
    Missing,
    #[serde(rename = "ambiguous")]
    Ambiguous,
    #[serde(rename = "provider-unavailable")]
    ProviderUnavailable,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyProviderView {
    pub name: String,
    pub vehicle_type: ProxyProviderVehicleType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription_info: Option<SubScriptionInfo>,
    pub node_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ProxyProviderVehicleType {
    #[serde(rename = "HTTP")]
    Http,
    #[serde(rename = "File")]
    File,
    #[serde(rename = "Inline")]
    Inline,
}

impl ProxyProviderVehicleType {
    /// Mihomo also lists its own compatible providers, which no user declared.
    const fn declared(vehicle: &VehicleType) -> Option<Self> {
        match vehicle {
            VehicleType::HTTP => Some(Self::Http),
            VehicleType::File => Some(Self::File),
            VehicleType::Inline => Some(Self::Inline),
            VehicleType::Compatible | VehicleType::Unknown(_) => None,
        }
    }
}

/// What a member name refers to. Groups win over nodes.
enum Named {
    Group,
    Nodes {
        core: Option<RecordId>,
        /// Same-name nodes in provider order.
        providers: Vec<RecordId>,
    },
}

struct MemberResolver<'a> {
    group_scopes: &'a BTreeMap<String, GroupScope>,
    records: &'a ProxyRecords,
    names: &'a HashMap<String, Named>,
    provider_available: bool,
    /// Lists that resolve alike in every group.
    lists: Vec<ProxyMembers>,
}

impl MemberResolver<'_> {
    /// Same-name records in the order Mihomo lists them in `group`: `use` order, after `exclude-type`.
    fn scoped_candidates(&self, group: &str, candidates: &[RecordId]) -> Vec<RecordId> {
        let Some(scope) = self.group_scopes.get(group) else {
            return Vec::new();
        };
        let nodes = || candidates.iter().filter_map(|id| Some((*id, self.records.get(id)?)));
        scope
            .providers
            .iter()
            .flat_map(|provider| {
                nodes().filter(move |(_, node)| {
                    matches!(&node.source, ProxyNodeSource::Provider { provider_name, .. } if provider_name == provider)
                })
            })
            .filter(|(_, node)| {
                !scope
                    .exclude_types
                    .iter()
                    .any(|excluded| excluded.eq_ignore_ascii_case(node.proxy_type.as_str()))
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// The nodes behind every occurrence of a shared name in `group`: its own Core nodes come before
    /// those of its providers.
    fn occurrences(
        &self,
        group: &str,
        name: &str,
        listed: usize,
        core: Option<RecordId>,
        providers: &[RecordId],
    ) -> Vec<RecordId> {
        let scoped = self.scoped_candidates(group, providers);
        let named = self.group_scopes.get(group).map_or(0, |scope| {
            scope.proxies.iter().filter(|proxy| proxy.as_str() == name).count()
        });
        let own = named.max(listed.saturating_sub(scoped.len()));
        core.into_iter().cycle().take(own).chain(scoped).collect()
    }

    fn members(&mut self, group: &str, listed: &[std::string::String]) -> ProxyMembers {
        let shared = self.lists.iter().find(|list| {
            list.len() == listed.len()
                && list
                    .iter()
                    .zip(listed)
                    .all(|(member, name)| member.name().as_str() == name)
        });
        if let Some(list) = shared {
            return list.clone();
        }

        let mut counts = HashMap::new();
        for name in listed.iter().map(std::string::String::as_str) {
            if matches!(self.names.get(name), Some(Named::Nodes { core, providers }) if usize::from(core.is_some()) + providers.len() > 1)
            {
                *counts.entry(name).or_insert(0) += 1;
            }
        }
        let mut scoped = HashMap::new();
        let members = listed
            .iter()
            .map(|name| self.resolve(group, name, &counts, &mut scoped))
            .collect();
        let members = ProxyMembers(members);
        // The group's scope chose these members, so another group may resolve the same names differently.
        if scoped.is_empty() {
            self.lists.push(members.clone());
        }
        members
    }

    fn resolve<'n>(
        &self,
        group: &str,
        name: &'n str,
        counts: &HashMap<&str, usize>,
        scoped: &mut HashMap<&'n str, (usize, Vec<RecordId>)>,
    ) -> ProxyMemberRef {
        let Some((known, named)) = self.names.get_key_value(name) else {
            let reason = if self.provider_available {
                ProxyMemberUnresolvedReason::Missing
            } else {
                ProxyMemberUnresolvedReason::ProviderUnavailable
            };
            return ProxyMemberRef::Unresolved {
                name: name.into(),
                reason,
            };
        };
        let record_id = match named {
            Named::Group => return ProxyMemberRef::Group { name: known.clone() },
            Named::Nodes { core, providers } => match (core, providers.as_slice()) {
                (Some(record_id), []) | (None, [record_id]) => Some(*record_id),
                _ => {
                    // The n-th occurrence in Mihomo's member list selects the n-th candidate.
                    let (occurrence, scoped) = scoped.entry(name).or_insert_with(|| {
                        let listed = counts.get(name).copied().unwrap_or_default();
                        (0, self.occurrences(group, name, listed, *core, providers))
                    });
                    let record_id = scoped.get(*occurrence).or_else(|| scoped.first()).copied();
                    *occurrence += 1;
                    record_id
                }
            },
        };
        // Reuse the text already held by the record.
        let name = known.clone();
        match record_id {
            Some(record_id) => ProxyMemberRef::Node { name, record_id },
            None => ProxyMemberRef::Unresolved {
                name,
                reason: ProxyMemberUnresolvedReason::Ambiguous,
            },
        }
    }
}

impl ProxyViewInput {
    pub fn into_view(self) -> ProxyViewV1 {
        let Self {
            runtime_group_order,
            group_scopes,
            proxies,
            providers,
        } = self;
        let provider_state = if providers.is_some() {
            ProxyViewProviderState::Ready
        } else {
            ProxyViewProviderState::Unavailable
        };

        let mut core_groups = BTreeMap::new();
        let mut core_nodes = Vec::with_capacity(proxies.proxies.len());
        for (name, proxy) in proxies.proxies {
            let name = shareable(&name.into());
            if proxy.all.is_some() {
                core_groups.insert(name, proxy);
            } else {
                let source = ProxyNodeSource::Core {
                    proxy_name: name.clone(),
                };
                core_nodes.push(build_node(name, proxy, source));
            }
        }
        let mut records = ProxyRecords::new(core_nodes);
        let mut names = HashMap::with_capacity(core_groups.len() + records.len());
        names.extend(records.core_ids().map(|(name, id)| {
            let node = Named::Nodes {
                core: Some(id),
                providers: Vec::new(),
            };
            (name.clone(), node)
        }));
        names.extend(core_groups.keys().map(|name| (name.clone(), Named::Group)));
        let providers = build_providers(providers, &mut records, &mut names);

        let mut resolver = MemberResolver {
            group_scopes: &group_scopes,
            records: &records,
            names: &names,
            provider_available: provider_state == ProxyViewProviderState::Ready,
            lists: Vec::new(),
        };
        let global = core_groups
            .remove("GLOBAL")
            .map(|proxy| build_group("GLOBAL".into(), proxy, &mut resolver));
        let (groups, order_source) = build_ordered_groups(core_groups, runtime_group_order, &mut resolver);
        let direct = records.core("DIRECT").map(|(_, node)| node.name.clone());

        ProxyViewV1 {
            schema_version: 1,
            order_source,
            provider_state,
            global,
            direct,
            groups,
            records,
            providers,
        }
    }
}

/// Text adopted from a response is uniquely owned and copied by every clone. Its first clone is shared.
fn shareable(text: &String) -> String {
    text.clone()
}

/// Members never reach a provider node behind a group of the same name, so only the rest get records.
fn build_providers(
    providers: Option<ProxyProviders>,
    records: &mut ProxyRecords,
    names: &mut HashMap<String, Named>,
) -> Vec<ProxyProviderView> {
    let mut providers: Vec<(_, ProxyProvider, _)> = providers
        .into_iter()
        .flat_map(|response| response.providers)
        .filter_map(|(name, provider)| {
            let vehicle_type = ProxyProviderVehicleType::declared(&provider.vehicle_type)?;
            Some((name, provider, vehicle_type))
        })
        .collect();
    providers.sort_unstable_by(|(a, ..), (b, ..)| a.cmp(b));

    let mut views = Vec::with_capacity(providers.len());
    for (name, provider, vehicle_type) in providers {
        let name = shareable(&name.into());
        let node_count = provider.proxies.len();
        for mut proxy in provider.proxies {
            let known = names.get_mut(proxy.name.as_str());
            if matches!(known, Some(Named::Group)) {
                continue;
            }
            let proxy_name = shareable(&std::mem::take(&mut proxy.name).into());
            let source = ProxyNodeSource::Provider {
                provider_name: name.clone(),
                proxy_name: proxy_name.clone(),
            };
            let record_id = records.push(build_node(proxy_name.clone(), proxy, source));
            if let Some(Named::Nodes { providers, .. }) = known {
                providers.push(record_id);
            } else {
                let node = Named::Nodes {
                    core: None,
                    providers: vec![record_id],
                };
                names.insert(proxy_name, node);
            }
        }
        views.push(ProxyProviderView {
            name,
            vehicle_type,
            updated_at: provider.updated_at.map(Into::into),
            subscription_info: provider.subscription_info,
            node_count,
        });
    }
    records.shrink_to_fit();
    views
}

fn last_delay(proxy: &Proxy) -> Option<u16> {
    proxy.history.last().map(|entry| entry.delay)
}

fn build_group(name: String, proxy: Proxy, resolver: &mut MemberResolver<'_>) -> ProxyGroupView {
    let members = resolver.members(&name, proxy.all.as_deref().unwrap_or_default());
    let current = proxy
        .now
        .as_ref()
        .and_then(|now| members.iter().position(|member| member.name().as_str() == now));

    ProxyGroupView {
        name,
        last_delay: last_delay(&proxy),
        capabilities: ProxyCapabilities::of(&proxy),
        proxy_type: proxy.proxy_type.as_str().into(),
        now: proxy.now.map(Into::into),
        // The core reports an automatic group that nothing pins as an empty name.
        fixed: proxy.fixed.filter(|name| !name.is_empty()).map(Into::into),
        hidden: proxy.hidden,
        icon: proxy.icon.map(Into::into),
        test_url: proxy.test_url.map(Into::into),
        members,
        current,
    }
}

fn build_node(name: String, proxy: Proxy, source: ProxyNodeSource) -> ProxyNodeView {
    ProxyNodeView {
        last_delay: last_delay(&proxy),
        capabilities: ProxyCapabilities::of(&proxy),
        dialer_proxy: (!proxy.dialer_proxy.is_empty()).then(|| proxy.dialer_proxy.into()),
        name,
        proxy_type: proxy.proxy_type.as_str().into(),
        source,
    }
}

fn build_ordered_groups(
    mut core_groups: BTreeMap<String, Proxy>,
    runtime_group_order: Vec<String>,
    resolver: &mut MemberResolver<'_>,
) -> (Vec<ProxyGroupView>, ProxyViewOrderSource) {
    let mut groups = Vec::with_capacity(core_groups.len());
    for name in runtime_group_order {
        if let Some(proxy) = core_groups.remove(&name) {
            groups.push(build_group(name, proxy, resolver));
        }
    }

    let order_source = if groups.is_empty() {
        ProxyViewOrderSource::Fallback
    } else {
        ProxyViewOrderSource::Runtime
    };
    groups.extend(
        core_groups
            .into_iter()
            .map(|(name, proxy)| build_group(name, proxy, resolver)),
    );
    (groups, order_source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Error,
        models::{DelayHistory, ProxyType},
    };
    use std::future::ready;

    fn node(name: &str, proxy_type: ProxyType) -> Proxy {
        Proxy {
            name: name.into(),
            proxy_type,
            history: [120, 80]
                .into_iter()
                .map(|delay| DelayHistory {
                    delay,
                    ..Default::default()
                })
                .collect(),
            udp: true,
            ..Default::default()
        }
    }

    fn group(members: &[&str], now: &str) -> Proxy {
        Proxy {
            all: Some(members.iter().map(|name| (*name).into()).collect()),
            now: Some(now.into()),
            ..node("", ProxyType::Selector)
        }
    }

    fn provider(nodes: &[&str]) -> ProxyProvider {
        ProxyProvider {
            vehicle_type: VehicleType::HTTP,
            proxies: nodes.iter().map(|name| node(name, ProxyType::Trojan)).collect(),
            ..Default::default()
        }
    }

    fn view(groups: &[(&str, &[&str])], providers: &[(&str, &[&str])]) -> ProxyViewV1 {
        let mut proxies: HashMap<_, _> = ["DIRECT", "Core"]
            .into_iter()
            .map(|name| (name.into(), node(name, ProxyType::Direct)))
            .collect();
        proxies.insert("Picker".into(), group(&["Core", "twin", "twin", "gone"], "twin"));
        proxies.extend(
            groups
                .iter()
                .map(|(name, _)| ((*name).into(), group(&["Core", "twin", "twin", "gone"], "twin"))),
        );
        ProxyViewInput {
            runtime_group_order: groups.iter().map(|(name, _)| (*name).into()).collect(),
            group_scopes: groups
                .iter()
                .map(|(name, used)| {
                    let scope = GroupScope {
                        providers: used.iter().map(|name| (*name).into()).collect(),
                        exclude_types: Vec::new(),
                        proxies: Vec::new(),
                    };
                    ((*name).into(), scope)
                })
                .collect(),
            proxies: Proxies { proxies },
            providers: Some(ProxyProviders {
                providers: providers
                    .iter()
                    .map(|(name, nodes)| ((*name).into(), provider(nodes)))
                    .collect(),
            }),
        }
        .into_view()
    }

    fn owners<'a>(view: &'a ProxyViewV1, group: &ProxyGroupView) -> Vec<&'a str> {
        group
            .members
            .iter()
            .map(|member| match member {
                ProxyMemberRef::Node { record_id, .. } => match view.records.get(record_id).map(|node| &node.source) {
                    Some(ProxyNodeSource::Provider { provider_name, .. }) => provider_name.as_str(),
                    Some(ProxyNodeSource::Core { .. }) => "core",
                    None => "dangling",
                },
                ProxyMemberRef::Group { .. } => "group",
                ProxyMemberRef::Unresolved { .. } => "unresolved",
            })
            .collect()
    }

    #[test]
    fn equal_lists_resolve_same_name_nodes_within_each_groups_own_scope() {
        let view = view(
            &[("A", &["x", "y"]), ("B", &["y"]), ("C", &[])],
            &[("x", &["twin", "Core"]), ("y", &["twin"])],
        );
        let (a, b, c, picker) = (&view.groups[0], &view.groups[1], &view.groups[2], &view.groups[3]);
        // Nothing but the provider can have put "Core" into the first group.
        assert_eq!(owners(&view, a), ["x", "x", "y", "unresolved"]);
        assert_eq!(owners(&view, b), ["core", "y", "y", "unresolved"]);
        assert_eq!(owners(&view, c), ["core", "unresolved", "unresolved", "unresolved"]);
        assert_eq!(owners(&view, picker), owners(&view, c));
        assert_eq!(a.current, Some(1));
        assert_eq!(view.providers.iter().map(|p| p.node_count).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn equal_lists_without_scoped_members_share_storage() {
        let view = view(&[("A", &["x"]), ("B", &["y"])], &[("x", &["twin"]), ("y", &[])]);
        let (a, b) = (&view.groups[0], &view.groups[1]);
        assert_eq!(owners(&view, a), ["core", "x", "x", "unresolved"]);
        assert!(std::ptr::eq(a.members.as_slice(), b.members.as_slice()));
    }

    #[test]
    fn core_nodes_are_found_by_name_and_provider_nodes_only_by_id() {
        let view = view(&[("A", &["x"])], &[("x", &["twin", "Core"])]);
        let direct = view.direct.as_ref().and_then(|name| view.records.get(name.as_str()));
        assert_eq!(direct.map(|node| node.name.as_str()), Some("DIRECT"));
        assert_eq!(direct.and_then(|node| node.last_delay), Some(80));
        assert!(view.records.core("Core").is_some());
        assert!(view.records.core("twin").is_none());
        assert_eq!(view.records.len(), 4);
    }

    #[test]
    fn a_name_of_config_and_provider_nodes_resolves_in_the_order_of_the_core() -> Result<(), serde_yaml_ng::Error> {
        let config = serde_yaml_ng::from_str(
            "proxy-providers: {b: {}, a: {}}\n\
             proxy-groups:\n\
             - {name: own, proxies: [Same, DIRECT], use: [b, a]}\n\
             - {name: used, use: [a, b]}\n\
             - {name: all, proxies: [Same], include-all: true}\n\
             - {name: filtered, proxies: [Same], use: [a], filter: Other}\n\
             - {name: plain, proxies: [Same]}",
        )?;
        let (runtime_group_order, group_scopes) = runtime_groups(Some(&config));
        // As Mihomo v1.19.35 lists them.
        let groups: [(&str, &[&str]); 5] = [
            ("own", &["Same", "DIRECT", "Same", "Same"]),
            ("used", &["Same", "Same"]),
            ("all", &["Same", "Same", "Same", "Same"]),
            ("filtered", &["Same"]),
            ("plain", &["Same"]),
        ];
        let mut proxies: HashMap<_, _> = ["DIRECT", "Same"]
            .into_iter()
            .map(|name| (name.into(), node(name, ProxyType::Direct)))
            .collect();
        proxies.extend(groups.map(|(name, members)| (name.into(), group(members, "Same"))));
        let view = ProxyViewInput {
            runtime_group_order,
            group_scopes,
            proxies: Proxies { proxies },
            providers: Some(ProxyProviders {
                providers: ["a", "b"].map(|name| (name.into(), provider(&["Same"]))).into(),
            }),
        }
        .into_view();
        let owners: Vec<_> = view.groups.iter().map(|group| owners(&view, group)).collect();
        assert_eq!(
            owners,
            [
                vec!["core", "core", "b", "a"],
                vec!["a", "b"],
                vec!["core", "core", "a", "b"],
                vec!["core"],
                vec!["core"],
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn only_a_pinned_group_has_a_fixed_member() -> Result<(), Box<dyn std::error::Error>> {
        let proxies = r#"{"proxies":{
            "Auto":{"type":"URLTest","all":["A"],"fixed":""},
            "Pinned":{"type":"URLTest","all":["A"],"fixed":"A"},
            "A":{"type":"Direct"}
        }}"#;
        let view = load_proxy_view(
            None,
            ready(Ok(serde_json::from_str(proxies)?)),
            ready(Err(Error::FailedResponse("providers unavailable".into()))),
        )
        .await?;
        let fixed = |name: &str| {
            view.groups
                .iter()
                .find(|group| group.name.as_str() == name)
                .and_then(|group| group.fixed.as_deref())
        };
        assert_eq!(view.groups.len(), 2);
        assert_eq!(fixed("Auto"), None);
        assert_eq!(fixed("Pinned"), Some("A"));
        Ok(())
    }

    #[tokio::test]
    async fn preserves_scoped_members_and_global_when_providers_are_unavailable()
    -> Result<(), Box<dyn std::error::Error>> {
        let config = serde_yaml_ng::from_str(
            "proxy-providers: {z: {}, a: {}}\n\
             proxy-groups:\n\
             - {name: GLOBAL}\n\
             - {name: Select, use: [a]}\n\
             - {name: Another}\n\
             - {name: Select, use: [a], include-all-providers: true, exclude-type: Direct}",
        )?;
        let proxies = r#"{"proxies":{
            "GLOBAL":{"type":"Selector","all":["Select"]},
            "Select":{"type":"Selector","all":["shared"]},
            "Another":{"type":"Selector","all":[]}
        }}"#;
        let providers = serde_json::from_str(
            r#"{"providers":{
                "a":{"vehicleType":"HTTP","proxies":[{"name":"shared","type":"Direct"}]},
                "z":{"vehicleType":"File","proxies":[{"name":"shared","type":"Shadowsocks"}]}
            }}"#,
        )?;

        let available = load_proxy_view(
            Some(&config),
            ready(Ok(serde_json::from_str(proxies)?)),
            ready(Ok(providers)),
        )
        .await?;
        let unavailable = load_proxy_view(
            Some(&config),
            ready(Ok(serde_json::from_str(proxies)?)),
            ready(Err(Error::FailedResponse("providers unavailable".into()))),
        )
        .await?;

        for view in [&available, &unavailable] {
            assert_eq!(
                view.global.as_ref().map(|global| global.members.as_slice()),
                Some([ProxyMemberRef::Group { name: "Select".into() }].as_slice())
            );
            assert_eq!(view.groups.len(), 2);
            assert_eq!(view.groups[1].name.as_str(), "Another");
            assert_eq!(view.groups[0].name.as_str(), "Select");
        }

        assert_eq!(available.provider_state, ProxyViewProviderState::Ready);
        let [ProxyMemberRef::Node { record_id, .. }] = available.groups[0].members.as_slice() else {
            return Err("expected the scoped provider member".into());
        };
        assert_eq!(
            available.records.get(record_id).map(|record| &record.source),
            Some(&ProxyNodeSource::Provider {
                provider_name: "z".into(),
                proxy_name: "shared".into(),
            })
        );
        assert_eq!(unavailable.provider_state, ProxyViewProviderState::Unavailable);
        assert_eq!(
            unavailable.groups[0].members,
            [ProxyMemberRef::Unresolved {
                name: "shared".into(),
                reason: ProxyMemberUnresolvedReason::ProviderUnavailable,
            }]
        );
        Ok(())
    }
}
