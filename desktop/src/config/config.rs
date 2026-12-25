use super::{IClashTemp, IProfiles, IVerge, MixedPort, mihomo_yaml};
use crate::core::notify::NoticeStatus;
use crate::{
    config::{
        prfitem::{build_merge_profile, build_script_profile},
        profiles::{append_to_profile_index, load_profiles, save_profiles},
        runtime::{IRuntime, MISSING_RUNTIME, RuntimeSnapshot},
    },
    constants::files,
    core::{
        CoreManager,
        handle::Handle,
        listener::MIXED_PORT_KEY,
        tray,
        validate::{CoreConfigValidator, ValidationOutcome},
    },
    enhance,
    process::AsyncHandler,
    utils::{dirs, help},
};
use anyhow::{Context as _, Result, anyhow};
use phoenix_config_render::runtime_bundle::resolve_provider_path_conflicts;
use phoenix_config_render::sanitize_tunnels_proxy;
use phoenix_logging::{Type, logging, logging_error};
use phoenix_task::draft::Draft;
use phoenix_task::retry::{RetryError, RetryPolicy, retry};
use std::path::PathBuf;
use tokio::sync::{Mutex, MutexGuard, OnceCell};
use tristr::alias::String;

pub(crate) struct Config {
    clash_config: Draft<IClashTemp>,
    verge_config: Draft<IVerge>,
    profiles_config: Draft<IProfiles>,
    runtime_config: Draft<IRuntime>,
}

static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::const_new(());

static RUNTIME_YAML_CACHE: parking_lot::Mutex<Option<(u64, std::sync::Arc<std::string::String>)>> =
    parking_lot::Mutex::new(None);

/// Outlasts the longest check of the core that can hold the validator.
const BUSY_VALIDATOR: RetryPolicy = RetryPolicy::fixed(
    std::num::NonZeroUsize::MIN.saturating_add(500),
    std::time::Duration::from_millis(200),
);

/// Runs `check` again while another check holds the validator.
async fn validate_when_free<F>(mut check: impl FnMut() -> F + Send) -> Result<ValidationOutcome>
where
    F: Future<Output = Result<ValidationOutcome>> + Send,
{
    retry(BUSY_VALIDATOR, |_| {
        let checked = check();
        async {
            match checked.await {
                Ok(ValidationOutcome::Busy) => Err(RetryError::Retry(ValidationOutcome::Busy)),
                checked => Ok(checked),
            }
        }
    })
    .await
    .unwrap_or_else(Ok)
}

/// The notice for starting with the default configuration, or `None` if the generated one stays.
fn default_config_notice(checked: &Result<ValidationOutcome>) -> Option<(NoticeStatus, String)> {
    match checked {
        Ok(ValidationOutcome::Valid) => {
            logging!(debug, Type::Config, "配置验证成功");
            None
        }
        // Nothing was found wrong with it, and the core still checks it when it starts.
        Ok(ValidationOutcome::Busy) => {
            logging!(
                warn,
                Type::Config,
                "The validator stayed busy; starting with the unchecked configuration"
            );
            None
        }
        Ok(outcome) => {
            let error_msg: String = outcome.to_string().into();
            logging!(
                warn,
                Type::Config,
                "[首次启动] 配置验证未通过，使用默认最小配置启动: {}",
                error_msg
            );
            Some((NoticeStatus::ConfigValidateBootError, error_msg))
        }
        Err(err) => {
            logging!(warn, Type::Config, "验证过程执行失败: {err:#}");
            Some((NoticeStatus::ConfigValidateProcessTerminated, String::new()))
        }
    }
}

