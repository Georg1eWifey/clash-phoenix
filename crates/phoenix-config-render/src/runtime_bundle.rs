//! Plans the files a runtime configuration needs beside it.

mod error;
pub mod readback;

pub use error::RuntimeBundleError;

use crate::mihomo_yaml;
use phoenix_logging::{Type, logging};
use serde_yaml_ng::{Mapping, Value};
use sha2::{Digest as _, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf, Prefix};
use tristr::TriStr;

const PROVIDER_SECTIONS: [&str; 2] = ["proxy-providers", "rule-providers"];

pub const GEO_ASSETS: &[&str] = &[
    "Country.mmdb",
    "ASN.mmdb",
    "geoip.dat",
    "geosite.dat",
    "geoip.metadb",
    "GeoSite.dat",
];

/// Provider identity used by the runtime config and core API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteProviderRef {
    pub section: &'static str,
    pub name: String,
    pub destination: TriStr,
    pub url: String,
}

pub struct RuntimeAsset {
    pub source: String,
    pub destination: TriStr,
}

pub struct RuntimeBundlePlan<'a> {
    /// The caller's own text unless a path in it had to be rewritten.
    pub yaml: Cow<'a, str>,
    pub assets: Vec<RuntimeAsset>,
    pub remote_providers: Vec<RemoteProviderRef>,
}

type Result<T> = std::result::Result<T, RuntimeBundleError>;

/// Collects the files `config` refers to below `config_root` and points it at their bundled copies.
///
/// `yaml` is the serialized form of `config`, if the caller already has it.
pub fn collect_runtime_bundle<'a>(
    config: &Mapping,
    yaml: Option<&'a str>,
    config_root: &Path,
) -> Result<RuntimeBundlePlan<'a>> {
    let config_root = std::fs::canonicalize(config_root)?;
    let mut bundled = Cow::Borrowed(config);
    let mut assets = Vec::new();
    let mut destinations = HashSet::new();
    let mut remote_providers = Vec::new();

    // Remote URLs let the service decide whether a core download cache remains reusable.
    for section in PROVIDER_SECTIONS {
        let Some(providers) = config.get(section).and_then(Value::as_mapping) else {
            continue;
        };
        for (name, provider) in providers {
            let destination = plan_provider(
                section,
                name,
                provider,
                &config_root,
                &mut destinations,
                Some(&mut assets),
                &mut remote_providers,
            )?;
            if let Some(destination) = destination
                && provider.get("path").and_then(Value::as_str) != Some(destination.as_str())
            {
                bundled.to_mut()[section][name]["path"] = Value::String(destination);
            }
        }
    }
    collect_ssh_private_keys(config, &mut bundled, &config_root, &mut destinations, &mut assets);
    for filename in GEO_ASSETS {
        let source = config_root.join(filename);
        if source.is_file() && destinations.insert(TriStr::from(*filename)) {
            assets.push(RuntimeAsset {
                source: std::fs::canonicalize(&source)?.to_string_lossy().into_owned(),
                destination: (*filename).into(),
            });
        }
    }

    let yaml = match (&bundled, yaml) {
        (Cow::Borrowed(_), Some(yaml)) => Cow::Borrowed(yaml),
        _ => Cow::Owned(mihomo_yaml::serialize(bundled.as_ref())?),
    };
    Ok(RuntimeBundlePlan {
        yaml,
        assets,
        remote_providers,
    })
}

pub fn remote_providers_of(config: &Mapping, config_root: &Path) -> Result<Vec<RemoteProviderRef>> {
    let config_root = std::fs::canonicalize(config_root)?;
    let mut destinations = HashSet::new();
    let mut remote_providers = Vec::new();
    for section in PROVIDER_SECTIONS {
        let Some(providers) = config.get(section).and_then(Value::as_mapping) else {
            continue;
        };
        for (name, provider) in providers {
            plan_provider(
                section,
                name,
                provider,
                &config_root,
                &mut destinations,
                None,
                &mut remote_providers,
            )?;
        }
    }
    Ok(remote_providers)
}

