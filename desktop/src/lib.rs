#![allow(non_snake_case)]
#![deny(clippy::expect_used, clippy::unwrap_used)]
#![recursion_limit = "512"]
// The app crate uses `pub` as its intra-crate visibility convention while the
// library target exports a small surface; thinning these items is a separate
// mechanical pass.
#![allow(unreachable_pub)]

mod cmd;
pub mod config;
mod constants;
mod core;
mod enhance;
mod feat;
mod process;
pub mod utils;

mod desktop;
mod ui;

use anyhow::Result;
use clash_verge_logging::{Type, logging};
use process::AsyncHandler;
use utils::{resolve, server};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupAction {
    Continue,
    ExitSuccess,
    ExitFailure,
}

fn handle_singleton_startup(
    result: Result<server::SingletonDisposition>,
    report_error: impl FnOnce(&anyhow::Error),
) -> StartupAction {
    match result {
        Ok(server::SingletonDisposition::Primary) => StartupAction::Continue,
        Ok(server::SingletonDisposition::Secondary) => StartupAction::ExitSuccess,
        Err(error) => {
            report_error(&error);
            StartupAction::ExitFailure
        }
    }
}

pub fn run(runtime: tokio::runtime::Handle) -> std::process::ExitCode {
    #[cfg(feature = "ui-test")]
    desktop::milestone("run");
    AsyncHandler::init(runtime.clone());
    let _entered = runtime.enter();
    clash_verge_sysinfo::init(env!("CARGO_PKG_VERSION"));
    if desktop::is_preview() {
        if std::env::var_os("CVR_UI_TEST_CORE_PIPE").is_some() {
            core::runstate::RUN_STATE.core_started(core::manager::RunningMode::Sidecar);
        }
        return desktop::run();
    }
    #[cfg(all(target_os = "macos", not(debug_assertions), not(test)))]
    if utils::macos_launch_guard::enforce_before_initialization() == utils::macos_launch_guard::LaunchDisposition::Exit
    {
        return std::process::ExitCode::SUCCESS;
    }

    // Runs before the singleton check, which is the first thing to open a file in that directory.
    #[cfg(windows)]
    if let Err(error) =
        utils::dirs::preinit_app_data_dir().and_then(|root| core::owner_identity::repair_app_data_root_owner(&root))
    {
        // The logger is installed later in setup(), so this would otherwise be lost.
        eprintln!("[clash-phoenix] 应用数据目录所有权修复失败: {error:#}");
        logging!(error, Type::Setup, "应用数据目录所有权修复失败: {error:#}");
    }

    match handle_singleton_startup(
        AsyncHandler::block_on(server::check_singleton()),
        utils::startup::report_error,
    ) {
        StartupAction::Continue => {}
        StartupAction::ExitSuccess => return std::process::ExitCode::SUCCESS,
        StartupAction::ExitFailure => return std::process::ExitCode::FAILURE,
    }
    if let Err(error) = resolve::init_work_dir_and_logger() {
        utils::startup::report_error(&error);
        return std::process::ExitCode::FAILURE;
    }
    desktop::run()
}

#[cfg(test)]
mod startup_tests {
    use super::{StartupAction, handle_singleton_startup};
    use crate::utils::server::SingletonDisposition;
    use std::cell::Cell;

    #[test]
    fn secondary_instance_exits_quietly_and_successfully() {
        let reported = Cell::new(false);
        let action = handle_singleton_startup(Ok(SingletonDisposition::Secondary), |_| reported.set(true));

        assert_eq!(action, StartupAction::ExitSuccess);
        assert!(!reported.get());
    }

    #[test]
    fn fatal_singleton_error_is_reported_and_fails_startup() {
        let reported = Cell::new(false);
        let action = handle_singleton_startup(Err(anyhow::anyhow!("listener failed")), |_| reported.set(true));

        assert_eq!(action, StartupAction::ExitFailure);
        assert!(reported.get());
    }
}
