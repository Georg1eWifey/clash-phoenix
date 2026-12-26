use crate::core::notify::{Refresh, announce};
use anyhow::{Context as _, Result, ensure};
use phoenix_config_render::dns_policy::{ProfileDnsSettings, dns_override_source};
use phoenix_logging::{Type, logging};
use phoenix_task::draft::DraftTransaction;
use serde_yaml_ng::Mapping;
use std::{io::ErrorKind, path::PathBuf};
use tristr::alias::String;

use crate::{
    config::{
        Config, mihomo_yaml,
        profiles::{PROFILE_WRITE_LOCK, current_mapping},
    },
    constants::files::DNS_CONFIG,
    core::{
        CoreManager,
        validate::{CoreConfigValidator, ValidationOutcome},
    },
    utils::{dirs, help},
};

fn dns_config_path() -> Result<PathBuf> {
    Ok(dirs::app_home_dir()?.join(DNS_CONFIG))
}

/// The saved DNS settings, if there are any.
pub async fn read_dns_config() -> Result<Option<std::string::String>> {
    match tokio::fs::read_to_string(dns_config_path()?).await {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub async fn save_dns_config(config: &Mapping) -> Result<()> {
    let path = dns_config_path()?;
    help::save_yaml_str(&path, &mihomo_yaml::serialize_for_export(config)?, None).await?;
    logging!(info, Type::Config, "DNS config saved to {path:?}");
    Ok(())
}

/// Checks the saved fragment only; the merged result is validated on apply.
pub async fn validate_dns_config() -> Result<ValidationOutcome> {
    let path = dns_config_path()?;
    if !path.exists() {
        return Ok(ValidationOutcome::invalid_from_message("DNS config file not found"));
    }
    CoreConfigValidator::validate_config_file_outcome(path.to_str().unwrap_or_default(), Some(true)).await
}

pub async fn apply_dns_config() -> Result<()> {
    let content = read_dns_config().await?.context("DNS config file not found")?;
    serde_yaml_ng::from_str::<Mapping>(&content)?;
    CoreManager::global()
        .update_config_checked()
        .await
        .inspect_err(|error| logging!(error, Type::Config, "failed to apply the config with DNS: {error:#}"))?;
    logging!(info, Type::Config, "DNS config successfully applied");
    announce(Refresh::Clash);
    Ok(())
}

pub enum DnsOverrideOutcome {
    Applied,
    ConfirmationRequired { source: String },
}

pub async fn set_dns_override(
    profile_uid: String,
    enabled: bool,
    confirmation: Option<String>,
) -> Result<DnsOverrideOutcome> {
    let _profile_write = PROFILE_WRITE_LOCK.lock().await;
    let _config_write = Config::lock_config_write().await;
    let profiles = Config::profiles().await.data_arc();
    ensure!(
        profiles.current.as_ref() == Some(&profile_uid),
        "The active profile changed; retry the DNS setting"
    );
    let source = dns_override_source(
        profiles.current.as_deref().unwrap_or_default(),
        &current_mapping(&profiles).await?,
    )?;
    let settings = match ProfileDnsSettings::request(enabled, source, confirmation) {
        Ok(settings) => settings,
        Err(required) => {
            return Ok(DnsOverrideOutcome::ConfirmationRequired {
                source: required.source,
            });
        }
    };

    if enabled {
        let content = tokio::fs::read_to_string(dns_config_path()?).await?;
        serde_yaml_ng::from_str::<Mapping>(&content)?;
    }

    let verge = Config::verge().await;
    let transaction = DraftTransaction::begin(vec![&verge])?;
    verge.edit_draft(|draft| {
        draft.profile_dns_settings.insert(profile_uid.clone(), settings);
    });
    CoreManager::global().update_config_checked().await?;

    let state = Config::runtime().await.data_arc().dns_override.clone();
    let mut outcome = DnsOverrideOutcome::Applied;
    // A subscription update can replace the file while Mihomo is validating it.
    if enabled && let Some(state) = state.filter(|state| !state.enabled()) {
        verge.edit_draft(|draft| {
            draft
                .profile_dns_settings
                .insert(profile_uid, ProfileDnsSettings::default());
        });
        if let Some(source) = state.into_source() {
            outcome = DnsOverrideOutcome::ConfirmationRequired { source };
        }
    }

    transaction.commit();
    // Core and memory state remain applied even when persistence fails.
    let result = verge.data_arc().save_file().await;
    announce(Refresh::Verge);
    announce(Refresh::Clash);
    result?;
    Ok(outcome)
}