#[derive(Default)]
struct ProviderPathOwners {
    remote: BTreeMap<String, Vec<(&'static str, Value)>>,
    local: bool,
}

pub fn resolve_provider_path_conflicts(config: &mut Mapping, config_root: &Path) -> Result<()> {
    let config_root = std::fs::canonicalize(config_root)?;
    let mut paths = BTreeMap::<TriStr, ProviderPathOwners>::new();
    let mut reserved: HashSet<TriStr> = GEO_ASSETS.iter().copied().map(TriStr::from).collect();
    for section in PROVIDER_SECTIONS {
        let Some(providers) = config.get(section).and_then(Value::as_mapping) else {
            continue;
        };
        for (name, provider) in providers {
            let Some(raw_path) = provider.get("path").and_then(Value::as_str) else {
                continue;
            };
            let is_remote = provider.get("type").and_then(Value::as_str) == Some("http");
            let destination = if is_remote {
                provider_destination(&config_root, raw_path)
            } else {
                local_provider_source(&config_root, raw_path)
                    .and_then(|source| destination_below_root(&config_root, &source))
                    .or_else(|_| provider_destination(&config_root, raw_path))
            };
            let Ok(destination) = destination else {
                continue;
            };
            let destination = TriStr::from(destination.as_str());
            reserved.insert(destination.clone());
            let owners = paths.entry(destination).or_default();
            match (is_remote, provider.get("url").and_then(Value::as_str)) {
                (true, Some(url)) => owners
                    .remote
                    .entry(url.to_owned())
                    .or_default()
                    .push((section, name.clone())),
                _ => owners.local = true,
            }
        }
    }

    for (destination, owners) in paths {
        if owners.local || owners.remote.len() < 2 {
            continue;
        }
        // Allocate every source in a conflict group, so declaration order cannot select a cache's owner.
        for (url, providers) in owners.remote {
            let replacement = allocate_provider_destination(&destination, &url, &mut reserved);
            for (section, name) in providers {
                config[section][&name]["path"] = Value::String(replacement.clone());
                logging!(
                    warn,
                    Type::Config,
                    "provider {section}/{name:?} shared cache {destination:?} with another source; using {replacement:?}"
                );
            }
        }
    }
    Ok(())
}

fn allocate_provider_destination(destination: &str, url: &str, reserved: &mut HashSet<TriStr>) -> String {
    let mut digest = Sha256::new();
    digest.update(destination.as_bytes());
    digest.update([0]);
    digest.update(url.as_bytes());
    let digest = digest.finalize().iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    let path = Path::new(destination);
    let extension = path
        .extension()
        .map_or_default(|ext| format!(".{}", ext.to_string_lossy()));
    let mut suffix = String::new();
    let mut sequence = 0;
    loop {
        let candidate = path
            .with_file_name(format!("cvr-{digest}{suffix}{extension}"))
            .to_string_lossy()
            .replace('\\', "/");
        if reserved.insert(TriStr::from(candidate.as_str())) {
            return candidate;
        }
        sequence += 1;
        suffix = format!("-{sequence}");
    }
}

fn plan_provider(
    section: &'static str,
    name: &Value,
    provider: &Value,
    config_root: &Path,
    destinations: &mut HashSet<TriStr>,
    assets: Option<&mut Vec<RuntimeAsset>>,
    remote_providers: &mut Vec<RemoteProviderRef>,
) -> Result<Option<String>> {
    let Some(raw_path) = provider
        .as_mapping()
        .and_then(|provider| provider.get("path"))
        .and_then(Value::as_str)
    else {
        return Ok(None);
    };
    // Match mihomo's `type` classification and leave malformed-but-accepted providers untouched.
    let is_remote = provider.get("type").and_then(Value::as_str) == Some("http");
    let url = provider.get("url").and_then(Value::as_str);
    let destination = match (is_remote, url) {
        (true, Some(url)) => {
            let destination = provider_destination(config_root, raw_path)?;
            // Reserve remote destinations too; copied and downloaded files must not collide.
            let reserved = TriStr::from(destination.as_str());
            if destinations.insert(reserved.clone()) {
                remote_providers.push(RemoteProviderRef {
                    section,
                    name: name.as_str().unwrap_or_default().to_owned(),
                    destination: reserved,
                    url: url.to_owned(),
                });
            } else {
                match remote_providers
                    .iter()
                    .find(|declared| declared.destination == destination)
                {
                    Some(declared) if declared.url == url => {}
                    Some(_) => return Err(RuntimeBundleError::DifferentSources(destination)),
                    None => return Err(RuntimeBundleError::DuplicateDestination(destination)),
                }
            }
            destination
        }
        (true, None) => {
            logging!(
                warn,
                Type::Config,
                "remote provider {name:?} declares no url; leaving its path to the core"
            );
            return Ok(None);
        }
        (false, _) => {
            let Ok(source) = local_provider_source(config_root, raw_path) else {
                logging!(
                    warn,
                    Type::Config,
                    "local provider {name:?} is unavailable at {raw_path:?}; leaving its path to the core"
                );
                return Ok(None);
            };
            let destination = destination_below_root(config_root, &source)?;
            let reserved = TriStr::from(destination.as_str());
            if destinations.insert(reserved.clone()) {
                if let Some(assets) = assets {
                    assets.push(RuntimeAsset {
                        source: source.to_string_lossy().into_owned(),
                        destination: reserved,
                    });
                }
            } else if remote_providers.iter().any(|provider| provider.destination == reserved) {
                return Err(RuntimeBundleError::DuplicateDestination(destination));
            }
            destination
        }
    };
    Ok(Some(destination))
}

/// Stages file-based ssh keys, which mihomo resolves against the core home directory.
fn collect_ssh_private_keys(
    config: &Mapping,
    bundled: &mut Cow<'_, Mapping>,
    config_root: &Path,
    destinations: &mut HashSet<TriStr>,
    assets: &mut Vec<RuntimeAsset>,
) {
    // mihomo parses `payload` for every provider type, eagerly as fallback proxies for file and http.
    let mut proxy_lists = Vec::new();
    for (key, value) in config {
        match key.as_str() {
            Some("proxies") => proxy_lists.extend(value.as_sequence().map(|proxies| (None, proxies))),
            Some("proxy-providers") => proxy_lists.extend(
                value
                    .as_mapping()
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, provider)| Some((Some(name), provider.get("payload")?.as_sequence()?))),
            ),
            _ => {}
        }
    }

    let proxies = proxy_lists.into_iter().flat_map(|(provider, proxies)| {
        let entries = proxies.iter().enumerate();
        entries.filter_map(move |(index, proxy)| Some((provider, index, proxy.as_mapping()?)))
    });
    for (provider, index, proxy) in proxies {
        if proxy.get("type").and_then(Value::as_str) != Some("ssh") {
            continue;
        }
        // mihomo reads any value containing "PRIVATE KEY" as inline key material.
        let Some(raw_path) = proxy
            .get("private-key")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty() && !key.contains("PRIVATE KEY") && is_local_path(key))
        else {
            continue;
        };
        let Some(source) = local_provider_source(config_root, raw_path)
            .ok()
            .filter(|source| source.is_file())
        else {
            let name = proxy.get("name").and_then(Value::as_str).unwrap_or_default();
            logging!(
                warn,
                Type::Config,
                "ssh proxy {name:?} private key is unavailable below the config root; leaving it to the core"
            );
            continue;
        };
        // A root-level alias keeps the user's path away from service name rules and mihomo's inline-key test.
        let source = source.to_string_lossy().into_owned();
        let destination = allocate_provider_destination("ssh-private-key", &source, destinations);
        assets.push(RuntimeAsset {
            source,
            destination: TriStr::from(destination.as_str()),
        });
        let bundled = bundled.to_mut();
        let proxies = match provider {
            Some(name) => &mut bundled["proxy-providers"][name]["payload"],
            None => &mut bundled["proxies"],
        };
        proxies[index]["private-key"] = Value::String(destination);
    }
}

