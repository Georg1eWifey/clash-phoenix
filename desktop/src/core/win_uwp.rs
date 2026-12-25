#[cfg(target_os = "windows")]
pub fn invoke_uwptools() -> anyhow::Result<()> {
    let resource_dir = crate::utils::dirs::app_resources_dir()?;
    let tool_path = resource_dir.join("enableLoopback.exe");
    anyhow::ensure!(tool_path.exists(), "enableLoopback exe not found");
    super::service::run_maybe_elevated(&tool_path, false)?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
#[allow(clippy::unnecessary_wraps)]
pub const fn invoke_uwptools() -> anyhow::Result<()> {
    Ok(())
}
