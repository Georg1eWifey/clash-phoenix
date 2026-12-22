use crate::core::lightweight;

use super::{CmdResult, CommandFailure};

pub async fn entry_lightweight_mode() -> CmdResult {
    if !crate::core::tray::has_main_tray() {
        return Err(CommandFailure::plain("Lightweight mode needs a working system tray"));
    }
    lightweight::entry_lightweight_mode().await;
    Ok(())
}