/// Resolving a UNC or device path would authenticate to its server, so those stay with the core.
fn is_local_path(raw_path: &str) -> bool {
    match Path::new(raw_path).components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    }
}

fn local_provider_source(config_root: &Path, raw_path: &str) -> Result<PathBuf> {
    let path = Path::new(raw_path);
    let source = if path.is_absolute() {
        path.to_path_buf()
    } else {
        config_root.join(path)
    };
    let canonical_source =
        std::fs::canonicalize(&source).map_err(|error| RuntimeBundleError::LocalProviderUnavailable {
            path: source,
            source: error,
        })?;
    canonical_source
        .strip_prefix(config_root)
        .map_err(|_| RuntimeBundleError::LocalProviderOutsideRoot(canonical_source.clone()))?;
    Ok(canonical_source)
}

fn provider_destination(config_root: &Path, raw_path: &str) -> Result<String> {
    let path = Path::new(raw_path);
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(RuntimeBundleError::DestinationOutsideRuntime);
    }
    if path.is_absolute() {
        let normalized = canonicalize_with_missing_tail(path)?;
        destination_below_root(config_root, &normalized)
    } else {
        normalized_destination(path)
    }
}

fn canonicalize_with_missing_tail(path: &Path) -> Result<PathBuf> {
    let mut ancestor = path;
    let mut tail = Vec::new();
    while !ancestor.exists() {
        let name = ancestor
            .file_name()
            .ok_or_else(|| RuntimeBundleError::MissingAncestor(path.to_owned()))?;
        tail.push(name.to_owned());
        ancestor = ancestor
            .parent()
            .ok_or_else(|| RuntimeBundleError::MissingAncestor(path.to_owned()))?;
    }
    let mut normalized = std::fs::canonicalize(ancestor)?;
    for component in tail.iter().rev() {
        normalized.push(component);
    }
    Ok(normalized)
}

