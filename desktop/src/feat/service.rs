use crate::core::{CoreManager, runstate::PendingAction, service};
use anyhow::Result;

#[derive(Debug, PartialEq, Eq)]
pub enum ServiceInstallOutcome {
    Installed,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    Sidecar {
        reason: String,
    },
}

/// Installs, reinstalls or repairs the Service.
pub async fn install_service(action: PendingAction) -> Result<ServiceInstallOutcome> {
    let manager = CoreManager::global();
    let result = {
        let _lifecycle = manager.lifecycle_lock.lock().await;
        if !matches!(action, PendingAction::Install) {
            manager.controlled_stop_core_inner().await?;
        }
        service::change_service(action).await
    };
    #[cfg(windows)]
    return finish_service_installation(result, async |reason| manager.continue_with_sidecar(Some(reason)).await).await;

    #[cfg(not(windows))]
    result.map(|()| ServiceInstallOutcome::Installed)
}

/// An installed Service that may not run our core still leaves Sidecar.
#[cfg(any(windows, test))]
async fn finish_service_installation(
    installation: Result<()>,
    fallback: impl AsyncFnOnce(&str) -> Result<()>,
) -> Result<ServiceInstallOutcome> {
    use clash_verge_service_ipc::{CoreAvailability, management::InstallationVerificationError};

    let Err(error) = installation else {
        return Ok(ServiceInstallOutcome::Installed);
    };
    let Some(failure) = error.downcast_ref::<InstallationVerificationError>() else {
        return Err(error);
    };
    let reasons = failure
        .status
        .cores
        .iter()
        .filter_map(|core| match &core.availability {
            CoreAvailability::Rejected { reason } => Some(format!("{}: {reason}", core.name)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if reasons.is_empty() {
        return Err(error);
    }
    let reason = reasons.join("\n");
    fallback(reason.as_str()).await?;
    Ok(ServiceInstallOutcome::Sidecar { reason })
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{ServiceInstallOutcome, finish_service_installation};
    use clash_verge_service_ipc::{
        CoreAvailability, CoreInspection, InstallationStatus, ProtocolInfo, management::InstallationVerificationError,
    };
    use std::cell::Cell;

    #[tokio::test]
    async fn rejected_installation_reports_sidecar_only_after_successful_continuation() {
        let reason = "core path C:\\ is writable by Everyone";
        for (availability, fallback_ready) in [
            (None, false),
            (Some(CoreAvailability::Missing), false),
            (Some(CoreAvailability::DigestMismatch), false),
            (Some(CoreAvailability::Rejected { reason: reason.into() }), false),
            (Some(CoreAvailability::Rejected { reason: reason.into() }), true),
        ] {
            let fallback_called = Cell::new(false);
            let rejected = matches!(&availability, Some(CoreAvailability::Rejected { .. }));
            let error = match availability {
                Some(availability) => anyhow::Error::new(InstallationVerificationError {
                    status: InstallationStatus {
                        service_sha256: String::new(),
                        protocol: ProtocolInfo::current(),
                        cores: vec![CoreInspection {
                            name: "verge-mihomo.exe".into(),
                            availability,
                        }],
                        core_busy: false,
                    },
                }),
                None => anyhow::anyhow!("{reason}"),
            }
            .context("install service failed");
            let result = finish_service_installation(Err(error), async |_| {
                fallback_called.set(true);
                anyhow::ensure!(fallback_ready, "another core is running");
                Ok(())
            })
            .await;

            assert_eq!(fallback_called.get(), rejected);
            if rejected && fallback_ready {
                assert_eq!(
                    result.expect("Sidecar took over"),
                    ServiceInstallOutcome::Sidecar {
                        reason: format!("verge-mihomo.exe: {reason}")
                    }
                );
            } else {
                let error = result.expect_err("an unavailable fallback must remain an error");
                let expected = if rejected {
                    "another core is running"
                } else {
                    "install service failed"
                };
                assert_eq!(error.to_string(), expected);
            }
        }
    }
}
