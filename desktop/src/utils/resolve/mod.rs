use crate::core::notify::NoticeStatus;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use crate::{
    config::Config,
    core::{
        CoreManager, Timer, handle::Handle, hotkey::Hotkey, logger, manager::CoreFailure, runstate::RUN_STATE, service,
        tray::Tray,
    },
    core::{auto_backup, lightweight::auto_lightweight_boot},
    feat,
    process::AsyncHandler,
    utils::{init, server, window_manager::WindowManager},
};
use phoenix_logging::{Type, logging, logging_error};

#[cfg(target_os = "macos")]
pub mod dns;
mod scheme;

static RESOLVE_DONE: AtomicBool = AtomicBool::new(false);

/// How long lightweight mode waits for a tray icon that is still being created.
const TRAY_WAIT: Duration = Duration::from_secs(5);

pub(crate) fn init_work_dir_and_logger() -> anyhow::Result<()> {
    AsyncHandler::block_on(async {
        init_work_config().await;
        logging!(info, Type::Setup, "Initializing logger");
        logger::init().await?;
        Ok(())
    })
}

pub(crate) fn resolve_setup_sync() {
    AsyncHandler::spawn(|| async {
        AsyncHandler::spawn_blocking(init_scheme);
        AsyncHandler::spawn_blocking(server::embed_server);
    });
}

pub(crate) fn resolve_setup_async() {
    AsyncHandler::spawn(resolve_setup);
}

#[tracing::instrument(skip_all, level = "info")]
async fn resolve_setup() {
    logging!(info, Type::App, "Version: {}", env!("CARGO_PKG_VERSION"));

    // Only prepare the renderer here. Opening the window still waits for migration and launch settings.
    let show_window = Config::verge().await.data_arc().enable_silent_start != Some(true);
    if show_window {
        crate::desktop::prepare_graphics();
    }

    // Migrate before windows or timers can change the loaded config.
    logging_error!(Type::Setup, init::migrate_short_update_intervals().await);

    let config_initialized = init_verge_config_before_window().await;
    logging_error!(Type::Setup, feat::apply_launch_proxy_choice().await);
    crate::core::traffic_history::init().await;
    init_window(show_window).await;
    // Before the service probe, which can back off for a long time on a broken service.
    // A desktop that never answers must not hold up the core, so nothing below waits for it.
    let tray = tokio::spawn(init_tray());
    init_startup_script().await;
    tokio::join!(init_service_manager(), init_resources(), init_dns_file());
    feat::reconcile_startup_tun_availability().await;
    if config_initialized {
        init_verge_config().await;
    }
    Config::verify_config_initialization().await;

    // Live before the core starts, so a service appearing mid-start is not missed.
    #[cfg(target_os = "macos")]
    crate::core::network_watch::start();

    let core_init = AsyncHandler::spawn(|| async {
        init_core_manager().await;
    });

    init_silent_updater();

    let _ = futures::join!(
        core_init,
        after_tray(tray, TRAY_WAIT, init_lightweight_mode),
        init_timer(),
        init_hotkey(),
        init_auto_backup(),
    );

    Handle::refresh_clash();
    resolve_done();
    // The tray ignores most commands until now, and the core only has groups to list since it runs.
    refresh_tray_menu().await;
    feat::network_rules::start().await;
    feat::ad_block::start();
    Handle::refresh_verge();
    #[cfg(not(target_os = "macos"))]
    let link = std::env::args().nth(1);
    #[cfg(not(target_os = "macos"))]
    if let Some(link) = link
        && (link.starts_with("clash:") || link.starts_with("clash-verge:") || link.starts_with("clash-phoenix:"))
    {
        resolve_scheme(&link).await;
    }
}

fn init_scheme() {
    logging_error!(Type::Setup, init::init_scheme());
}

pub(crate) async fn resolve_scheme(param: &str) {
    logging_error!(Type::Setup, scheme::resolve_scheme(param).await);
}

async fn init_resources() {
    logging_error!(Type::Setup, init::init_resources().await);
}

async fn init_dns_file() {
    if let Err(e) = init::init_dns_config().await {
        logging!(warn, Type::Setup, "DNS config initialization failed: {}", e);
    }
}

async fn init_startup_script() {
    logging_error!(Type::Setup, init::startup_script().await);
}

async fn init_timer() {
    logging_error!(Type::Setup, Timer::global().init().await);
}

async fn init_hotkey() {
    let skip_register_hotkeys = !Config::verge().await.latest_arc().enable_global_hotkey.unwrap_or(true);
    logging_error!(Type::Setup, Hotkey::global().init(skip_register_hotkeys).await);
}

async fn init_auto_backup() {
    auto_backup::init().await;
}

fn init_silent_updater() {
    use crate::core::SilentUpdater;

    logging!(debug, Type::Setup, "Initializing silent updater...");

    tokio::spawn(async move {
        SilentUpdater::global().start_background_check().await;
    });

    logging!(info, Type::Setup, "Silent updater initialized");
}