fn destination_below_root(config_root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(config_root)
        .map_err(|_| RuntimeBundleError::ProviderOutsideRoot(path.to_owned()))?;
    normalized_destination(relative)
}

fn normalized_destination(relative: &Path) -> Result<String> {
    let mut destination = PathBuf::with_capacity(relative.as_os_str().len());
    for component in relative.components() {
        match component {
            Component::Normal(component) => destination.push(component),
            Component::CurDir => {}
            _ => return Err(RuntimeBundleError::LocalDestinationOutsideRuntime),
        }
    }
    if destination.as_os_str().is_empty() {
        return Err(RuntimeBundleError::EmptyDestination);
    }
    let destination = destination
        .into_os_string()
        .into_string()
        .unwrap_or_else(|path| path.to_string_lossy().into_owned());
    if destination.contains('\\') {
        Ok(destination.replace('\\', "/"))
    } else {
        Ok(destination)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteProviderRef, RuntimeAsset, collect_runtime_bundle, remote_providers_of, resolve_provider_path_conflicts,
    };
    use serde_yaml_ng::{Mapping, Value};
    use std::{borrow::Cow, path::Path};

    struct Bundle {
        config: Value,
        assets: Vec<RuntimeAsset>,
        remote_providers: Vec<RemoteProviderRef>,
    }

    fn collect(config_file: &Path) -> Result<Bundle, Box<dyn std::error::Error>> {
        let yaml = std::fs::read_to_string(config_file)?;
        let config: Mapping = serde_yaml_ng::from_str(&yaml)?;
        let root = config_file.parent().ok_or("the config has no directory")?;
        let plan = collect_runtime_bundle(&config, Some(&yaml), root)?;
        Ok(Bundle {
            config: serde_yaml_ng::from_str(&plan.yaml)?,
            assets: plan.assets,
            remote_providers: plan.remote_providers,
        })
    }

    #[test]
    fn the_given_text_is_reused_until_a_path_is_rewritten() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-bundle-reuse-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let parse = |path: &str| {
            serde_yaml_ng::from_str::<Mapping>(&format!(
                "mode: rule\nrule-providers: {{a: {{type: http, url: 'https://one.example/a', path: {path}}}}}"
            ))
        };

        let config = parse("rules/a.yaml")?;
        let kept = collect_runtime_bundle(&config, Some("as written"), &root)?;
        assert!(matches!(kept.yaml, Cow::Borrowed("as written")));
        assert_eq!(kept.remote_providers.len(), 1);
        let serialized = collect_runtime_bundle(&config, None, &root)?;
        assert_eq!(serde_yaml_ng::from_str::<Mapping>(&serialized.yaml)?, config);

        let relative = parse("./rules/a.yaml")?;
        let rewritten = collect_runtime_bundle(&relative, Some("as written"), &root)?;
        assert_eq!(serde_yaml_ng::from_str::<Mapping>(&rewritten.yaml)?, config);
        assert_eq!(relative, parse("./rules/a.yaml")?);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn ssh_keys_are_staged_for_the_proxy_that_names_them() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-bundle-ssh-{}", std::process::id()));
        std::fs::create_dir_all(root.join("keys"))?;
        std::fs::write(root.join("keys/own"), "own")?;
        std::fs::write(root.join("keys/provided"), "provided")?;
        let config_file = root.join("config.yaml");
        std::fs::write(
            &config_file,
            "proxies:\n\
             - {name: plain, type: direct}\n\
             - {name: own, type: ssh, private-key: keys/own}\n\
             - {name: inline, type: ssh, private-key: BEGIN PRIVATE KEY}\n\
             - {name: missing, type: ssh, private-key: keys/missing}\n\
             proxy-providers:\n  p: {type: inline, payload: [{name: other, type: direct}, {name: provided, type: ssh, private-key: ./keys/provided}]}\n",
        )?;

        let bundle = collect(&config_file)?;

        let proxies = &bundle.config["proxies"];
        let payload = &bundle.config["proxy-providers"]["p"]["payload"];
        for (index, (key, file)) in [
            (&proxies[1]["private-key"], "own"),
            (&payload[1]["private-key"], "provided"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(key.as_str(), Some(bundle.assets[index].destination.as_str()));
            assert_eq!(std::fs::read_to_string(&bundle.assets[index].source)?, file);
        }
        assert_eq!(bundle.assets.len(), 2);
        assert!(proxies[0].get("private-key").is_none() && payload[0].get("private-key").is_none());
        assert_eq!(proxies[2]["private-key"], "BEGIN PRIVATE KEY");
        assert_eq!(proxies[3]["private-key"], "keys/missing");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn local_and_remote_providers_cannot_claim_the_same_file() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-mixed-providers-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join("shared.yaml"), "payload: []")?;
        let local = "type: file, path: ./shared.yaml";
        let remote = "type: http, url: 'https://example.com/provider', path: shared.yaml";
        for (proxy, rule) in [(local, remote), (remote, local)] {
            let config = serde_yaml_ng::from_str(&format!(
                "proxy-providers: {{a: {{{proxy}}}}}\nrule-providers: {{b: {{{rule}}}}}"
            ))?;
            assert!(matches!(
                remote_providers_of(&config, &root),
                Err(super::RuntimeBundleError::DuplicateDestination(path)) if path == "shared.yaml"
            ));
        }
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn conflicting_sources_get_separate_paths_in_config_bundle_and_readback()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-provider-paths-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let mut config: serde_yaml_ng::Mapping = serde_yaml_ng::from_str(
            "rule-providers:\n  AppleDev:\n    type: http\n    url: https://one.example/AppleDev.yaml\n    path: ./providers/rule/AppleDev.yaml\n  mirror:\n    type: http\n    url: https://two.example/AppleDev.yaml\n    path: providers/rule/AppleDev.yaml\n",
        )?;
        let original = config.clone();
        let root = std::fs::canonicalize(root)?;
        let mut reordered = config.clone();
        reordered["rule-providers"] = serde_yaml_ng::from_str(&format!(
            "mirror:\n  type: http\n  url: https://two.example/AppleDev.yaml\n  path: {}\nAppleDev:\n  type: http\n  url: https://one.example/AppleDev.yaml\n  path: providers/rule/AppleDev.yaml\n",
            root.join("providers/rule/AppleDev.yaml").display(),
        ))?;

        resolve_provider_path_conflicts(&mut config, &root)?;
        let config_file = root.join("config.yaml");
        std::fs::write(&config_file, serde_yaml_ng::to_string(&config)?)?;
        let bundle = collect(&config_file)?;
        let paths = &config["rule-providers"];
        assert_ne!(paths["AppleDev"]["path"], paths["mirror"]["path"]);
        resolve_provider_path_conflicts(&mut reordered, &root)?;
        assert_eq!(
            config, reordered,
            "path allocation must not depend on declaration order or path spelling"
        );
        let resolved = config.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        assert_eq!(
            config, resolved,
            "resolving an already generated config must be idempotent"
        );

        assert_eq!(bundle.config.as_mapping(), Some(&config));
        let readback = remote_providers_of(&config, &root)?;
        assert_eq!(bundle.remote_providers.len(), 2);
        for declared in readback {
            assert!(bundle.remote_providers.contains(&declared));
            assert_eq!(
                config[declared.section][&declared.name]["path"],
                declared.destination.as_str()
            );
            assert_eq!(
                config[declared.section][&declared.name]["url"],
                original[declared.section][&declared.name]["url"]
            );
        }
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn allocated_provider_paths_do_not_claim_another_declared_path()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir();
        let original: serde_yaml_ng::Mapping = serde_yaml_ng::from_str(
            "proxy-providers:\n  a:\n    type: http\n    url: https://one.example/p.yaml\n    path: ./providers/shared.yaml\nrule-providers:\n  b:\n    type: http\n    url: https://two.example/r.yaml\n    path: ./providers/shared.yaml\n",
        )?;
        let mut config = original.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        let allocated = config["proxy-providers"]["a"]["path"].clone();
        let mut config = original;
        config["rule-providers"]["reserved"] = serde_yaml_ng::from_str("type: file\npath: placeholder")?;
        config["rule-providers"]["reserved"]["path"] = allocated.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        assert_ne!(config["proxy-providers"]["a"]["path"], allocated);
        assert_ne!(
            config["proxy-providers"]["a"]["path"],
            config["rule-providers"]["b"]["path"]
        );
        assert_eq!(config["rule-providers"]["reserved"]["path"], allocated);
        Ok(())
    }

    #[test]
    fn provider_path_resolution_leaves_shared_sources_and_local_files_unchanged()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut config: serde_yaml_ng::Mapping = serde_yaml_ng::from_str(
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/r.yaml\n    path: ./rules/shared.yaml\n  b:\n    type: http\n    url: https://one.example/r.yaml\n    path: ./rules/shared.yaml\n  local:\n    type: file\n    path: ./rules/local.yaml\n  remote:\n    type: http\n    url: https://two.example/r.yaml\n    path: ./rules/local.yaml\n  mirror:\n    type: http\n    url: https://three.example/r.yaml\n    path: ./rules/local.yaml\n",
        )?;
        let original = config.clone();
        resolve_provider_path_conflicts(&mut config, &std::env::temp_dir())?;
        assert_eq!(config, original);
        Ok(())
    }

    #[test]
    fn collects_only_local_providers_and_existing_geo_assets() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-runtime-bundle-{}", std::process::id()));
        std::fs::create_dir_all(root.join("providers"))?;
        std::fs::write(root.join("providers/local.yaml"), b"proxies: []\n")?;
        std::fs::write(root.join("Country.mmdb"), b"geo")?;
        let config = root.join("config.yaml");
        let absolute_local = root.join("providers/local.yaml");
        let absolute_remote = root.join("providers/remote.yaml");
        std::fs::write(
            &config,
            format!(
                "proxy-providers:\n  local:\n    type: file\n    path: {}\n  remote:\n    type: http\n    url: https://example.com/p.yaml\n    path: {}\nrule-providers: {{}}\n",
                absolute_local.display(),
                absolute_remote.display()
            ),
        )?;

        let bundle = collect(&config)?;

        let bundled_config = &bundle.config;
        assert_eq!(
            bundled_config["proxy-providers"]["local"]["path"].as_str(),
            Some("providers/local.yaml")
        );
        assert_eq!(
            bundled_config["proxy-providers"]["remote"]["path"].as_str(),
            Some("providers/remote.yaml")
        );
        assert!(!serde_yaml_ng::to_string(bundled_config)?.contains(root.to_string_lossy().as_ref()));
        assert!(
            bundle
                .assets
                .iter()
                .any(|asset| asset.destination == "providers/local.yaml")
        );
        assert!(bundle.assets.iter().any(|asset| asset.destination == "Country.mmdb"));
        assert!(!bundle.assets.iter().any(|asset| asset.destination.contains("remote")));
        // Remote declarations preserve service-side cache reuse.
        assert_eq!(
            bundle
                .remote_providers
                .iter()
                .map(|provider| (provider.destination.as_str(), provider.url.as_str()))
                .collect::<Vec<_>>(),
            [("providers/remote.yaml", "https://example.com/p.yaml")],
            "the declaration must pair the rewritten destination with the url, not the original path"
        );
        assert!(
            !bundle
                .assets
                .iter()
                .any(|asset| asset.destination.contains("geoip.dat"))
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn two_names_for_one_remote_file_are_folded_rather_than_refused()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // Identical repeats are one service-side file and are safe to fold.
        let root = std::env::temp_dir().join(format!("phoenix-bundle-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n  b:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n",
        )?;

        let bundle = collect(&config)?;

        assert_eq!(bundle.remote_providers.len(), 1, "one file, declared twice");
        assert_eq!(bundle.remote_providers[0].destination, "rules/x.yaml");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn two_sources_for_one_remote_file_are_refused() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-bundle-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n  b:\n    type: http\n    url: https://two.example/x.yaml\n    path: ./rules/x.yaml\n",
        )?;

        let Err(error) = collect(&config) else {
            return Err("two sources cannot own one file".into());
        };

        assert!(error.to_string().contains("two different sources"), "{error}");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn an_odd_provider_is_left_alone_instead_of_failing_the_whole_bundle()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // Odd providers accepted by mihomo must not block the rest of the bundle.
        let root = std::env::temp_dir().join(format!("phoenix-bundle-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  nourl:\n    type: http\n    path: ./rules/nourl.yaml\n  missing:\n    type: inline\n    url: https://one.example/i.yaml\n    path: ./rules/missing.yaml\n  good:\n    type: http\n    url: https://one.example/g.yaml\n    path: ./rules/g.yaml\n",
        )?;

        let bundle = collect(&config)?;

        assert_eq!(
            bundle.remote_providers.len(),
            1,
            "only the provider that could be classified is declared"
        );
        assert_eq!(bundle.remote_providers[0].destination, "rules/g.yaml");
        assert_eq!(
            bundle.config["rule-providers"]["nourl"]["path"].as_str(),
            Some("./rules/nourl.yaml"),
            "an unclassifiable provider keeps the path the core was given"
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn rejects_provider_paths_outside_the_config_root() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("phoenix-runtime-bundle-outside-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        let outside = root
            .parent()
            .ok_or("test root has no parent")?
            .join(format!("outside-{}.yaml", std::process::id()));
        std::fs::write(
            &config,
            format!(
                "proxy-providers:\n  remote:\n    type: http\n    url: https://example.com/p.yaml\n    path: {}\n",
                outside.display()
            ),
        )?;

        let Err(error) = collect(&config) else {
            return Err("outside provider path must be rejected".into());
        };

        assert!(error.to_string().contains("outside the config root"));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
