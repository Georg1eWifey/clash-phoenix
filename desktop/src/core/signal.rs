//! Linux-only termination signal bridge.
//!
//! The window system delivers session-end and termination events to the app on
//! Windows and macOS, but has no equivalent on Linux: a desktop session may
//! end without any window or run event reaching the process. Linux builds
//! listen for SIGTERM, SIGINT and SIGHUP here and forward them to the app quit
//! flow, so system proxy and TUN cleanup still runs before the process dies.

use phoenix_logging::{Type, logging};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::signal::unix::{SignalKind, signal};

static SHUTDOWN_LATCH: ShutdownLatch = ShutdownLatch::new();

/// Serializes signal-triggered cleanups: a signal arriving while a quit
/// attempt is still in flight is dropped instead of overlapping it.
struct ShutdownLatch {
    is_cleaning_up: AtomicBool,
}

impl ShutdownLatch {
    const fn new() -> Self {
        Self {
            is_cleaning_up: AtomicBool::new(false),
        }
    }

    fn try_begin(&self) -> bool {
        self.is_cleaning_up
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn finish(&self) {
        self.is_cleaning_up.store(false, Ordering::Release);
    }
}

/// Runs the Linux signal loop on a dedicated runtime so it survives the
/// teardown of any app-owned runtime. The handler runs once per accepted
/// signal; the quit flow it invokes owns the exit-or-cancel decision.
pub(crate) fn register<F, Fut>(f: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()>,
{
    // A current-thread runtime only runs its tasks inside `block_on`, so it needs a thread to itself.
    let listener = std::thread::Builder::new()
        .name("clash-phoenix-signal".into())
        .spawn(
            move || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime.block_on(listen(f)),
                Err(e) => logging!(
                    error,
                    Type::SystemSignal,
                    "register shutdown signal failed, create tokio runtime error: {}",
                    e
                ),
            },
        );
    if let Err(e) = listener {
        logging!(
            error,
            Type::SystemSignal,
            "register shutdown signal failed, create thread error: {}",
            e
        );
    }
}

async fn listen<F, Fut>(f: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = ()>,
{
    let mut sigterm = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(e) => {
            logging!(error, Type::SystemSignal, "Failed to register SIGTERM: {}", e);
            return;
        }
    };
    let mut sigint = match signal(SignalKind::interrupt()) {
        Ok(s) => s,
        Err(e) => {
            logging!(error, Type::SystemSignal, "Failed to register SIGINT: {}", e);
            return;
        }
    };
    let mut sighup = match signal(SignalKind::hangup()) {
        Ok(s) => s,
        Err(e) => {
            logging!(error, Type::SystemSignal, "Failed to register SIGHUP: {}", e);
            return;
        }
    };

    loop {
        let signal_name;
        tokio::select! {
            _ = sigterm.recv() => {
                signal_name = "SIGTERM";
            }
            _ = sigint.recv() => {
                signal_name = "SIGINT";
            }
            _ = sighup.recv() => {
                signal_name = "SIGHUP";
            }
            else => {
                break;
            }
        }

        if !SHUTDOWN_LATCH.try_begin() {
            logging!(
                info,
                Type::SystemSignal,
                "Already shutting down, ignoring repeated signal: {}",
                signal_name
            );
            continue;
        }
        logging!(info, Type::SystemSignal, "Caught signal {}", signal_name);

        f().await;
        SHUTDOWN_LATCH.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::ShutdownLatch;

    #[test]
    fn finished_attempt_releases_latch_for_the_next_signal() {
        let latch = ShutdownLatch::new();

        assert!(latch.try_begin());
        assert!(!latch.try_begin());

        latch.finish();

        assert!(latch.try_begin());
    }
}
