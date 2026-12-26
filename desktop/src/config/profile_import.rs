//! Read source snapshots and prepare edits without changing the profile index or any files.
use super::{IProfiles, PrfItem, mihomo_yaml, rules::RuleMetadata};
use anyhow::{Context as _, Result, ensure};
use phoenix_config_render::{SeqMap, add_local_nodes, copy_routing, new_nodes};
use phoenix_profile::subscription::share_links;
use serde_yaml_ng::{Mapping, Value};
use std::path::Path;
use tristr::alias::String;

pub(crate) struct NodeEdit {
    pub target: NodeTarget,
    pub content: String,
    pub check: Option<String>,
}

pub(crate) enum NodeTarget {
    File { uid: String, original: String },
    NewCompanion,
}

struct Files<'a> {
    root: &'a Path,
    profiles: &'a IProfiles,
}

struct RoutingSource {
    profile: Mapping,
    rules: SeqMap,
    metadata: RuleMetadata,
    groups: SeqMap,
    merge: Mapping,
}

impl RoutingSource {
    /// Copied groups keep their names because rules refer to them, so new nodes have to avoid these.
    fn reserved_groups(&self) -> SeqMap {
        SeqMap {
            append: [&self.profile, &self.merge]
                .into_iter()
                .filter_map(|source| source.get("proxy-groups")?.as_sequence())
                .flatten()
                .chain(&self.groups.prepend)
                .chain(&self.groups.append)
                .cloned()
                .collect(),
            ..SeqMap::default()
        }
    }
}

impl Files<'_> {
    fn read(&self, uid: &str, kinds: &[&str]) -> Result<String> {
        let item = self.profiles.get_item(uid)?;
        ensure!(
            item.itype.as_deref().is_some_and(|kind| kinds.contains(&kind)),
            "unexpected profile type"
        );
        let file = item.file.as_deref().context("profile filename is missing")?;
        Ok(std::fs::read_to_string(self.root.join(file))
            .with_context(|| format!("failed to read {file}"))?
            .into())
    }

    fn sequence(&self, uid: Option<&String>, kind: &str) -> Result<SeqMap> {
        let Some(uid) = uid.filter(|id| !id.is_empty()) else {
            return Ok(SeqMap::default());
        };
        sequence(&self.read(uid, &[kind])?)
    }

    /// Groups the merge files put in place, whose names new nodes have to avoid. A merge file with its
    /// own `proxies` replaces the whole list, so added nodes would never show up.
    fn merged_groups(&self, merge: Option<&String>) -> Result<Vec<Value>> {
        let mut groups = Vec::new();
        for uid in std::iter::once("Merge").chain(merge.map(String::as_str)) {
            let Ok(item) = self.profiles.get_item(uid) else {
                continue;
            };
            let Some(file) = item.file.as_deref().filter(|file| self.root.join(file).is_file()) else {
                continue;
            };
            for (key, value) in mapping(&self.read(uid, &["merge"])?)? {
                let key = key.as_str().unwrap_or_default();
                ensure!(
                    !key.eq_ignore_ascii_case("proxies"),
                    "`proxies` in {file} replaces every node of this profile. Add the nodes there, or remove that key."
                );
                if let (true, Value::Sequence(items)) = (key.eq_ignore_ascii_case("proxy-groups"), value) {
                    groups.extend(items);
                }
            }
        }
        Ok(groups)
    }

    fn routing_source(&self, uid: &str) -> Result<RoutingSource> {
        let item = self.profiles.get_item(uid)?;
        let profile = mapping(&self.read(uid, &["local", "remote"])?)?;
        let mut rule_doc = match item.current_rules().filter(|uid| !uid.is_empty()) {
            Some(uid) => mapping(&self.read(uid, &["rules"])?)?,
            None => Mapping::new(),
        };
        let metadata = RuleMetadata::take(&mut rule_doc)?;
        let rules = sequence_doc(rule_doc)?;
        let groups = self.sequence(item.current_groups(), "groups")?;
        let merge = match item
            .current_merge()
            .filter(|id| !id.is_empty() && id.as_str() != "Merge")
        {
            Some(uid) => mapping(&self.read(uid, &["merge"])?)?,
            None => Mapping::new(),
        };
        Ok(RoutingSource {
            profile,
            rules,
            metadata,
            groups,
            merge,
        })
    }
}

