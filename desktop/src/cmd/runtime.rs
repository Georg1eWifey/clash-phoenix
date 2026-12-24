use super::CmdResult;
use crate::{
    cmd::StringifyErr as _,
    config::{Config, mihomo_yaml},
};
use anyhow::{Context as _, anyhow};

pub async fn get_runtime_yaml() -> CmdResult<std::string::String> {
    let runtime = Config::runtime().await;
    let runtime = runtime.latest_arc();

    let config = runtime.config.as_ref();
    config
        .ok_or_else(|| anyhow!("failed to parse config to yaml file"))
        .and_then(|config| mihomo_yaml::serialize_for_export(config).context("failed to convert config to yaml"))
        .stringify_err()
}

pub fn take_discarded_keys_notice() -> Option<std::string::String> {
    crate::enhance::take_discarded_keys_notice().map(Into::into)
}

pub fn take_retired_keys_notice() -> Option<std::string::String> {
    crate::enhance::take_retired_keys_notice().map(Into::into)
}
