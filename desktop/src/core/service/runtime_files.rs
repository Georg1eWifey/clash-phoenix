//! Reads files of the runtime directory that only the Service can open.

use crate::constants;
use anyhow::{Context as _, Result, bail};
use clash_verge_service_ipc::{
    OwnerCredentials, OwnerSessionProof, RuntimeFileOutcome, RuntimeFileRequest, ServiceErrorCode,
};
use phoenix_config_render::runtime_bundle::readback::{ChunkAction, FileIdentity, FileRead};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static SYNC_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) enum Fetch {
    Complete(FileIdentity),
    NotReady,
    SessionLost,
}

// mihomo rewrites caches in place; reject changing or recently modified files.
pub(super) async fn fetch_runtime_file(
    credentials: &OwnerCredentials,
    session: &OwnerSessionProof,
    destination: &str,
    mut file: tokio::fs::File,
) -> Result<Fetch> {
    use tokio::io::AsyncWriteExt as _;

    let mut read = FileRead::default();
    let mut request = RuntimeFileRequest {
        destination: destination.to_owned(),
        offset: 0,
    };
    loop {
        request.offset = read.offset();
        let Some(chunk) = read_chunk(credentials, session, &request).await? else {
            return Ok(Fetch::SessionLost);
        };
        let RuntimeFileOutcome::Chunk { hex, len, mtime_ns } = chunk else {
            return Ok(Fetch::NotReady);
        };
        let identity = FileIdentity { len, mtime_ns };
        match read.observe(identity, constants::timing::RUNTIME_PROVIDER_SETTLE, now_ns) {
            ChunkAction::NotReady => return Ok(Fetch::NotReady),
            ChunkAction::Complete => {
                file.flush().await?;
                return Ok(Fetch::Complete(identity));
            }
            ChunkAction::Write => {}
        }
        let chunk = decode_hex(&hex).context("服务返回了无效的运行时文件")?;
        if chunk.is_empty() {
            bail!("the service returned an empty chunk before the end of the file");
        }
        file.write_all(&chunk).await?;
        if !read.record_write(chunk.len()) {
            return Ok(Fetch::NotReady);
        }
    }
}

/// `None` means session loss, not an absent file.
pub(super) async fn read_chunk(
    credentials: &OwnerCredentials,
    session: &OwnerSessionProof,
    request: &RuntimeFileRequest,
) -> Result<Option<RuntimeFileOutcome>> {
    let response = clash_verge_service_ipc::read_runtime_file(credentials, session, request)
        .await
        .context("无法连接到Clash Phoenix Service")?;
    if response.code == ServiceErrorCode::NotActive as u16
        || response.code == ServiceErrorCode::StaleOwnerSession as u16
    {
        return Ok(None);
    }
    if response.code > 0 {
        bail!(response.message);
    }
    Ok(Some(response.data.context("服务未返回运行时文件")?))
}

pub(super) fn decode_hex(encoded: &str) -> Result<Vec<u8>> {
    if !encoded.len().is_multiple_of(2) {
        bail!("hex payload has an odd length");
    }
    (0..encoded.len())
        .step_by(2)
        .map(|offset| u8::from_str_radix(&encoded[offset..offset + 2], 16).context("hex payload is malformed"))
        .collect()
}

fn now_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since_epoch| since_epoch.as_nanos())
}

// Exclusive creation protects existing files from truncation and cleanup.
pub(super) async fn create_sync_temp(target: &Path) -> Result<(PathBuf, tokio::fs::File)> {
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("failed to create provider cache directory {}", parent.display()))?;
    }
    let name = target.file_name().map_or_default(|name| name.to_string_lossy());
    use phoenix_task::retry::{RetryError, RetryPolicy, retry};
    retry(
        RetryPolicy::fixed(std::num::NonZeroUsize::MIN.saturating_add(7), std::time::Duration::ZERO),
        |_| async {
            let sequence = SYNC_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temp = target.with_file_name(format!(".{name}.sync-{}-{sequence}.tmp", std::process::id()));
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .await
            {
                Ok(file) => Ok((temp, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(RetryError::Retry(
                    anyhow::anyhow!("no free temporary name beside {}", target.display()),
                )),
                Err(error) => Err(RetryError::Stop(
                    anyhow::anyhow!(error).context(format!("failed to create {}", temp.display())),
                )),
            }
        },
    )
    .await
}

pub(super) async fn remove_temp(temp: &Path) {
    let _ = tokio::fs::remove_file(temp).await;
}