fn mapping(yaml: &str) -> Result<Mapping> {
    if yaml
        .lines()
        .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
    {
        return Ok(Mapping::new());
    }
    mihomo_yaml::parse_profile(yaml)?
        .into_mapping()?
        .context("expected a YAML mapping")
}

fn sequence(yaml: &str) -> Result<SeqMap> {
    sequence_doc(mapping(yaml)?)
}

fn sequence_doc(mut doc: Mapping) -> Result<SeqMap> {
    for key in ["prepend", "append", "delete"] {
        if doc.get(key).is_none_or(Value::is_null) {
            doc.insert(key.into(), Value::Sequence(Vec::new()));
        }
    }
    Ok(serde_yaml_ng::from_value(Value::Mapping(doc))?)
}

/// For remote profiles, keep the downloaded file intact. Its own merge supplies the copied
/// rules on every refresh and its proxy companion holds any manually added nodes.
pub(super) fn prepare_new(
    root: &Path,
    profiles: &IProfiles,
    item: &mut PrfItem,
    companions: &mut [PrfItem],
    links: Option<&str>,
    rules_from: Option<&str>,
) -> Result<String> {
    let mut destination = mapping(item.file_data.as_deref().context("profile content is missing")?)?;
    let remote = item.itype.as_deref() == Some("remote");
    let source = rules_from
        .map(|uid| Files { root, profiles }.routing_source(uid))
        .transpose()?;
    if let Some(links) = links {
        let mut reserved = source.as_ref().map_or_default(RoutingSource::reserved_groups);
        let nodes = share_links::parse_all(links)?;
        let merged = Files { root, profiles }.merged_groups(None)?;
        let has_groups = destination
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .is_some_and(|groups| !groups.is_empty());
        // The global merge file replaces the groups, so the default rule has to name one of its own.
        if !remote && source.is_none() && !has_groups && !merged.is_empty() {
            destination.insert("proxy-groups".into(), merged.clone().into());
        }
        reserved.append.extend(merged);
        let nodes = new_nodes(&destination, &SeqMap::default(), &reserved, nodes)?;
        if remote {
            let proxies = SeqMap {
                append: nodes.iter().cloned().map(Value::Mapping).collect(),
                ..SeqMap::default()
            };
            set_companion(companions, item.current_proxies(), mihomo_yaml::serialize(&proxies)?)?;
        }
        destination = add_local_nodes(destination, nodes);
    }
    if let Some(source) = source {
        let RoutingSource {
            profile,
            rules,
            metadata,
            groups,
            merge,
        } = source;
        if metadata != RuleMetadata::default() {
            let mut companion = mapping(crate::utils::tmpl::ITEM_RULES)?;
            metadata.write(&mut companion)?;
            set_companion(companions, item.current_rules(), mihomo_yaml::serialize(&companion)?)?;
        }
        let routing = copy_routing(profile, rules, groups, merge, &destination, remote)?;
        if remote {
            set_companion(companions, item.current_merge(), mihomo_yaml::serialize(&routing)?)?;
        }
        destination.extend(routing);
    }
    let yaml: String = mihomo_yaml::serialize(&destination)?.into();
    if !remote {
        item.file_data = Some(yaml.clone());
    }
    Ok(yaml)
}

fn set_companion(companions: &mut [PrfItem], uid: Option<&String>, body: std::string::String) -> Result<()> {
    let item = companions
        .iter_mut()
        .find(|item| item.uid.as_ref() == uid)
        .context("import requires a new profile extension")?;
    item.file_data = Some(body.into());
    Ok(())
}

