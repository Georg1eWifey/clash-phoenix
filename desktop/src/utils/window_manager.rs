use crate::desktop::{self, WindowAction};
use parking_lot::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    VisibleFocused,
    VisibleUnfocused,
    Minimized,
    Hidden,
    NotExist,
}

static STATE: RwLock<WindowState> = RwLock::new(WindowState::NotExist);

pub struct WindowManager;

impl WindowManager {
    pub(crate) fn changed(state: WindowState) {
        *STATE.write() = state;
    }

    pub fn get_main_window_state() -> WindowState {
        *STATE.read()
    }

    pub fn has_main_window() -> bool {
        Self::get_main_window_state() != WindowState::NotExist
    }

    pub async fn show_main_window() -> bool {
        desktop::request_window(WindowAction::Show).await
    }

    pub async fn toggle_main_window() -> bool {
        desktop::request_window(WindowAction::Toggle).await
    }

    pub fn hide_main_window() {
        desktop::window(WindowAction::Hide);
    }

    pub fn destroy_main_window() {
        desktop::window(WindowAction::Destroy);
    }
}
