//! Blocklists of a profile: where they come from, their converted copies and when those are renewed.

use super::{Failure, FeatResult, error::WithCode as _};
use crate::{
    config::{
        AdBlock, Config,
        profiles::{PROFILE_WRITE_LOCK, restore_selected_nodes, save_profiles},
    },
    core::{
        CoreManager,
        notify::{Refresh, announce},
    },
    process::AsyncHandler,
    utils::{
        dirs,
        help::{self, mask_err, mask_url},
        network::{NetworkManager, ProxyType},
    },
};
use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use phoenix_config_render::{AdBlockSettings, BlocklistFiles, DomainSets, blocklist_id, convert_blocklist, is_domain};
use phoenix_logging::{Type, logging};
use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead as _, BufReader},
    path::Path,
    time::{Duration, SystemTime},
};
use tokio::sync::{Mutex, Notify};

/// Below the app folder, which is also where the core looks for the files a configuration names.
const DIRECTORY: &str = "ad-block";
/// How soon to try again when the core did not take the renewed copies.
const APPLY_RETRY: Duration = Duration::from_mins(1);
const RENEW_AFTER: Duration = Duration::from_hours(24);
const RENEW_CHECK: Duration = Duration::from_hours(1);
const STALL_SECS: u64 = 15;
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// A blocklist offered by name.
pub struct CatalogList {
    pub id: &'static str,
    pub name: &'static str,
    /// The page that explains the list.
    pub home: &'static str,
    url: &'static str,
}

pub const CATALOG: &[CatalogList] = &[
    CatalogList {
        id: "adguard-dns",
        name: "AdGuard DNS filter",
        home: "https://github.com/AdguardTeam/AdguardSDNSFilter",
        url: "https://adguardteam.github.io/HostlistsRegistry/assets/filter_1.txt",
    },
    CatalogList {
        id: "easylist",
        name: "EasyList",
        home: "https://easylist.to",
        url: "https://easylist.to/easylist/easylist.txt",
    },
    CatalogList {
        id: "easyprivacy",
        name: "EasyPrivacy",
        home: "https://easylist.to",
        url: "https://easylist.to/easylist/easyprivacy.txt",
    },
    CatalogList {
        id: "oisd",
        name: "OISD",
        home: "https://oisd.nl",
        url: "https://big.oisd.nl",
    },
    CatalogList {
        id: "hagezi-light",
        name: "HaGeZi - Multi LIGHT",
        home: "https://github.com/hagezi/dns-blocklists",
        url: "https://raw.githubusercontent.com/hagezi/dns-blocklists/main/adblock/light.txt",
    },
    CatalogList {
        id: "hagezi-pro",
        name: "HaGeZi - Multi PRO",
        home: "https://github.com/hagezi/dns-blocklists",
        url: "https://raw.githubusercontent.com/hagezi/dns-blocklists/main/adblock/pro.txt",
    },
    CatalogList {
        id: "hagezi-pro-plus",
        name: "HaGeZi - Multi PRO++",
        home: "https://github.com/hagezi/dns-blocklists",
        url: "https://raw.githubusercontent.com/hagezi/dns-blocklists/main/adblock/pro.plus.txt",
    },
    CatalogList {
        id: "adguard-mobile",
        name: "AdGuard Mobile Ads filter",
        home: "https://adguard.com/kb/general/ad-filtering/adguard-filters",
        url: "https://filters.adtidy.org/extension/ublock/filters/11.txt",
    },
    CatalogList {
        id: "adguard-tracking",
        name: "AdGuard Tracking Protection filter",
        home: "https://adguard.com/kb/general/ad-filtering/adguard-filters",
        url: "https://filters.adtidy.org/extension/ublock/filters/3.txt",
    },
    CatalogList {
        id: "stevenblack",
        name: "StevenBlack",
        home: "https://github.com/StevenBlack/hosts",
        url: "https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts",
    },
    CatalogList {
        id: "anti-ad",
        name: "anti-AD",
        home: "https://github.com/privacy-protection-tools/anti-AD",
        url: "https://raw.githubusercontent.com/privacy-protection-tools/anti-AD/master/anti-ad-easylist.txt",
    },
    CatalogList {
        id: "easylist-china",
        name: "EasyList China",
        home: "https://github.com/easylist/easylistchina",
        url: "https://raw.githubusercontent.com/easylist/easylistchina/master/easylistchina.txt",
    },
];

