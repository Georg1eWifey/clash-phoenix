//! Remembers which configurations the core already accepted, so the same bytes are not checked twice.

use crate::utils::help;
use parking_lot::Mutex;
use phoenix_logging::{Type, logging};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use std::{
    path::{Component, Path, PathBuf, Prefix},
    time::UNIX_EPOCH,
};

const CAPACITY: usize = 8;

/// Settings that can name a key or certificate file. Most also accept the content itself.
const FILE_KEYS: &[&str] = &[
    "ca",
    "cert",
    "certificate",
    "client-auth-cert",
    "custom-certifactes",
    "ech-key",
    "key",
    "private-key",
    "tls-crypt",
];

/// Identifies a file version without reading it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp {
    path: String,
    len: u64,
    modified_ns: u64,
}

impl FileStamp {
    fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            path: path.to_str()?.to_owned(),
            len: metadata.len(),
            modified_ns: modified.as_nanos().try_into().ok()?,
        })
    }
}

/// Everything a check depends on. A verdict only holds while all of it stays the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Fingerprint {
    config_sha256: String,
    args: Vec<String>,
    core: FileStamp,
    /// The check reads these databases, so an update needs a new one. `None` is a missing file.
    geo: Vec<Option<FileStamp>>,
    /// Keys, certificates and local providers the configuration names, in its order.
    referenced: Vec<Option<FileStamp>>,
}

impl Fingerprint {
    /// `None` if the core or a file it reads cannot be identified, which must never count as a known
    /// verdict. The core resolves relative paths against `home`.
    pub(super) fn new(yaml: &str, args: &[&str], core: &Path, home: &Path, geo: &[PathBuf]) -> Option<Self> {
        let referenced = referenced_files(&serde_yaml_ng::from_str(yaml).ok()?, home)?;
        Some(Self {
            config_sha256: sha256_hex(yaml.as_bytes())?,
            args: args.iter().map(|&arg| arg.to_owned()).collect(),
            core: FileStamp::of(core)?,
            geo: geo.iter().map(|path| FileStamp::of(path)).collect(),
            referenced: referenced.iter().map(|path| FileStamp::of(path)).collect(),
        })
    }
}

/// Every file the configuration names, or `None` if one must not be looked up from here.
fn referenced_files(config: &Value, home: &Path) -> Option<Vec<PathBuf>> {
    let mut names = Vec::new();
    collect_key_files(config, &mut names);
    for section in ["proxy-providers", "rule-providers"] {
        let providers = config.get(section).and_then(Value::as_mapping);
        names.extend(
            providers
                .into_iter()
                .flat_map(|providers| providers.values())
                // The core downloads a remote provider again if its file is gone.
                .filter(|provider| provider.get("type").and_then(Value::as_str) != Some("http"))
                .filter_map(|provider| provider.get("path")?.as_str()),
        );
    }
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|name| is_local_path(name).then(|| home.join(name)))
        .collect()
}

fn collect_key_files<'a>(value: &'a Value, names: &mut Vec<&'a str>) {
    match value {
        Value::Mapping(entries) => {
            for (key, value) in entries {
                if key.as_str().is_some_and(|key| FILE_KEYS.contains(&key)) {
                    let listed = value.as_sequence().into_iter().flatten();
                    let named = listed.chain([value]).filter_map(Value::as_str);
                    names.extend(named.filter(|name| !name.is_empty() && !name.contains(['\n', '\r'])));
                }
                collect_key_files(value, names);
            }
        }
        Value::Sequence(items) => items.iter().for_each(|item| collect_key_files(item, names)),
        _ => {}
    }
}

/// Looking up a UNC or device path would authenticate to its server.
fn is_local_path(name: &str) -> bool {
    match Path::new(name).components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    }
}

