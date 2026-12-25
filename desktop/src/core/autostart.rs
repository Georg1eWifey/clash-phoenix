use crate::config::Config;
use anyhow::Result;
use phoenix_logging::{Type, logging};

pub async fn update_launch() -> Result<()> {
    let enabled = Config::verge().await.latest_arc().enable_auto_launch.unwrap_or(false);
    logging!(info, Type::System, "Setting auto-launch enabled state to: {enabled}");
    #[cfg(windows)]
    crate::utils::schtasks::set_auto_launch(enabled, crate::core::sysinfo::is_admin()).await?;

    #[cfg(not(windows))]
    tokio::task::spawn_blocking(move || -> Result<()> {
        let exe = std::env::current_exe()?;
        let mut builder = auto_launch::AutoLaunchBuilder::new();
        builder.set_app_path(crate::utils::dirs::path_to_str(&exe)?);
        #[cfg(target_os = "macos")]
        builder
            .set_app_name(crate::utils::dirs::APP_ID)
            .set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
        #[cfg(not(target_os = "macos"))]
        builder.set_app_name("Clash Phoenix");
        let launcher = builder.build()?;
        if enabled {
            launcher.enable()?;
        } else {
            launcher.disable()?;
        }
        Ok(())
    })
    .await??;
    Ok(())
}