/// Held while copies are written or removed, and until a profile names a list just fetched.
static COPIES: Mutex<()> = Mutex::const_new(());
/// Asks for a renewal before the next regular check, because a copy is missing.
static RENEW: Notify = Notify::const_new();

/// One edit of what a profile blocks. A list is a [`CATALOG`] id or an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdBlockChange {
    AddList(String),
    RemoveList(String),
    Pause(bool),
    Allow(String),
    Disallow(String),
}

impl AdBlockChange {
    fn apply(&self, settings: &mut AdBlock) {
        let set = |entries: &mut Vec<tristr::alias::String>, entry: &str, present: bool| {
            entries.retain(|existing| existing != entry);
            if present {
                entries.push(entry.into());
            }
        };
        match self {
            Self::AddList(list) => set(&mut settings.lists, list, true),
            Self::RemoveList(list) => set(&mut settings.lists, list, false),
            Self::Pause(paused) => settings.paused = *paused,
            Self::Allow(site) => set(&mut settings.allowed, site, true),
            Self::Disallow(site) => set(&mut settings.allowed, site, false),
        }
    }
}

/// The copy of a list on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyState {
    pub domains: usize,
    /// Seconds since the Unix epoch.
    pub updated: usize,
}

/// The address `text` names, if a list can be fetched from it.
pub fn list_address(text: &str) -> Option<String> {
    let url = url::Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then(|| url.into())
}

/// The domain in what the user typed: a name, a wildcard or a whole address.
pub fn site_domain(text: &str) -> Option<String> {
    let text = text.trim();
    let name = text.split_once("://").map_or(text, |(_, rest)| rest);
    let name = name.trim_start_matches(['+', '*', '.']);
    // Parsing also lowercases the name and encodes one in another script the way the core sees it.
    let url = url::Url::parse(&format!("http://{name}")).ok()?;
    url.host_str().filter(|host| is_domain(host)).map(str::to_owned)
}

fn catalog(list: &str) -> Option<&'static CatalogList> {
    CATALOG.iter().find(|entry| entry.id == list)
}

/// `None` for a list this version does not know.
fn copy_id(list: &str) -> Option<String> {
    catalog(list)
        .map(|entry| entry.id.to_owned())
        .or_else(|| list_address(list).map(|address| blocklist_id(&address)))
}

fn blocked_file(id: &str) -> String {
    format!("{DIRECTORY}/{id}.txt")
}

fn allowed_file(id: &str) -> String {
    format!("{DIRECTORY}/{id}.allowed.txt")
}

/// The first line of a copy is a comment holding the number of domains.
fn read_copy(path: &Path) -> Option<CopyState> {
    let file = std::fs::File::open(path).ok()?;
    let updated = file.metadata().and_then(|metadata| metadata.modified()).ok()?;
    let mut header = String::new();
    BufReader::new(file).read_line(&mut header).ok()?;
    Some(CopyState {
        domains: header.strip_prefix("# ")?.trim().parse().ok()?,
        updated: updated.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs() as usize,
    })
}

/// The copies on this device of the lists that have one.
pub async fn copy_states(lists: Vec<String>) -> Result<HashMap<String, CopyState>> {
    let root = dirs::app_home_dir()?;
    Ok(AsyncHandler::spawn_blocking(move || {
        lists
            .into_iter()
            .filter_map(|list| {
                let state = read_copy(&root.join(blocked_file(&copy_id(&list)?)))?;
                Some((list, state))
            })
            .collect()
    })
    .await?)
}

/// What the core is to block. A list without a copy is left out and fetched in the background.
pub(crate) async fn render_settings(settings: &AdBlock) -> AdBlockSettings {
    let ids: BTreeSet<_> = settings
        .active_lists()
        .iter()
        .filter_map(|list| copy_id(list))
        .collect();
    let Some(root) = dirs::app_home_dir().ok().filter(|_| !ids.is_empty()) else {
        return AdBlockSettings::default();
    };
    let expected = ids.len();
    let lists = AsyncHandler::spawn_blocking(move || available(&root, ids))
        .await
        .unwrap_or_default();
    if lists.len() < expected {
        RENEW.notify_one();
    }
    AdBlockSettings {
        lists,
        allowed: settings.allowed.iter().map(ToString::to_string).collect(),
    }
}

