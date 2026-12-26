//! Window buttons and drag areas in place of the Windows title bar.
//!
//! Windows is told what each area is, so dragging to snap, double-click to maximize, the system menu
//! and closing to the tray all stay native. The maximize button is the exception: naming it to
//! Windows opens the snap layouts flyout over the page. Other systems keep their own title bar.

/// Space the page header leaves for the window buttons.
pub(super) const WIDTH: f32 = if cfg!(windows) { BUTTON * 3. + EDGE } else { 0. };
/// Space above a dialog that would otherwise reach under the window buttons, which stay on top.
pub(super) const CLEARANCE: f32 = if cfg!(windows) { 56. } else { 0. };
const BUTTON: f32 = 38.;
const EDGE: f32 = 8.;

/// Marks an area without controls of its own as part of the title bar.
#[cfg(windows)]
pub(super) fn drag<E: gpui::InteractiveElement>(area: E) -> E {
    area.window_control_area(gpui::WindowControlArea::Drag)
}

#[cfg(not(windows))]
pub(super) const fn drag<E: gpui::InteractiveElement>(area: E) -> E {
    area
}

#[cfg(windows)]
pub(super) fn controls(window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement + use<> {
    use super::{kit, locale::t, motion};
    use crate::utils::window_manager::WindowManager;
    use gpui::{
        InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
        WindowControlArea as Area, deferred, div, prelude::FluentBuilder as _, px,
    };
    use gpui_component::{ActiveTheme as _, IconName, IconNamed as _, WindowExt as _};

    let dialog = window.has_active_dialog(cx);
    let (resize, resize_label) = if window.is_maximized() {
        (IconName::WindowRestore, t!("shared.window.restore"))
    } else {
        (IconName::WindowMaximize, t!("shared.window.maximize"))
    };
    let theme = cx.theme();
    let (color, tint) = (theme.foreground, theme.foreground.opacity(0.12));
    // Windows handles the mouse where it knows the area. Assistive technology has no pointer, so it
    // needs an action here.
    let button = |area, icon: IconName, label: gpui::SharedString, tint, over, press: fn(&gpui::Window)| {
        div()
            .id(icon.clone().path())
            .map(|button| match area {
                Some(area) => button.window_control_area(area),
                None => button.on_click(move |_, window, _| press(window)),
            })
            .occlude()
            .role(gpui::Role::Button)
            .aria_label(label)
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, _| press(window))
            .size(px(BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .child(motion::icon(icon.path(), 14., 34., 9., color).tint(tint).over(over))
    };
    // Dialogs cover the page, but the window can still be moved, minimized and closed.
    deferred(
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .when(dialog, |layer| {
                layer.child(drag(
                    div().absolute().top_0().left_0().right(px(WIDTH)).h(px(34.)).occlude(),
                ))
            })
            .child(
                kit::row()
                    .absolute()
                    .top(px(15.))
                    .right(px(EDGE))
                    .gap_0()
                    .child(button(
                        Some(Area::Min),
                        IconName::WindowMinimize,
                        t!("shared.window.minimize"),
                        tint,
                        color,
                        gpui::Window::minimize_window,
                    ))
                    .child(button(
                        None,
                        resize,
                        resize_label,
                        tint,
                        color,
                        crate::desktop::toggle_maximized,
                    ))
                    .child(button(
                        Some(Area::Close),
                        IconName::WindowClose,
                        t!("shared.actions.close"),
                        theme.danger,
                        theme.button_danger_foreground,
                        |_| WindowManager::hide_main_window(),
                    )),
            ),
    )
    .with_priority(usize::MAX)
}
