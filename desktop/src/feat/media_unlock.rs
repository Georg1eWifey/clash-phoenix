use anyhow::{Result, anyhow};
use phoenix_media_unlock::UnlockItem;
use reqwest::{Client, Proxy};
use std::time::Duration;

async fn create_client() -> Result<Client> {
    let port = crate::config::MixedPort::effective().await;
    let proxy = Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|error| anyhow!("创建代理失败: {error}"))?;

    Client::builder()
        .use_rustls_tls()
        .http1_only()
        .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36")
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .tcp_keepalive(Duration::from_secs(60))
        .cookie_store(true)
        .proxy(proxy)
        .build()
        .map_err(|error| anyhow!("创建HTTP客户端失败: {error}"))
}

pub async fn check_media_unlock(on_complete: impl Fn(UnlockItem) + Send + Sync) -> Result<()> {
    let client = create_client().await?;
    phoenix_media_unlock::check_media_unlock(&client, |item| on_complete(item.clone())).await;
    Ok(())
}

pub async fn check_media_unlock_item(name: &str) -> Result<UnlockItem> {
    let client = create_client().await?;
    phoenix_media_unlock::check_media_unlock_item(&client, name)
        .await
        .map_err(anyhow::Error::msg)
}
