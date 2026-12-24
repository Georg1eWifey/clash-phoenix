use super::NoticeStatus;
use crate::singleton;
use phoenix_mihomo::Mihomo;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::notification::{FrontendEvent, NotificationSystem};

#[derive(Debug)]
pub struct Handle {
    is_exiting: AtomicBool,
}

impl Default for Handle {
    fn default() -> Self {
        Self {
            is_exiting: AtomicBool::new(false),
        }
    }
}

singleton!(Handle, HANDLE);

impl Handle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mihomo() -> &'static Mihomo {
        static CLIENT: std::sync::LazyLock<Mihomo> =
            std::sync::LazyLock::new(|| Mihomo::new(crate::config::IClashTemp::guard_external_controller_ipc()));
        &CLIENT
    }

    pub fn refresh_clash() {
        super::announce(super::Refresh::Clash);
    }

    pub fn refresh_verge() {
        super::announce(super::Refresh::Verge);
    }

    /// Push a Run State snapshot to the frontend.
    ///
    /// Sent on every transition, so the frontend does not have to poll to notice that the Core
    /// stopped or that the Service came back.
    pub fn notify_run_state(state: &crate::core::runstate::RunStateView) {
        Self::send_event(FrontendEvent::RunStateChanged { state: state.clone() });
    }

    pub fn notify_profile_changed(profile_id: &str) {
        Self::send_event(FrontendEvent::ProfileChanged {
            current_profile_id: profile_id.to_owned(),
        });
    }

    pub fn notify_timer_updated(profile_index: &str) {
        Self::send_event(FrontendEvent::TimerUpdated {
            profile_index: profile_index.to_owned(),
        });
    }

    pub fn notify_profile_update_started(uid: &str) {
        Self::send_event(FrontendEvent::ProfileUpdateStarted { uid: uid.to_owned() });
    }

    pub fn notify_profile_update_completed(uid: &str) {
        Self::send_event(FrontendEvent::ProfileUpdateCompleted { uid: uid.to_owned() });
    }

    pub fn notice(status: NoticeStatus, message: impl Into<Arc<str>>) {
        Self::send_event(FrontendEvent::NoticeMessage {
            status,
            message: message.into(),
        });
    }

    pub fn set_is_exiting(&self) {
        self.is_exiting.store(true, Ordering::Release);
        crate::feat::network_rules::settings_changed();
    }

    pub fn clear_is_exiting(&self) {
        self.is_exiting.store(false, Ordering::Release);
    }

    pub fn is_exiting(&self) -> bool {
        self.is_exiting.load(Ordering::Acquire)
    }

    pub(super) fn send_event(event: FrontendEvent) {
        let handle = Self::global();
        if handle.is_exiting() {
            return;
        }

        NotificationSystem::send_event(event);
    }
}
