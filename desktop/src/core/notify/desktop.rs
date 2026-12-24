use phoenix_logging::{Type, logging};
use std::borrow::Cow;

use crate::utils::window_manager::WindowState;
use phoenix_i18n;

pub enum NotificationEvent<'a> {
    NetworkPaused(&'a str),
    NetworkResumed(&'a str),
    NetworkProfile {
        network: &'a str,
        profile: &'a str,
    },
    DashboardToggled,
    ClashModeChanged {
        mode: &'a str,
    },
    SystemProxyToggled(bool),
    /// A proxy change failed while no window could report it.
    SystemProxyFailed,
    /// The system proxy guard stopped.
    SystemProxyGuardStopped,
    TunModeToggled(bool),
    LightweightModeEntered,
    ProfilesReactivated,
    ProfilesUpdated {
        updated: usize,
        failed: usize,
    },
    LatencyTested {
        reachable: usize,
        tested: usize,
    },
    LatencyTestFailed,
    AppQuit,
}

/// Whether no app window can currently show the failure.
pub const fn needs_system_notification(state: WindowState) -> bool {
    match state {
        WindowState::Hidden | WindowState::Minimized | WindowState::NotExist => true,
        WindowState::VisibleFocused | WindowState::VisibleUnfocused => false,
    }
}

fn notify(tag: &'static str, title: Cow<'_, str>, body: Cow<'_, str>) {
    if let Err(error) = crate::desktop::system_notification(tag, title.into_owned(), body.into_owned()) {
        logging!(warn, Type::System, "Could not queue system notification: {error}");
    }
}

pub async fn notify_event<'a>(event: NotificationEvent<'a>) {
    match event {
        NotificationEvent::NetworkPaused(network) => {
            notify(
                "network-pause",
                network.into(),
                phoenix_i18n::t!("notifications.networkRules.paused"),
            );
        }
        NotificationEvent::NetworkResumed(network) => {
            notify(
                "network-resume",
                network.into(),
                phoenix_i18n::t!("notifications.networkRules.resumed"),
            );
        }
        NotificationEvent::NetworkProfile { network, profile } => {
            notify(
                "network-profile",
                network.into(),
                phoenix_i18n::t!("notifications.networkRules.switched", profile = profile),
            );
        }
        NotificationEvent::DashboardToggled => {
            let title = phoenix_i18n::t!("notifications.dashboardToggled.title");
            let body = phoenix_i18n::t!("notifications.dashboardToggled.body");
            notify("dashboard", title, body);
        }
        NotificationEvent::ClashModeChanged { mode } => {
            let title = phoenix_i18n::t!("notifications.clashModeChanged.title");
            let body = phoenix_i18n::t!("notifications.clashModeChanged.body");
            let body = if body.contains("{mode}") {
                body.replace("{mode}", mode).into()
            } else {
                body
            };
            notify("mode", title, body);
        }
        NotificationEvent::SystemProxyToggled(enabled) => {
            let title = phoenix_i18n::t!("notifications.systemProxyToggled.title");
            let key = if enabled {
                "notifications.systemProxyToggled.on"
            } else {
                "notifications.systemProxyToggled.off"
            };

            let body = phoenix_i18n::t!(key);
            notify("system-proxy", title, body);
        }
        NotificationEvent::SystemProxyFailed => {
            let title = phoenix_i18n::t!("notifications.systemProxyFailed.title");
            let body = phoenix_i18n::t!("notifications.systemProxyFailed.body");
            notify("proxy-failed", title, body);
        }
        NotificationEvent::SystemProxyGuardStopped => {
            let title = phoenix_i18n::t!("notifications.systemProxyGuardStopped.title");
            let body = phoenix_i18n::t!("notifications.systemProxyGuardStopped.body");
            notify("proxy-guard", title, body);
        }
        NotificationEvent::TunModeToggled(enabled) => {
            let title = phoenix_i18n::t!("notifications.tunModeToggled.title");
            let key = if enabled {
                "notifications.tunModeToggled.on"
            } else {
                "notifications.tunModeToggled.off"
            };
            let body = phoenix_i18n::t!(key);
            notify("tun", title, body);
        }
        NotificationEvent::LightweightModeEntered => {
            let title = phoenix_i18n::t!("notifications.lightweightModeEntered.title");
            let body = phoenix_i18n::t!("notifications.lightweightModeEntered.body");
            notify("lightweight", title, body);
        }
        NotificationEvent::ProfilesReactivated => {
            let title = phoenix_i18n::t!("notifications.profilesReactivated.title");
            let body = phoenix_i18n::t!("notifications.profilesReactivated.body");
            notify("profiles", title, body);
        }
        NotificationEvent::ProfilesUpdated { updated, failed } => {
            let title = phoenix_i18n::t!("notifications.profilesUpdated.title");
            let key = if failed == 0 {
                "notifications.profilesUpdated.body"
            } else {
                "notifications.profilesUpdated.partial"
            };
            let body = phoenix_i18n::t!(key)
                .replace("{updated}", &updated.to_string())
                .replace("{failed}", &failed.to_string());
            notify("profiles", title, body.into());
        }
        NotificationEvent::LatencyTested { reachable, tested } => {
            let title = phoenix_i18n::t!("notifications.latencyTested.title");
            let body = phoenix_i18n::t!("notifications.latencyTested.body")
                .replace("{reachable}", &reachable.to_string())
                .replace("{tested}", &tested.to_string());
            notify("latency", title, body.into());
        }
        NotificationEvent::LatencyTestFailed => {
            let title = phoenix_i18n::t!("notifications.latencyTested.title");
            let body = phoenix_i18n::t!("notifications.latencyTested.failed");
            notify("latency", title, body);
        }
        NotificationEvent::AppQuit => {
            let title = phoenix_i18n::t!("notifications.appQuit.title");
            let body = phoenix_i18n::t!("notifications.appQuit.body");
            notify("app-quit", title, body);
        }
    }
}