/// Additions go to the profile's proxy extension. Rewriting the profile would drop the comments and
/// anchors of a local file, and the next refresh would drop the nodes of a remote one.
pub(crate) fn prepare_add(root: &Path, profiles: &IProfiles, uid: &str, links: &str) -> Result<NodeEdit> {
    let nodes = share_links::parse_all(links)?;
    let files = Files { root, profiles };
    let target = profiles.get_item(uid)?;
    let profile = mapping(&files.read(uid, &["local", "remote"])?)?;
    let mut groups = files.sequence(target.current_groups(), "groups")?;
    groups.append.extend(files.merged_groups(target.current_merge())?);
    let proxy_uid = target.current_proxies().filter(|id| !id.is_empty());
    let companion = proxy_uid.map(|uid| files.read(uid, &["proxies"])).transpose()?;
    let mut proxies = companion.as_deref().map(sequence).transpose()?.unwrap_or_default();
    let nodes = new_nodes(&profile, &proxies, &groups, nodes)?;
    // Inactive profiles get no runtime validation. Mihomo ignores the companion's
    // append key when given that file on its own, so check the pasted proxies as a profile.
    let check = if profiles.current.as_deref() == Some(uid) {
        None
    } else {
        #[derive(serde::Serialize)]
        struct Check<'a> {
            proxies: &'a [Mapping],
        }
        Some(mihomo_yaml::serialize(&Check { proxies: &nodes })?.into())
    };
    proxies.append.extend(nodes.into_iter().map(Value::Mapping));
    let target = match (proxy_uid, companion) {
        (Some(uid), Some(original)) => NodeTarget::File {
            uid: uid.clone(),
            original,
        },
        _ => NodeTarget::NewCompanion,
    };
    let content = mihomo_yaml::serialize(&proxies)?.into();
    Ok(NodeEdit { target, check, content })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PrfOption, prfitem::missing_companions};
    use std::{fs, mem::DropGuard};

    fn check_rule_metadata(item: &PrfItem, companions: &[PrfItem], profile: &Mapping) -> Result<()> {
        let rule_file = companions
            .iter()
            .find(|c| c.uid.as_ref() == item.current_rules())
            .and_then(|file| file.file_data.as_deref())
            .context("missing rule companion")?;
        let copied = mapping(rule_file)?;
        assert_eq!(copied["disabled"][0], "MATCH,Choose");
        assert_eq!(copied["notes"]["MATCH,Choose"], "fallback");
        assert!(!profile.contains_key("notes"));
        assert!(!profile.contains_key("disabled"));
        Ok(())
    }

    #[test]
    fn local_and_remote_imports_keep_profile_files_independent() -> Result<()> {
        let root = std::env::temp_dir().join(crate::utils::help::get_uid("phoenix-import-"));
        fs::create_dir(&root)?;
        let _cleanup = DropGuard::new(&root, |path| {
            let _ = fs::remove_dir_all(path);
        });
        let profiles: IProfiles = serde_yaml_ng::from_str(
            r"
items:
- {uid: R, type: remote, file: sub.yaml, option: {proxies: P, rules: S, merge: M}}
- {uid: L, type: local, file: local.yaml, option: {proxies: Q}}
- {uid: O, type: local, file: local.yaml}
- {uid: Q, type: proxies, file: added.yaml}
- {uid: S, type: rules, file: rules.yaml}
- {uid: P, type: proxies, file: proxies.yaml}
- {uid: M, type: merge, file: merge.yaml}
",
        )?;
        let source = r"
proxies: [{name: Original, type: trojan, password: private}]
proxy-groups: [{name: Choose, type: select, proxies: [Original, DIRECT]}]
rules: ['MATCH,Choose']
";
        fs::write(root.join("sub.yaml"), source)?;
        fs::write(root.join("local.yaml"), "# My notes\nproxies: []\n")?;
        fs::write(root.join("added.yaml"), "prepend: []\nappend: []\ndelete: []\n")?;
        fs::write(
            root.join("rules.yaml"),
            "prepend: ['RULE-SET,sites,Choose']\nappend: []\ndelete: []\ndisabled: ['MATCH,Choose']\nnotes: {'MATCH,Choose': fallback}",
        )?;
        fs::write(
            root.join("merge.yaml"),
            "rule-providers: {sites: {type: inline, behavior: domain, payload: [example.com]}}\nsecret: private",
        )?;
        let edits = "prepend: [{name: Local, password: private}]\nappend: []\ndelete: [Skip]";
        fs::write(root.join("proxies.yaml"), edits)?;
        let links = "trojan://example@127.0.0.1:443#One\nsocks5://127.0.0.1:1080#Two";
        let edit = prepare_add(&root, &profiles, "R", links)?;
        let NodeTarget::File { uid, .. } = edit.target else {
            anyhow::bail!("expected the subscription's own proxy extension")
        };
        assert_eq!(uid.as_str(), "P");
        let updated = sequence(&edit.content)?;
        let check = mapping(
            edit.check
                .as_deref()
                .context("expected validation of inactive subscription")?,
        )?;
        assert_eq!(check["proxies"].as_sequence(), Some(&updated.append));
        assert_eq!(updated.append.len(), 2);
        assert_eq!(updated.prepend[0]["name"], "Local");
        assert_eq!(updated.delete, ["Skip"]);
        let edit = prepare_add(&root, &profiles, "L", links)?;
        let NodeTarget::File { uid, .. } = edit.target else {
            anyhow::bail!("expected the local profile's own proxy extension")
        };
        assert_eq!(uid.as_str(), "Q");
        assert_eq!(sequence(&edit.content)?.append.len(), 2);
        let edit = prepare_add(&root, &profiles, "O", links)?;
        assert!(matches!(edit.target, NodeTarget::NewCompanion));

        for kind in ["remote", "local"] {
            let mut options = PrfOption::default();
            let mut companions = missing_companions(&mut options);
            let mut item = PrfItem {
                itype: Some(kind.into()),
                option: Some(options),
                file_data: Some("proxies: []".into()),
                ..PrfItem::default()
            };
            // A pasted name can match a copied group.
            let links = links.replace("#Two", "#Choose");
            let output = prepare_new(&root, &profiles, &mut item, &mut companions, Some(&links), Some("R"))?;
            let profile = mapping(&output)?;
            assert_eq!(profile["rules"][0], "RULE-SET,sites,Choose");
            assert_eq!(profile["rules"][1], "MATCH,Choose");
            assert_eq!(profile["rule-providers"]["sites"]["type"], "inline");
            assert_eq!(profile["proxies"][0]["name"], "One");
            assert!(!output.contains("private"));
            assert!(
                companions
                    .iter()
                    .all(|file| !file.file_data.as_deref().unwrap_or_default().contains("private"))
            );
            check_rule_metadata(&item, &companions, &profile)?;
            if kind == "remote" {
                assert_eq!(item.file_data.as_deref(), Some("proxies: []"));
                let body = |uid: Option<&String>| {
                    companions
                        .iter()
                        .find(|c| c.uid.as_ref() == uid)
                        .and_then(|file| file.file_data.as_deref())
                        .context("missing companion body")
                };
                assert_eq!(mapping(body(item.current_merge())?)?["rules"], profile["rules"]);
                assert_eq!(sequence(body(item.current_proxies())?)?.append[1]["name"], "Choose 2");
            } else {
                assert_eq!(item.file_data.as_deref(), Some(output.as_str()));
                assert_eq!(profile["proxy-groups"][0]["proxies"][0], "One");
            }
        }
        assert!(prepare_add(&root, &profiles, "R", "ss://bad").is_err());
        let renamed = prepare_add(&root, &profiles, "R", "socks5://127.0.0.1:1080#Local")?;
        assert_eq!(sequence(&renamed.content)?.append[0]["name"], "Local 2");
        assert_eq!(fs::read_to_string(root.join("sub.yaml"))?, source);
        Ok(())
    }

    /// Those groups are copied too, so their names are taken.
    #[test]
    fn new_nodes_avoid_groups_from_the_source_merge_file() -> Result<()> {
        let root = std::env::temp_dir().join(crate::utils::help::get_uid("phoenix-merge-"));
        fs::create_dir(&root)?;
        let _cleanup = DropGuard::new(&root, |path| {
            let _ = fs::remove_dir_all(path);
        });
        let profiles: IProfiles = serde_yaml_ng::from_str(
            "items: [{uid: L, type: local, file: local.yaml, option: {merge: M}}, {uid: M, type: merge, file: merge.yaml}]",
        )?;
        fs::write(root.join("local.yaml"), "proxies: [{name: Original}]")?;
        fs::write(
            root.join("merge.yaml"),
            "proxy-groups: [{name: Merged, type: select, proxies: [Original]}]\nrules: ['MATCH,Merged']",
        )?;
        let mut item = PrfItem {
            itype: Some("local".into()),
            file_data: Some("proxies: []".into()),
            ..PrfItem::default()
        };
        let links = "socks5://127.0.0.1:1080#Merged";
        let output = prepare_new(&root, &profiles, &mut item, &mut [], Some(links), Some("L"))?;
        assert_eq!(mapping(&output)?["proxies"][0]["name"], "Merged 2");
        Ok(())
    }

    #[test]
    fn new_nodes_respect_what_the_merge_files_define() -> Result<()> {
        let root = std::env::temp_dir().join(crate::utils::help::get_uid("phoenix-replaced-"));
        fs::create_dir(&root)?;
        let _cleanup = DropGuard::new(&root, |path| {
            let _ = fs::remove_dir_all(path);
        });
        let profiles: IProfiles = serde_yaml_ng::from_str(
            "items: [{uid: L, type: local, file: local.yaml, option: {merge: M}}, {uid: M, type: merge, file: own.yaml}, {uid: Merge, type: merge, file: Merge.yaml}]",
        )?;
        fs::write(root.join("local.yaml"), "proxies: []")?;
        let add = || prepare_add(&root, &profiles, "L", "socks5://127.0.0.1:1080#A");
        fs::write(root.join("own.yaml"), "mode: rule")?;
        assert!(add().is_ok());
        for file in ["own.yaml", "Merge.yaml"] {
            fs::write(root.join(file), "proxies: [{name: Only, type: direct}]")?;
            let message = add().err().context("the nodes would never appear")?.to_string();
            assert!(message.contains(file), "{message}");
            // Its groups stay in place, so a node cannot take one of their names.
            fs::write(
                root.join(file),
                "proxy-groups: [{name: A, type: select, proxies: [DIRECT]}]",
            )?;
            assert_eq!(sequence(&add()?.content)?.append[0]["name"], "A 2");
            fs::write(root.join(file), "")?;
        }

        // The global merge file replaces the groups of a new profile, so its default rule must use one of them.
        fs::write(
            root.join("Merge.yaml"),
            "proxy-groups: [{name: Choose, type: select, include-all: true}]",
        )?;
        let mut item = PrfItem {
            itype: Some("local".into()),
            file_data: Some("proxies: []\nproxy-groups: []\nrules: []".into()),
            ..PrfItem::default()
        };
        let links = "socks5://127.0.0.1:1080#A";
        let output = prepare_new(&root, &profiles, &mut item, &mut [], Some(links), None)?;
        assert_eq!(mapping(&output)?["rules"][0], "MATCH,Choose");
        Ok(())
    }
}