impl Config {
    async fn global() -> &'static Self {
        static CONFIG: OnceCell<Config> = OnceCell::const_new();
        CONFIG
            .get_or_init(|| async {
                Self {
                    clash_config: Draft::new(IClashTemp::new().await),
                    verge_config: Draft::new(IVerge::new().await),
                    profiles_config: Draft::new(load_profiles().await),
                    runtime_config: Draft::new(IRuntime::default()),
                }
            })
            .await
    }

    pub async fn clash() -> Draft<IClashTemp> {
        Self::global().await.clash_config.clone()
    }

    pub async fn verge() -> Draft<IVerge> {
        Self::global().await.verge_config.clone()
    }

    pub async fn profiles() -> Draft<IProfiles> {
        Self::global().await.profiles_config.clone()
    }

    pub async fn runtime() -> Draft<IRuntime> {
        Self::global().await.runtime_config.clone()
    }

    /// Serializes transactions sharing configuration draft layers.
    pub(crate) async fn lock_config_write() -> MutexGuard<'static, ()> {
        CONFIG_WRITE_LOCK.lock().await
    }

    pub(crate) fn try_lock_config_write() -> Result<MutexGuard<'static, ()>> {
        CONFIG_WRITE_LOCK
            .try_lock()
            .map_err(|_| anyhow!("configuration update is already running"))
    }

    pub async fn init_config_before_window() -> Result<()> {
        Self::ensure_default_profile_items().await?;

        let verge = Self::verge().await.latest_arc();
        phoenix_i18n::sync_locale(verge.language.as_deref());

        Ok(())
    }

    pub(crate) async fn disable_tun_and_persist() -> Result<()> {
        let verge = Self::verge().await;
        verge.edit_draft(|draft| {
            draft.enable_tun_mode = Some(false);
        });
        verge.apply();
        verge.data_arc().save_file().await?;
        Handle::refresh_verge();
        let _ = tray::Tray::global().update_menu().await;
        Ok(())
    }

    pub async fn init_runtime_config() -> Result<()> {
        let fallback_applied = match Self::resolve_startup_mixed_port().await {
            Ok(applied) => applied,
            Err(error) => {
                Self::block_startup_core(&error);
                return Err(error);
            }
        };
        if !fallback_applied {
            Self::generate_and_validate().await?;
        }

        Self::runtime().await.apply();
        logging_error!(Type::Config, Self::sync_dns_override().await);

        Ok(())
    }

    async fn ensure_default_profile_items() -> Result<()> {
        let profiles = Self::profiles().await;
        if profiles.latest_arc().items.is_none() {
            logging!(
                warn,
                Type::Config,
                "Profile items 无法加载，跳过默认项初始化以保留现有配置文件"
            );
            return Ok(());
        }

        if profiles.latest_arc().get_item("Merge").is_err() {
            let merge_item = &mut build_merge_profile(Some("Merge".into()));
            append_to_profile_index(&profiles, merge_item).await?;
        }
        if profiles.latest_arc().get_item("Script").is_err() {
            let script_item = &mut build_script_profile(Some("Script".into()));
            append_to_profile_index(&profiles, script_item).await?;
        }
        Ok(())
    }

    /// Falls back to the default configuration, with a notice, when the generated one is not usable.
    async fn generate_and_validate() -> Result<()> {
        if let Err(err) = Self::generate().await {
            let error_msg: String = err.to_string().into();
            logging!(error, Type::Config, "生成运行时配置失败: {}", error_msg);
            CoreManager::global()
                .use_default_config(NoticeStatus::ConfigValidateBootError, &error_msg)
                .await?;
            return Ok(());
        }
        logging!(debug, Type::Config, "生成运行时配置成功");

        // Run file first: startup rewrites it via use_default_config when validation fails.
        let config_result = match Self::runtime_config_yaml().await {
            Ok(yaml) => Self::write_runtime_file(&yaml).await.map(|_| yaml),
            Err(error) => Err(error),
        };

        if let Ok(yaml) = &config_result {
            logging!(debug, Type::Config, "开始验证配置");

            let checked = validate_when_free(|| CoreConfigValidator::global().validate_config_outcome_with(yaml)).await;
            match default_config_notice(&checked) {
                Some((status, message)) => CoreManager::global().use_default_config(status, &message).await,
                None => Ok(()),
            }
        } else {
            let error_msg = config_result.err().map_or_default(|err| err.to_string());
            logging!(warn, Type::Config, "生成配置文件失败，使用默认配置: {error_msg}");
            CoreManager::global()
                .use_default_config(NoticeStatus::ConfigValidateError, "")
                .await
        }
    }

    pub async fn generate_file() -> Result<PathBuf> {
        let yaml = Self::runtime_config_yaml().await?;
        Self::write_runtime_file(&yaml).await
    }

    async fn runtime_config_yaml() -> Result<std::sync::Arc<std::string::String>> {
        Ok(Self::runtime_snapshot().await?.yaml)
    }

    pub(crate) async fn runtime_snapshot() -> Result<RuntimeSnapshot> {
        Self::snapshot_of(Self::runtime().await).await
    }

    pub(super) async fn snapshot_of(runtime: Draft<IRuntime>) -> Result<RuntimeSnapshot> {
        AsyncHandler::spawn_blocking(move || {
            let latest = runtime.latest_arc();
            let runtime = if latest.config.is_some() {
                latest
            } else {
                runtime.data_arc()
            };
            let config = runtime.config.as_ref().context(MISSING_RUNTIME)?;
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(config, &mut hasher);
            let key = std::hash::Hasher::finish(&hasher);
            if let Some((cached_key, cached)) = RUNTIME_YAML_CACHE.lock().as_ref()
                && *cached_key == key
            {
                let yaml = std::sync::Arc::clone(cached);
                return Ok(RuntimeSnapshot { runtime, yaml });
            }
            let yaml = std::sync::Arc::new(mihomo_yaml::serialize(config)?);
            *RUNTIME_YAML_CACHE.lock() = Some((key, std::sync::Arc::clone(&yaml)));
            Ok(RuntimeSnapshot { runtime, yaml })
        })
        .await
        .map_err(|join| anyhow!("runtime serialization task failed: {join}"))?
    }

    pub(crate) async fn write_runtime_file(yaml: &str) -> Result<PathBuf> {
        let path = dirs::app_home_dir()?.join(files::RUNTIME_CONFIG);
        help::save_yaml_str(&path, yaml, Some("# Generated by Clash Phoenix")).await?;
        Ok(path)
    }

    pub async fn generate() -> Result<()> {
        let profiles = Self::profiles().await.latest_arc();
        let runtime = Self::render(&profiles).await?;
        Self::runtime().await.replace_draft(runtime);
        Ok(())
    }

    pub(super) async fn render(profiles: &IProfiles) -> Result<IRuntime> {
        let (mut config, exists_keys, logs, dns_override) = enhance::render_runtime_config(profiles).await?;

        resolve_provider_path_conflicts(&mut config, &dirs::app_home_dir()?)?;
        sanitize_tunnels_proxy(&mut config);
        // Apply only to generated core config so the saved choice survives the next launch.
        if let Some(port) = MixedPort::session_fallback() {
            config.insert(MIXED_PORT_KEY.into(), port.into());
        }

        Ok(IRuntime {
            config: Some(config),
            dns_override: Some(dns_override),
            exists_keys,
            chain_logs: logs,
        })
    }

    pub async fn verify_config_initialization() {
        if Self::startup_core_block_reason().is_some() {
            return;
        }

        let policy = RetryPolicy::exponential(
            std::num::NonZeroUsize::MIN.saturating_add(10),
            std::time::Duration::from_millis(100),
            std::time::Duration::from_secs(2),
        );

        if let Err(e) = retry(policy, |_| async {
            if Self::runtime().await.latest_arc().config.is_some() {
                return Ok(());
            }
            Self::generate().await.map_err(RetryError::Retry)
        })
        .await
        {
            logging!(error, Type::Setup, "Config init verification failed: {e:#}");
        }
    }

    /// Commits drafts during exit/restart/shutdown so user changes are not lost.
    pub async fn apply_all_and_save_file() {
        logging!(debug, Type::Config, "save all draft data");
        let save_clash_task = AsyncHandler::spawn(|| async {
            let clash = Self::clash().await;
            clash.apply();
            logging_error!(Type::Config, clash.data_arc().save_config().await);
        });

        let save_verge_task = AsyncHandler::spawn(|| async {
            let verge = Self::verge().await;
            verge.apply();
            logging_error!(Type::Config, verge.data_arc().save_file().await);
        });

        let save_profiles_task = AsyncHandler::spawn(|| async {
            let _profile_write = super::profiles::PROFILE_WRITE_LOCK.lock().await;
            let profiles = Self::profiles().await;
            profiles.apply();
            logging_error!(Type::Config, save_profiles(&profiles.data_arc()).await);
        });

        let _ = tokio::join!(save_clash_task, save_verge_task, save_profiles_task);
        logging!(info, Type::Config, "save all draft data finished");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::validate::ValidationErrorKind;
    use std::future::ready;

    #[tokio::test(start_paused = true)]
    async fn a_busy_validator_is_waited_for_instead_of_losing_the_configuration() {
        let mut calls = 0;
        let checked = validate_when_free(|| {
            calls += 1;
            ready(Ok(if calls < 4 {
                ValidationOutcome::Busy
            } else {
                ValidationOutcome::Valid
            }))
        })
        .await;
        assert!(checked.as_ref().is_ok_and(ValidationOutcome::is_valid));
        assert_eq!(calls, 4);
        assert!(default_config_notice(&checked).is_none());

        // Another check that never ends does not hold up the start, and is no verdict either.
        let checked = validate_when_free(|| ready(Ok(ValidationOutcome::Busy))).await;
        assert!(matches!(checked, Ok(ValidationOutcome::Busy)));
        assert!(default_config_notice(&checked).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_rejected_configuration_still_falls_back_at_once() {
        let mut calls = 0;
        let rejected = validate_when_free(|| {
            calls += 1;
            ready(Ok(ValidationOutcome::invalid(
                ValidationErrorKind::CoreRejected,
                "bad rule",
            )))
        })
        .await;
        assert_eq!(calls, 1);
        assert_eq!(
            default_config_notice(&rejected),
            Some((NoticeStatus::ConfigValidateBootError, "bad rule".into()))
        );

        let failed = validate_when_free(|| ready(Err(anyhow!("no core")))).await;
        assert_eq!(
            default_config_notice(&failed),
            Some((NoticeStatus::ConfigValidateProcessTerminated, String::new()))
        );
    }
}
