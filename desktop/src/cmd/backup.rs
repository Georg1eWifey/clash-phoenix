use super::CmdResult;
use crate::{cmd::StringifyErr as _, feat};
use feat::LocalBackupFile;
use tristr::alias::String;

pub async fn create_local_backup() -> CmdResult<()> {
    feat::create_local_backup().await.stringify_err()
}

pub async fn local_backup_folder() -> CmdResult<(std::path::PathBuf, bool)> {
    feat::local_backup_folder().await.stringify_err()
}

pub async fn set_local_backup_dir(dir: Option<std::string::String>) -> CmdResult<()> {
    feat::set_local_backup_dir(dir.map(Into::into)).await.stringify_err()
}

pub async fn open_local_backup_folder() -> CmdResult<()> {
    let dir = crate::utils::dirs::local_backup_dir().await.stringify_err()?;
    open::that(dir).stringify_err()
}

pub async fn list_local_backup() -> CmdResult<Vec<LocalBackupFile>> {
    feat::list_local_backup().await.stringify_err()
}

pub async fn delete_local_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::delete_local_backup(filename).await.stringify_err()
}

pub async fn restore_local_backup(filename: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    feat::restore_local_backup(filename)
        .await
        .map_err(|error| super::proxy_aware_error(&error))
}

pub async fn import_local_backup(source: std::string::String) -> CmdResult<std::string::String> {
    let source: String = source.into();
    feat::import_local_backup(source).await.map(Into::into).stringify_err()
}

pub async fn export_local_backup(filename: std::string::String, destination: std::string::String) -> CmdResult<()> {
    let filename: String = filename.into();
    let destination: String = destination.into();
    feat::export_local_backup(filename, destination).await.stringify_err()
}
