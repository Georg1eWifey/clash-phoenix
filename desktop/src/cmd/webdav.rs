use super::CmdResult;
use crate::{cmd::StringifyErr as _, config::IVerge, core, feat};
use tristr::alias::String;

pub async fn save_webdav_config(
    url: std::string::String,
    username: std::string::String,
    password: std::string::String,
) -> CmdResult<()> {
    let url: String = url.into();
    let username: String = username.into();
    let password: String = password.into();
    let patch = IVerge {
        webdav_url: Some(url),
        webdav_username: Some(username),
        webdav_password: Some(password),
        ..IVerge::default()
    };
    feat::patch_verge(&patch, false).await.stringify_err()?;
    core::backup::WebDavClient::global().reset();
    Ok(())
}

pub async fn create_webdav_backup() -> CmdResult<()> {
    feat::create_backup_and_upload_webdav().await.stringify_err()
}

pub async fn list_webdav_backup() -> CmdResult<Vec<reqwest_dav::list_cmd::ListFile>> {
    feat::list_wevdav_backup().await.stringify_err()
}

pub async fn delete_webdav_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::delete_webdav_backup(filename).await.stringify_err()
}

pub async fn restore_webdav_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::restore_webdav_backup(filename)
        .await
        .map_err(|error| super::proxy_aware_error(&error))
}
