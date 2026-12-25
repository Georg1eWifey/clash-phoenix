use crate::{config::Config, utils::dirs};
use anyhow::{Context as _, Result};

pub fn open_app_dir() -> Result<()> {
    Ok(open::that(dirs::app_home_dir()?)?)
}

pub async fn open_core_dir() -> Result<()> {
    // A downloaded core lives in its own data directory, not beside the app.
    let core = Config::verge().await.latest_arc().get_valid_clash_core();
    let core = dirs::clash_core_path(&core)?;
    Ok(open::that(core.parent().context("failed to get core dir")?)?)
}

pub fn open_logs_dir() -> Result<()> {
    Ok(open::that(dirs::app_logs_dir()?)?)
}