fn available(root: &Path, ids: BTreeSet<String>) -> Vec<BlocklistFiles> {
    ids.into_iter()
        .filter(|id| read_copy(&root.join(blocked_file(id))).is_some())
        .map(|id| BlocklistFiles {
            blocked: blocked_file(&id),
            allowed: Some(allowed_file(&id)).filter(|file| root.join(file).is_file()),
            id,
        })
        .collect()
}

/// The core is asked first, because its rules know how to reach the source.
async fn download(url: &str) -> Result<String> {
    let (_, body) = phoenix_task::retry::try_strategies(
        ProxyType::Localhost,
        [ProxyType::None, ProxyType::System],
        |proxy| async move {
            NetworkManager::new()
                .get_bytes(url, proxy, STALL_SECS, MAX_BYTES, &|_, _| ())
                .await
        },
    )
    .await?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

async fn fetch(list: &str) -> Result<DomainSets> {
    let text = download(catalog(list).map_or(list, |entry| entry.url)).await?;
    AsyncHandler::spawn_blocking(move || convert_blocklist(&text))
        .await?
        .context("there are no domains to block in it")
}

/// Replaces the copy of `list`. The caller holds [`COPIES`].
async fn save_copy(list: &str, sets: &DomainSets) -> Result<()> {
    let id = copy_id(list).context("unknown list")?;
    let root = dirs::app_home_dir()?;
    tokio::fs::create_dir_all(root.join(DIRECTORY)).await?;
    let allowed = root.join(allowed_file(&id));
    if let Some(text) = &sets.allowed {
        help::save_yaml_str(&allowed, text, None).await?;
    } else if allowed.exists() {
        tokio::fs::remove_file(&allowed).await?;
    }
    let blocked = format!("# {}\n{}", sets.domains, sets.blocked);
    help::save_yaml_str(&root.join(blocked_file(&id)), &blocked, None).await
}

/// Applies `change` to what the profile holds by then, so that no earlier change is lost.
pub async fn change_ad_block(uid: &str, change: AdBlockChange) -> FeatResult {
    let download_failed = |error| Failure::coded("AD_BLOCK_DOWNLOAD_FAILED", format_args!("{error:#}"));
    let mut fetched = None;
    let _copies = loop {
        let copies = COPIES.lock().await;
        let AdBlockChange::AddList(list) = &change else {
            break copies;
        };
        if let Some(sets) = &fetched {
            save_copy(list, sets).await.map_err(download_failed)?;
            break copies;
        }
        // Until the profile names the list, only the lock keeps its copy from being removed.
        if !copy_states(vec![list.clone()]).await?.is_empty() {
            break copies;
        }
        // Without the lock, so that a slow source holds up nothing else.
        drop(copies);
        fetched = Some(fetch(list).await.map_err(download_failed)?);
    };
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let guard = Config::profiles()
        .await
        .with_data_modify::<_, _, _, anyhow::Error>(|mut candidate| async move {
            let original = candidate.clone();
            let is_current = candidate.current.as_deref() == Some(uid);
            let settings = &mut candidate.get_item_mut(uid)?.ad_block;
            let blocked_before = !settings.active_lists().is_empty();
            change.apply(settings);
            let blocks = blocked_before || !settings.active_lists().is_empty();
            if !is_current || !blocks {
                save_profiles(&candidate).await?;
                return Ok((candidate, None));
            }
            let guard = CoreManager::global()
                .update_config_forced_with_profiles(&candidate, &original, &[])
                .await?
                .map_err(|outcome| anyhow::anyhow!("{outcome}"))?;
            Ok((candidate, Some(guard)))
        })
        .await
        .with_code("PROFILE_UPDATE_FAILED")?;
    if guard.is_some() {
        restore_selected_nodes().await;
        announce(Refresh::Clash);
    }
    drop(guard);
    announce(Refresh::Profiles);
    Ok(())
}

/// Keeps the copies of every list in use up to date while the app runs.
pub(crate) fn start() {
    AsyncHandler::spawn(|| async {
        // Renewed lists the core has not loaded yet.
        let mut unapplied = BTreeSet::new();
        let mut retry = APPLY_RETRY;
        loop {
            if let Err(error) = renew(&mut unapplied).await {
                logging!(
                    warn,
                    Type::Config,
                    "failed to renew the blocklists: {}",
                    mask_err(&format!("{error:#}"))
                );
            }
            let pause = match apply(&unapplied).await {
                Ok(()) => {
                    unapplied.clear();
                    retry = APPLY_RETRY;
                    RENEW_CHECK
                }
                Err(error) => {
                    logging!(warn, Type::Config, "failed to apply the renewed blocklists: {error:#}");
                    let pause = retry;
                    // A profile the core refuses stays refused until the user changes it.
                    retry = (retry * 2).min(RENEW_CHECK);
                    pause
                }
            };
            let _ = tokio::time::timeout(pause, RENEW.notified()).await;
        }
    });
}

fn is_due(state: Option<&CopyState>, now: usize) -> bool {
    // A date in the future comes from a clock that was wrong.
    state.is_none_or(|state| {
        now.checked_sub(state.updated)
            .is_none_or(|age| age as u64 >= RENEW_AFTER.as_secs())
    })
}

/// Fetches what is missing or old and adds it to `renewed`.
async fn renew(renewed: &mut BTreeSet<String>) -> Result<()> {
    const AT_ONCE: usize = 4;
    let profiles = Config::profiles().await.data_arc();
    let Some(items) = &profiles.items else {
        return Ok(());
    };
    remove_unused().await?;
    let active: BTreeSet<String> = items
        .iter()
        .flat_map(|item| item.ad_block.active_lists())
        .map(ToString::to_string)
        .collect();
    let states = copy_states(active.iter().cloned().collect()).await?;
    let now = chrono::Local::now().timestamp() as usize;
    let due = active.into_iter().filter(|list| is_due(states.get(list), now));
    // Without the lock, so that a slow source holds up no change the user makes.
    let mut fetched = futures::stream::iter(due)
        .map(|list| async move {
            let sets = fetch(&list).await;
            (list, sets)
        })
        .buffer_unordered(AT_ONCE);
    while let Some((list, sets)) = fetched.next().await {
        let saved = match sets {
            Ok(sets) => {
                let _copies = COPIES.lock().await;
                save_copy(&list, &sets).await
            }
            Err(error) => Err(error),
        };
        match saved {
            Ok(()) => {
                renewed.insert(list);
            }
            Err(error) => {
                // An address can hold an access token.
                let name = catalog(&list).map_or_else(|| mask_url(&list), |entry| entry.name.to_owned());
                let error = mask_err(&format!("{error:#}"));
                logging!(warn, Type::Config, "failed to renew blocklist {name}: {error}");
            }
        }
    }
    Ok(())
}

/// Loads the current profile again if it uses one of the `renewed` lists.
async fn apply(renewed: &BTreeSet<String>) -> Result<()> {
    if renewed.is_empty() {
        return Ok(());
    }
    let _write = PROFILE_WRITE_LOCK.lock().await;
    let profiles = Config::profiles().await.data_arc();
    let current = profiles.current.as_ref().and_then(|uid| profiles.get_item(uid).ok());
    let is_used = current.is_some_and(|item| {
        let mut active = item.ad_block.active_lists().iter();
        active.any(|list| renewed.contains(list.as_str()))
    });
    if is_used {
        let outcome = CoreManager::global().update_config_forced().await?;
        anyhow::ensure!(outcome.is_valid(), "{outcome}");
        announce(Refresh::Clash);
    }
    Ok(())
}

/// The list a file of [`DIRECTORY`] belongs to. A profile may keep files of its own there.
fn copy_of(file: &str) -> Option<&str> {
    let id = file
        .strip_suffix(".allowed.txt")
        .or_else(|| file.strip_suffix(".txt"))?;
    let is_custom = id
        .strip_prefix("custom-")
        .is_some_and(|digest| digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    (is_custom || catalog(id).is_some()).then_some(id)
}

/// Removes the copies of lists that no profile names any more.
async fn remove_unused() -> Result<()> {
    let _copies = COPIES.lock().await;
    let Ok(mut entries) = tokio::fs::read_dir(dirs::app_home_dir()?.join(DIRECTORY)).await else {
        return Ok(());
    };
    // Read under the lock, which a change holds until its list is saved in the profile.
    let profiles = Config::profiles().await.data_arc();
    let lists = profiles.items.iter().flatten().flat_map(|item| &item.ad_block.lists);
    let kept: BTreeSet<_> = lists.filter_map(|list| copy_id(list)).collect();
    while let Some(entry) = entries.next_entry().await? {
        if copy_of(&entry.file_name().to_string_lossy()).is_some_and(|id| !kept.contains(id)) {
            tokio::fs::remove_file(entry.path()).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_sites_become_the_domains_the_core_sees() {
        for (text, domain) in [
            ("example.com", Some("example.com")),
            (" *.Example.COM ", Some("example.com")),
            ("https://shop.example.com:8443/cart?id=1", Some("shop.example.com")),
            ("bücher.example", Some("xn--bcher-kva.example")),
            ("localhost", None),
            ("192.0.2.1", None),
            ("two words.example", None),
            ("", None),
        ] {
            assert_eq!(site_domain(text).as_deref(), domain, "{text:?}");
        }
    }

    #[test]
    fn lists_have_distinct_ids_that_are_safe_in_a_rule() {
        let custom = "https://lists.example/ads,(1).txt?key=a";
        let lists = CATALOG
            .iter()
            .map(|entry| entry.id)
            .chain([custom, "https://lists.example/"]);
        let ids: Vec<_> = lists.filter_map(copy_id).collect();
        assert_eq!(ids.len(), CATALOG.len() + 2);
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
        for id in &ids {
            let safe = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
            assert!(id.bytes().all(safe), "{id}");
        }
        assert!(CATALOG.iter().all(|entry| list_address(entry.url).is_some()));
        assert_eq!(copy_id("removed-from-the-catalog"), None);

        for id in &ids {
            assert_eq!(copy_of(&format!("{id}.txt")), Some(id.as_str()));
            assert_eq!(copy_of(&format!("{id}.allowed.txt")), Some(id.as_str()));
        }
        for own in ["my-rules.txt", "custom-rules.txt", "easylist.yaml", "easylist"] {
            assert_eq!(copy_of(own), None, "{own}");
        }
    }

    #[test]
    fn a_change_keeps_everything_else_and_never_repeats_an_entry() {
        let mut settings = AdBlock::default();
        for change in [
            AdBlockChange::AddList("easylist".into()),
            AdBlockChange::AddList("oisd".into()),
            AdBlockChange::AddList("easylist".into()),
            AdBlockChange::Allow("shop.example".into()),
            AdBlockChange::RemoveList("oisd".into()),
        ] {
            change.apply(&mut settings);
        }
        assert_eq!(settings.active_lists(), ["easylist"]);
        AdBlockChange::Pause(true).apply(&mut settings);
        assert!(settings.active_lists().is_empty());
        assert_eq!((settings.lists.len(), settings.allowed.len()), (1, 1));
    }

    #[test]
    fn copies_are_found_by_their_header_and_renewed_daily() -> Result<()> {
        let root = std::env::temp_dir().join(help::get_uid("phoenix-ad-block-"));
        std::fs::create_dir_all(root.join(DIRECTORY))?;
        std::fs::write(root.join(blocked_file("a")), "# 2\n+.a.example\n+.b.example\n")?;
        std::fs::write(root.join(blocked_file("b")), "# 1\n+.a.example\n")?;
        std::fs::write(root.join(allowed_file("b")), "+.x.a.example\n")?;
        std::fs::write(root.join(blocked_file("damaged")), "")?;
        let ids = ["a", "b", "damaged", "missing"].map(String::from).into();
        let found: Vec<_> = available(&root, ids)
            .into_iter()
            .map(|files| (files.id, files.allowed))
            .collect();
        assert_eq!(found, [("a".into(), None), ("b".into(), Some(allowed_file("b")))]);

        let state = read_copy(&root.join(blocked_file("a"))).context("copy")?;
        assert_eq!(state.domains, 2);
        let day = RENEW_AFTER.as_secs() as usize;
        assert!(!is_due(Some(&state), state.updated + day - 1));
        assert!(is_due(Some(&state), state.updated + day));
        assert!(is_due(Some(&state), state.updated - 1));
        assert!(is_due(None, state.updated));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