// Upstream has no session-end signal support on Linux; see core/signal.rs.
#[cfg(target_os = "linux")]
pub(crate) fn init_signal() {
    logging!(debug, Type::Setup, "Initializing signal handlers...");
    crate::core::signal::register(feat::quit);
}

async fn init_work_config() {
    logging_error!(Type::Setup, init::init_config().await);
}

/// Whether the app has a tray icon. Without one, the window must not stay hidden.
async fn init_tray() -> bool {
    match Tray::global().init().await {
        Ok(()) => {
            if is_resolve_done() {
                // Created too late for the refresh at the end of startup.
                refresh_tray_menu().await;
            } else {
                Tray::global().request_menu_update();
            }
            true
        }
        Err(err) => {
            logging!(warn, Type::Setup, "System tray is unavailable: {err:#}");
            if !Handle::global().is_exiting() {
                if !WindowManager::has_main_window() {
                    WindowManager::show_main_window().await;
                }
                crate::desktop::notice(format!("System tray is unavailable: {err:#}"), true);
            }
            false
        }
    }
}

/// Passes on what [`init_tray`] returned, or `None` if it did not finish within `limit`.
async fn after_tray<F: Future<Output = ()>>(
    tray: tokio::task::JoinHandle<bool>,
    limit: Duration,
    next: impl FnOnce(Option<bool>) -> F,
) {
    let ready = tokio::time::timeout(limit, tray).await.ok().and_then(Result::ok);
    next(ready).await;
}

/// May start the profile timers, so it runs once the configuration is ready.
async fn init_lightweight_mode(tray_ready: Option<bool>) {
    match tray_ready {
        Some(true) => logging_error!(Type::Setup, auto_lightweight_boot().await),
        // The window was shown when the tray failed.
        Some(false) => {}
        None => {
            logging!(
                warn,
                Type::Setup,
                "System tray is still not ready; continuing without it"
            );
            if !Handle::global().is_exiting() && !WindowManager::has_main_window() {
                // Not awaited: the thread that is stuck on the tray may also own the window.
                AsyncHandler::spawn(|| async {
                    WindowManager::show_main_window().await;
                });
            }
        }
    }
}

async fn init_verge_config() {
    logging_error!(Type::Setup, Config::init_runtime_config().await);
}

async fn init_verge_config_before_window() -> bool {
    let result = Config::init_config_before_window().await;
    let success = result.is_ok();
    logging_error!(Type::Setup, result);
    success
}

async fn init_service_manager() {
    clash_verge_service_ipc::set_config(Some(service::ipc_config())).await;

    RUN_STATE.observe_current_health().await;
}

async fn init_core_manager() -> bool {
    match CoreManager::global().init().await {
        Ok(initialized) => initialized,
        Err(error) => {
            logging!(error, Type::Setup, "core manager initialization failed: {error:#}");
            CoreManager::global().record_startup_error(CoreFailure::StartFailed(format!("{error:#}")));
            Handle::notice(NoticeStatus::CoreStartError, "");
            false
        }
    }
}

async fn refresh_tray_menu() {
    logging_error!(Type::Setup, Tray::global().update_part().await);
}

async fn init_window(show_window: bool) {
    if show_window {
        WindowManager::show_main_window().await;
    }
    server::set_commands_ready();
}

fn resolve_done() {
    RESOLVE_DONE.store(true, Ordering::Release);
}

pub(crate) fn is_resolve_done() -> bool {
    RESOLVE_DONE.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn a_tray_that_never_appears_does_not_hold_up_the_core() {
        let started = tokio::time::Instant::now();
        let core_started = Arc::new(AtomicBool::new(false));
        let core = {
            let core_started = Arc::clone(&core_started);
            async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                core_started.store(true, Ordering::Release);
                started.elapsed()
            }
        };

        let tray = tokio::spawn(std::future::pending());
        let (core_took, ()) = tokio::join!(
            core,
            after_tray(tray, TRAY_WAIT, |ready| {
                assert_eq!(ready, None);
                assert!(core_started.load(Ordering::Acquire));
                std::future::ready(())
            }),
        );
        assert_eq!(core_took, Duration::from_secs(1));
        assert_eq!(started.elapsed(), TRAY_WAIT, "startup still finishes");
    }

    #[tokio::test(start_paused = true)]
    async fn lightweight_mode_learns_whether_a_slow_tray_appeared() {
        for appeared in [true, false] {
            let tray = tokio::spawn(async move {
                tokio::time::sleep(TRAY_WAIT / 2).await;
                appeared
            });
            after_tray(tray, TRAY_WAIT, |ready| {
                assert_eq!(ready, Some(appeared));
                std::future::ready(())
            })
            .await;
        }
    }
}
