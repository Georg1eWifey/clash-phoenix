use super::{PrfExtra, PrfItem, PrfOption};

use crate::{
    config::profiles,
    utils::{
        dirs, help,
        network::{NetworkManager, ProxyType},
        tmpl,
    },
};
use anyhow::{Context as _, Result, bail};
use clash_verge_profile::{CompanionKind, RemoteProfileRefresh};
use clash_verge_subscription::{decode_subscription, parse_subscription_url};
use std::time::Duration;
use tokio::fs;
use tristr::alias::String;
use url::Url;

/// Build the profile without publishing its files or index entries.
pub(crate) async fn build_profile(item: &PrfItem, file_data: Option<String>) -> Result<PrfItem> {
    let option = item.option.as_ref();
    match item.itype.as_deref().context("type should not be null")? {
        "remote" => {
            let url = item.url.as_deref().context("url should not be null")?;
            let downloaded = download_subscription(url, option, subscription_proxy(option)).await?;
            Ok(downloaded.into_profile(item.name.as_ref(), item.desc.as_ref(), option))
        }
        "local" => Ok(PrfItem::local(
            help::get_uid("L").into(),
            item,
            PrfOption::for_local(option),
            chrono::Local::now().timestamp() as usize,
            file_data.unwrap_or_else(|| tmpl::ITEM_LOCAL.into()),
        )),
        typ => bail!("invalid profile item type \"{typ}\""),
    }
}

pub(super) fn missing_companions(options: &mut PrfOption) -> Vec<PrfItem> {
    let mut items = Vec::new();
    let mut add = |slot: &mut Option<String>, build: fn() -> PrfItem| {
        if slot.is_none() {
            let item = build();
            slot.clone_from(&item.uid);
            items.push(item);
        }
    };
    add(&mut options.merge, || build_merge_profile(None));
    add(&mut options.script, || build_script_profile(None));
    add(&mut options.rules, from_rules);
    add(&mut options.proxies, from_proxies);
    add(&mut options.groups, from_groups);
    items
}

async fn append_missing_companions(options: &mut PrfOption) -> Result<()> {
    for mut companion in missing_companions(options) {
        profiles::append_profile(&mut companion).await?;
    }
    Ok(())
}

pub(crate) struct DownloadedSubscription {
    url: Url,
    suggested_name: Option<std::string::String>,
    extra: Option<PrfExtra>,
    update_interval_minutes: Option<u64>,
    home: Option<String>,
    body: String,
}

pub(crate) async fn build_remote_profile(
    url: &str,
    name: Option<&String>,
    desc: Option<&String>,
    option: Option<&PrfOption>,
) -> Result<PrfItem> {
    let downloaded = download_subscription(url, option, subscription_proxy(option)).await?;
    let mut profile = downloaded.into_profile(name, desc, option);
    append_missing_companions(profile.option.get_or_insert_default()).await?;
    Ok(profile)
}

impl DownloadedSubscription {
    fn into_profile(mut self, name: Option<&String>, desc: Option<&String>, option: Option<&PrfOption>) -> PrfItem {
        let suggested_name = self.suggested_name.take();
        let url = self.url.as_str().into();
        PrfItem::remote(
            help::get_uid("R").into(),
            url,
            name,
            suggested_name,
            desc,
            self.into_refresh(option),
        )
    }

    fn into_refresh(self, option: Option<&PrfOption>) -> RemoteProfileRefresh {
        RemoteProfileRefresh {
            extra: self.extra,
            home: self.home,
            updated: chrono::Local::now().timestamp() as usize,
            option: PrfOption::for_remote(option, self.update_interval_minutes),
            body: self.body,
        }
    }
}

pub(crate) fn subscription_proxy(options: Option<&PrfOption>) -> ProxyType {
    if options.and_then(|options| options.self_proxy) == Some(true) {
        ProxyType::Localhost
    } else if options.and_then(|options| options.with_proxy) == Some(true) {
        ProxyType::System
    } else {
        ProxyType::None
    }
}

pub(crate) async fn download_subscription(
    url: &str,
    option: Option<&PrfOption>,
    proxy: ProxyType,
) -> Result<DownloadedSubscription> {
    let accept_invalid_certs = option.is_some_and(|o| o.danger_accept_invalid_certs.unwrap_or(false));
    let user_agent = option.and_then(|o| o.user_agent.clone());
    let timeout = option.and_then(|o| o.timeout_seconds).unwrap_or(20);
    let url = parse_subscription_url(url).map_err(|e| {
        let input = help::mask_url(url);
        anyhow::anyhow!("failed to parse subscription URL: {e:?}, input: {input}")
    })?;

    let resp = match NetworkManager::new()
        .get(
            url.as_str(),
            proxy,
            Some(timeout),
            user_agent.map(std::string::String::from),
            accept_invalid_certs,
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tokio::time::sleep(Duration::from_millis(100)).await;
            return Err(e).context("failed to fetch remote profile");
        }
    };

    let status_code = resp.status();
    if !status_code.is_success() {
        bail!("failed to fetch remote profile with status {status_code}")
    }

    let document = decode_subscription(&url, resp.headers(), resp.text())?;
    let extra = document.usage.map(|usage| PrfExtra {
        upload: usage.upload,
        download: usage.download,
        total: usage.total,
        expire: usage.expire,
    });
    Ok(DownloadedSubscription {
        suggested_name: document.filename,
        update_interval_minutes: document.update_interval_minutes,
        home: document.home.map(Into::into),
        body: document.body.into(),
        url,
        extra,
    })
}

