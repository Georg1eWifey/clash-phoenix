use super::CmdResult;
use crate::{
    cmd::StringifyErr as _,
    core::{
        SilentUpdater,
        updater::{DownloadEvent, InstallUpdateOutcome},
    },
    feat,
    utils::dirs,
};
use tokio::sync::mpsc::UnboundedSender;
use tristr::alias::String;

pub fn open_app_dir() -> CmdResult<()> {
    let app_dir = dirs::app_home_dir().stringify_err()?;
    open::that(app_dir).stringify_err()
}

pub async fn open_core_dir() -> CmdResult<()> {
    // A downloaded core lives in its own data directory, not beside the app.
    let core = crate::config::Config::verge().await.latest_arc().get_valid_clash_core();
    let core_dir = dirs::clash_core_path(&core).stringify_err()?;
    let core_dir = core_dir.parent().ok_or("failed to get core dir")?;
    open::that(core_dir).stringify_err()
}

pub fn open_logs_dir() -> CmdResult<()> {
    let log_dir = dirs::app_logs_dir().stringify_err()?;
    open::that(log_dir).stringify_err()
}

pub async fn exit_app() {
    feat::quit().await;
}

pub async fn restart_app() -> CmdResult<()> {
    feat::restart_app().await;
    Ok(())
}

pub async fn install_update(
    version: std::string::String,
    on_event: UnboundedSender<DownloadEvent>,
) -> CmdResult<InstallUpdateOutcome> {
    SilentUpdater::global()
        .install_update(&version, |event| {
            let _ = on_event.send(event);
        })
        .await
        .stringify_err()
}

pub fn cancel_update_download() {
    SilentUpdater::global().cancel_download();
}

pub fn get_app_dir() -> CmdResult<std::string::String> {
    let app_home_dir = dirs::app_home_dir().stringify_err()?.to_string_lossy().into();
    Ok(app_home_dir)
}

pub async fn download_icon_cache(
    url: std::string::String,
    name: std::string::String,
) -> CmdResult<std::string::String> {
    let url: String = url.into();
    let name: String = name.into();
    feat::download_icon_cache(url, name).await.map(Into::into)
}

pub async fn copy_icon_file(path: std::string::String, icon_info: feat::IconInfo) -> CmdResult<std::string::String> {
    let path: String = path.into();
    feat::copy_icon_file(path, icon_info).await.map(Into::into)
}
