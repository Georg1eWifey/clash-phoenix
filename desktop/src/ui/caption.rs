//! Window buttons and drag areas in place of the Windows title bar.
//!
//! Windows is told what each area is, so snap layouts, double-click to maximize, the system menu
//! and closing to the tray all stay native. Other systems keep their own title bar.

/// Space the page header leaves for the window buttons.
pub(super) const WIDTH: f32 = if cfg!(windows) { BUTTON * 3. + EDGE } else { 0. };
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
    use super::{kit, locale::tr, motion};
    use gpui::{
        InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
        WindowControlArea as Area, deferred, div, prelude::FluentBuilder as _, px,
    };
    use gpui_component::{ActiveTheme as _, IconName, IconNamed as _, WindowExt as _};

    let dialog = window.has_active_dialog(cx);
    let resize = if window.is_maximized() {
        IconName::WindowRestore
    } else {
        IconName::WindowMaximize
    };
    let theme = cx.theme();
    let (color, tint) = (theme.foreground, theme.foreground.opacity(0.12));
    let button = |area, icon: IconName, label: String, tint, over| {
        div()
            .id(icon.clone().path())
            .window_control_area(area)
            .occlude()
            .role(gpui::Role::Button)
            .aria_label(label)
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
                        Area::Min,
                        IconName::WindowMinimize,
                        tr("shared.window.minimize", "Minimize"),
                        tint,
                        color,
                    ))
                    .child(button(
                        Area::Max,
                        resize,
                        tr("shared.window.maximize", "Maximize"),
                        tint,
                        color,
                    ))
                    .child(button(
                        Area::Close,
                        IconName::WindowClose,
                        tr("shared.actions.close", "Close"),
                        theme.danger,
                        theme.button_danger_foreground,
                    )),
            ),
    )
    .with_priority(usize::MAX)
}