pub(crate) async fn prepare_remote_refresh(
    downloaded: DownloadedSubscription,
    option: Option<&PrfOption>,
) -> Result<RemoteProfileRefresh> {
    let mut refresh = downloaded.into_refresh(option);
    append_missing_companions(&mut refresh.option).await?;
    Ok(refresh)
}

pub(super) fn build_merge_profile(uid: Option<String>) -> PrfItem {
    let (id, template) = if let Some(uid) = uid {
        (uid, tmpl::ITEM_MERGE.into())
    } else {
        (help::get_uid("m").into(), tmpl::ITEM_MERGE_EMPTY.into())
    };
    PrfItem::companion(
        CompanionKind::Merge,
        id,
        chrono::Local::now().timestamp() as usize,
        template,
    )
}

pub(super) fn build_script_profile(uid: Option<String>) -> PrfItem {
    let id = uid.unwrap_or_else(|| help::get_uid("s").into());
    PrfItem::companion(
        CompanionKind::Script,
        id,
        chrono::Local::now().timestamp() as usize,
        tmpl::ITEM_SCRIPT.into(),
    )
}

fn new_seq_item(prefix: &str, kind: CompanionKind, template: &str) -> PrfItem {
    PrfItem::companion(
        kind,
        help::get_uid(prefix).into(),
        chrono::Local::now().timestamp() as usize,
        template.into(),
    )
}

fn from_rules() -> PrfItem {
    new_seq_item("r", CompanionKind::Rules, tmpl::ITEM_RULES)
}

pub(super) fn from_proxies() -> PrfItem {
    new_seq_item("p", CompanionKind::Proxies, tmpl::ITEM_PROXIES)
}

fn from_groups() -> PrfItem {
    new_seq_item("g", CompanionKind::Groups, tmpl::ITEM_GROUPS)
}

pub(crate) async fn read_profile_item_file(file: Option<&str>) -> Result<String> {
    let file = file.ok_or_else(|| anyhow::anyhow!("could not find the file"))?;
    let path = dirs::app_profiles_dir()?.join(file);
    let content = fs::read_to_string(&path)
        .await
        .with_context(|| format!("failed to read the file \"{}\"", path.display()))?;
    Ok(content.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
        net::TcpListener,
    };

    #[tokio::test]
    async fn masks_invalid_subscription_url() -> Result<()> {
        let input = "https://example.com:bad/long-synthetic-segment?key=synthetic";
        let error = download_subscription(input, None, ProxyType::None)
            .await
            .err()
            .context("expected an invalid port")?;
        assert_eq!(
            error.to_string(),
            "failed to parse subscription URL: InvalidPort, input: https://example.com:bad/***?key=***"
        );
        Ok(())
    }

    #[tokio::test]
    async fn import_and_refresh_share_subscription_decoding() -> Result<()> {
        const BODY: &str = "# keep this comment\nproxies: []\n";
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/subscription", listener.local_addr()?);
        let server = tokio::spawn(async move {
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\
                Content-Disposition: attachment; filename=remote.yaml\r\n\
                Profile-Update-Interval: 2\r\n\
                Profile-Web-Page-Url: https://example.invalid/\r\n\
                Subscription-Userinfo: upload=1; download=2; total=3; expire=4\r\n\r\n{BODY}",
                BODY.len()
            );
            for _ in 0..2 {
                let (socket, _) = listener.accept().await?;
                let mut socket = BufReader::new(socket);
                let mut line = std::string::String::new();
                loop {
                    line.clear();
                    if socket.read_line(&mut line).await? == 0 || line == "\r\n" {
                        break;
                    }
                }
                socket.get_mut().write_all(response.as_bytes()).await?;
            }
            Ok::<_, std::io::Error>(())
        });
        let option = PrfOption {
            update_interval: Some(0),
            allow_auto_update: Some(false),
            timeout_seconds: Some(5),
            merge: Some("test-merge".into()),
            script: Some("test-script".into()),
            rules: Some("test-rules".into()),
            proxies: Some("test-proxies".into()),
            groups: Some("test-groups".into()),
            ..Default::default()
        };
        let item: clash_verge_profile::PrfItem = build_remote_profile(&url, None, None, Some(&option)).await?;
        let refresh_option = PrfOption {
            update_interval: None,
            ..option
        };
        let downloaded = download_subscription(&url, Some(&refresh_option), ProxyType::None).await?;
        let refresh = prepare_remote_refresh(downloaded, Some(&refresh_option)).await?;
        server.await??;
        assert_eq!(item.itype.as_deref(), Some("remote"));
        assert_eq!(item.name.as_deref(), Some("remote.yaml"));
        assert_eq!(item.home.as_deref(), Some("https://example.invalid/"));
        assert_eq!(item.file_data.as_deref(), Some(BODY));
        assert_eq!(item.current_merge().map(String::as_str), Some("test-merge"));
        let usage = item.extra.context("expected decoded usage")?;
        assert_eq!((usage.upload, usage.download, usage.total, usage.expire), (1, 2, 3, 4));
        let fetched_option = item.option.context("expected profile options")?;
        assert_eq!(fetched_option.update_interval, Some(0));
        assert_eq!(fetched_option.allow_auto_update, Some(false));

        assert_eq!(refresh.body.as_str(), BODY);
        assert_eq!(refresh.home, item.home);
        let usage = refresh.extra.context("expected refresh usage")?;
        assert_eq!((usage.upload, usage.download, usage.total, usage.expire), (1, 2, 3, 4));
        assert_eq!(
            refresh.option,
            PrfOption {
                update_interval: Some(120),
                ..fetched_option
            }
        );
        Ok(())
    }
}
