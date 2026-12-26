//! Keeps the geo databases of the app directory in step with those the Service's core uses.

use super::{
    active_service_capabilities, active_service_session,
    runtime_files::{Fetch, create_sync_temp, fetch_runtime_file, read_chunk, remove_temp},
};
use crate::{core::owner_identity::current_owner_credentials, utils::dirs};
use anyhow::Result;
use clash_verge_service_ipc::{OwnerCredentials, OwnerSessionProof, RuntimeFileOutcome, RuntimeFileRequest};
use phoenix_config_render::runtime_bundle::{GEO_ASSETS, readback::FileIdentity};
use phoenix_logging::{Type, logging};
use std::{
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

/// Pulls geo databases the service core rewrote, because validation reads the app dir.
pub(crate) async fn sync_runtime_geo_by_service() {
    if !active_service_capabilities().runtime_geo_read {
        return;
    }
    let (Ok(credentials), Ok(session), Ok(app_dir)) = (
        current_owner_credentials(),
        active_service_session(),
        dirs::app_home_dir(),
    ) else {
        return;
    };
    for asset in GEO_ASSETS {
        if let Err(error) = sync_runtime_geo(&credentials, &session, asset, &app_dir.join(asset)).await {
            logging!(warn, Type::Service, "failed to sync geo database {asset}: {error:#}");
        }
    }
}

async fn sync_runtime_geo(
    credentials: &OwnerCredentials,
    session: &OwnerSessionProof,
    asset: &str,
    target: &Path,
) -> Result<()> {
    let Ok(local) = tokio::fs::metadata(target).await else {
        return Ok(());
    };
    let request = RuntimeFileRequest {
        destination: asset.to_owned(),
        offset: u64::MAX,
    };
    let Some(RuntimeFileOutcome::Chunk {
        mtime_ns: Some(runtime_mtime_ns),
        ..
    }) = read_chunk(credentials, session, &request).await?
    else {
        return Ok(());
    };
    // A newer local file is a change the next staging still has to copy into the runtime.
    if UNIX_EPOCH + Duration::from_nanos(runtime_mtime_ns) <= local.modified()? {
        return Ok(());
    }
    let (temp, file) = create_sync_temp(target).await?;
    let result = async {
        if let Fetch::Complete(FileIdentity {
            mtime_ns: Some(mtime_ns),
            ..
        }) = fetch_runtime_file(credentials, session, asset, file).await?
        {
            // Matching the runtime copy's time lets the service skip copying these bytes straight back.
            std::fs::File::options()
                .write(true)
                .open(&temp)?
                .set_modified(UNIX_EPOCH + Duration::from_nanos(mtime_ns))?;
            tokio::fs::rename(&temp, target).await?;
        }
        anyhow::Ok(())
    }
    .await;
    remove_temp(&temp).await;
    result
}
