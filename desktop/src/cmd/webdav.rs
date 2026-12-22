use super::{CmdResult, CommandFailure, coded_error, proxy_aware_error};
use crate::{cmd::StringifyErr as _, config::IVerge, core, feat};
use tristr::alias::String;

/// Lets the interface name the setting that decides whether the certificate is accepted.
fn webdav_error(error: &anyhow::Error) -> CommandFailure {
    if error.is::<core::backup::UntrustedCertificate>() {
        coded_error("WEBDAV_CERTIFICATE_UNTRUSTED", error)
    } else {
        proxy_aware_error(error)
    }
}

pub async fn save_webdav_config(
    url: std::string::String,
    username: std::string::String,
    password: std::string::String,
    accept_invalid_certs: bool,
) -> CmdResult<()> {
    let url: String = url.into();
    let username: String = username.into();
    let password: String = password.into();
    let patch = IVerge {
        webdav_url: Some(url),
        webdav_username: Some(username),
        webdav_password: Some(password),
        webdav_accept_invalid_certs: Some(accept_invalid_certs),
        ..IVerge::default()
    };
    feat::patch_verge(&patch, false).await.stringify_err()?;
    core::backup::WebDavClient::global().reset();
    Ok(())
}

pub async fn create_webdav_backup() -> CmdResult<()> {
    feat::create_backup_and_upload_webdav()
        .await
        .map_err(|error| webdav_error(&error))
}

pub async fn list_webdav_backup() -> CmdResult<Vec<reqwest_dav::list_cmd::ListFile>> {
    feat::list_wevdav_backup().await.map_err(|error| webdav_error(&error))
}

pub async fn delete_webdav_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::delete_webdav_backup(filename)
        .await
        .map_err(|error| webdav_error(&error))
}

pub async fn restore_webdav_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::restore_webdav_backup(filename)
        .await
        .map_err(|error| webdav_error(&error))
}