/// Hashes with the TLS library, the only SHA-256 this crate already depends on.
fn sha256_hex(bytes: &[u8]) -> Option<String> {
    use std::fmt::Write as _;

    let suite = rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256.tls13()?;
    let digest = suite.common.hash_provider.hash(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest.as_ref() {
        let _ = write!(hex, "{byte:02x}");
    }
    Some(hex)
}

/// The most recently accepted configurations, newest first.
pub(super) struct ValidationCache {
    /// `None` keeps the verdicts in memory only.
    file: Option<PathBuf>,
    accepted: Mutex<Vec<Fingerprint>>,
}

impl ValidationCache {
    /// An unreadable file only costs the checks it would have saved.
    pub(super) fn load(file: Option<PathBuf>) -> Self {
        let mut accepted: Vec<Fingerprint> = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default();
        accepted.truncate(CAPACITY);
        Self {
            file,
            accepted: Mutex::new(accepted),
        }
    }

    pub(super) fn contains(&self, fingerprint: &Fingerprint) -> bool {
        let mut accepted = self.accepted.lock();
        let Some(index) = accepted.iter().position(|known| known == fingerprint) else {
            return false;
        };
        accepted[..=index].rotate_right(1);
        true
    }

    pub(super) async fn insert(&self, fingerprint: Fingerprint) {
        let json = {
            let mut accepted = self.accepted.lock();
            accepted.retain(|known| *known != fingerprint);
            accepted.insert(0, fingerprint);
            accepted.truncate(CAPACITY);
            serde_json::to_string(&*accepted)
        };
        let Some(file) = &self.file else {
            return;
        };
        let saved = match json {
            Ok(json) => help::save_yaml_str(file, &json, None).await,
            Err(error) => Err(error.into()),
        };
        if let Err(error) = saved {
            logging!(
                warn,
                Type::Validate,
                "accepted configurations were not saved: {error:#}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    struct Fixture {
        root: PathBuf,
        core: PathBuf,
        geo: PathBuf,
    }

    impl Fixture {
        fn new() -> Result<Self> {
            let root = std::env::temp_dir().join(help::get_uid("phoenix-validation-cache-"));
            std::fs::create_dir_all(&root)?;
            let (core, geo) = (root.join("core"), root.join("geo"));
            std::fs::write(&core, "core v1")?;
            std::fs::write(&geo, "geo v1")?;
            Ok(Self { root, core, geo })
        }

        fn fingerprint(&self, yaml: &str) -> Result<Fingerprint> {
            Fingerprint::new(yaml, &["-t"], &self.core, &self.root, std::slice::from_ref(&self.geo))
                .context("no fingerprint")
        }

        fn file(&self) -> PathBuf {
            self.root.join("validated.json")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn hashes_are_sha256() {
        assert_eq!(
            sha256_hex(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[tokio::test]
    async fn switching_back_and_forth_stays_cached_until_evicted() -> Result<()> {
        let fixture = Fixture::new()?;
        let cache = ValidationCache::load(None);
        let (a, b) = (fixture.fingerprint("a")?, fixture.fingerprint("b")?);

        assert!(!cache.contains(&a));
        cache.insert(a.clone()).await;
        cache.insert(b.clone()).await;
        assert!(cache.contains(&a));

        // `a` was used last, so filling the cache drops `b` first.
        for index in 1..CAPACITY {
            cache.insert(fixture.fingerprint(&format!("filler {index}"))?).await;
        }
        assert!(cache.contains(&a));
        assert!(!cache.contains(&b));
        assert_eq!(cache.accepted.lock().len(), CAPACITY);
        Ok(())
    }

    #[tokio::test]
    async fn verdicts_survive_a_restart() -> Result<()> {
        let fixture = Fixture::new()?;
        let accepted = fixture.fingerprint("a")?;
        ValidationCache::load(Some(fixture.file()))
            .insert(accepted.clone())
            .await;

        let reloaded = ValidationCache::load(Some(fixture.file()));
        assert!(reloaded.contains(&accepted));
        assert!(!reloaded.contains(&fixture.fingerprint("never checked")?));

        std::fs::write(fixture.file(), "{ truncated")?;
        assert!(!ValidationCache::load(Some(fixture.file())).contains(&accepted));
        Ok(())
    }

    #[tokio::test]
    async fn an_unwritable_file_still_caches_in_memory() -> Result<()> {
        let fixture = Fixture::new()?;
        let accepted = fixture.fingerprint("a")?;
        let cache = ValidationCache::load(Some(fixture.root.join("missing").join("validated.json")));
        cache.insert(accepted.clone()).await;
        assert!(cache.contains(&accepted));
        Ok(())
    }

    #[tokio::test]
    async fn a_removed_or_replaced_referenced_file_needs_a_new_check() -> Result<()> {
        let fixture = Fixture::new()?;
        let absolute = serde_json::to_string(&fixture.root.join("file"))?;
        for yaml in [
            "proxies: [{type: ssh, private-key: file}]".to_owned(),
            format!("proxies: [{{type: ssh, private-key: {absolute}}}]"),
            "proxy-providers: {a: {type: inline, payload: [{type: ssh, private-key: ./file}]}}".to_owned(),
            "listeners: [{type: trojan, certificate: file, private-key: other}]".to_owned(),
            "tls: {custom-certifactes: [other, file]}".to_owned(),
            "rule-providers: {a: {type: file, path: file}}".to_owned(),
        ] {
            let file = fixture.root.join("file");
            std::fs::write(&file, "v1")?;
            let cache = ValidationCache::load(None);
            cache.insert(fixture.fingerprint(&yaml)?).await;
            assert!(cache.contains(&fixture.fingerprint(&yaml)?), "{yaml}");

            std::fs::write(&file, "version 2")?;
            assert!(!cache.contains(&fixture.fingerprint(&yaml)?), "replaced: {yaml}");

            cache.insert(fixture.fingerprint(&yaml)?).await;
            std::fs::remove_file(&file)?;
            assert!(!cache.contains(&fixture.fingerprint(&yaml)?), "removed: {yaml}");
        }
        Ok(())
    }

    #[test]
    fn only_files_the_check_reads_are_looked_up() -> Result<()> {
        let home = Path::new("home");
        let files = |yaml: &str| -> Result<_> { Ok(referenced_files(&serde_yaml_ng::from_str(yaml)?, home)) };

        // An inline key, a request path and a file the core downloads itself.
        let yaml = r#"
proxies: [{private-key: "-----BEGIN PRIVATE KEY-----\nabc", ws-opts: {path: /ws}}]
rule-providers: {a: {type: http, path: rules.yaml}}
"#;
        assert_eq!(files(yaml)?, Some(Vec::new()));
        #[cfg(windows)]
        assert_eq!(files(r"proxies: [{private-key: \\server\share\key}]")?, None);
        Ok(())
    }

    #[tokio::test]
    async fn any_changed_input_needs_a_new_check() -> Result<()> {
        let fixture = Fixture::new()?;
        let cache = ValidationCache::load(None);
        cache.insert(fixture.fingerprint("mode: rule")?).await;

        assert!(cache.contains(&fixture.fingerprint("mode: rule")?));
        assert!(!cache.contains(&fixture.fingerprint("mode: rulE")?));

        let other_args = Fingerprint::new(
            "mode: rule",
            &["-t", "-m"],
            &fixture.core,
            &fixture.root,
            std::slice::from_ref(&fixture.geo),
        );
        assert!(!cache.contains(&other_args.context("no fingerprint")?));

        // Same length, so only the modification time tells the builds apart.
        let earlier = std::fs::metadata(&fixture.core)?.modified()? - std::time::Duration::from_secs(60);
        let core = std::fs::File::options().write(true).open(&fixture.core)?;
        core.set_modified(earlier)?;
        assert!(!cache.contains(&fixture.fingerprint("mode: rule")?));

        cache.insert(fixture.fingerprint("mode: rule")?).await;
        std::fs::write(&fixture.core, "core version 2")?;
        core.set_modified(earlier)?;
        assert!(
            !cache.contains(&fixture.fingerprint("mode: rule")?),
            "the length changed"
        );

        cache.insert(fixture.fingerprint("mode: rule")?).await;
        std::fs::write(&fixture.geo, "geo version 2")?;
        assert!(!cache.contains(&fixture.fingerprint("mode: rule")?));

        std::fs::remove_file(&fixture.core)?;
        assert!(
            fixture.fingerprint("mode: rule").is_err(),
            "an unknown core has no verdict"
        );
        Ok(())
    }
}
