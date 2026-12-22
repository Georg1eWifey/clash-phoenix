use crate::cmd::CmdResult;

#[cfg(windows)]
pub fn invoke_uwp_tool() -> CmdResult {
    use crate::cmd::StringifyErr as _;
    crate::core::win_uwp::invoke_uwptools().stringify_err()
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)]
pub const fn invoke_uwp_tool() -> CmdResult {
    Ok(())
}
