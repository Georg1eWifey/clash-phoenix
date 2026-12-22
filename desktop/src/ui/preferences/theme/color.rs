//! Saturation and brightness square with a hue strip below it.
//!
//! The component library's picker also edits alpha, which schemes do not store, and its labels
//! only cover some of the languages the app ships.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AppContext as _, Bounds, Context, Div, EmptyView, Hsla, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Role, Stateful, StatefulInteractiveElement as _,
    Styled as _, canvas, div, hsla, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative, rgb,
};

use super::{
    super::{Preferences, interaction::focus_ring},
    scheme::Hsv,
};
use crate::ui::kit;

const HANDLE: f32 = 16.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Square,
    Hue,
}

/// The part a drag started on, so the other one ignores it.
struct Dragged(Part);

impl Part {
    fn pick(self, mut color: Hsv, at: Point<Pixels>, bounds: Bounds<Pixels>) -> Hsv {
        let x = ((at.x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        let y = ((at.y - bounds.top()) / bounds.size.height).clamp(0., 1.);
        match self {
            Self::Square => {
                color.saturation = x;
                color.value = 1. - y;
            }
            Self::Hue => color.hue = x * 360.,
        }
        color
    }

    fn nudge(self, mut color: Hsv, key: &str, coarse: bool) -> Option<Hsv> {
        let step = if coarse { 10. } else { 1. };
        let (x, y) = match key {
            "left" => (-step, 0.),
            "right" => (step, 0.),
            "up" => (0., step),
            "down" => (0., -step),
            _ => return None,
        };
        match self {
            Self::Square => {
                color.saturation = (color.saturation + x / 100.).clamp(0., 1.);
                color.value = (color.value + y / 100.).clamp(0., 1.);
            }
            Self::Hue => color.hue = (color.hue + x + y).clamp(0., 360.),
        }
        Some(color)
    }
}

impl Preferences {
    pub(super) fn color_control(&self, color: Hsv, enabled: bool, cx: &Context<Self>) -> Div {
        let pure: Hsla = hsla(color.hue / 360., 1., 0.5, 1.);
        let layer = || div().absolute().inset_0().rounded(px(6.));
        let square = self
            .track(Part::Square, color, enabled, cx)
            .h(px(128.))
            .rounded(px(6.))
            .bg(pure)
            .child(layer().bg(linear_gradient(
                90.,
                linear_color_stop(hsla(0., 0., 1., 1.), 0.),
                linear_color_stop(hsla(0., 0., 1., 0.), 1.),
            )))
            .child(layer().bg(linear_gradient(
                180.,
                linear_color_stop(hsla(0., 0., 0., 0.), 0.),
                linear_color_stop(hsla(0., 0., 0., 1.), 1.),
            )))
            .child(handle(color.to_rgb(), color.saturation, 1. - color.value));
        let hue = self
            .track(Part::Hue, color, enabled, cx)
            .h(px(HANDLE))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .rounded(px(HANDLE / 2.))
                    .children((0..6).map(|sixth| {
                        let stop = |at: u8| hsla(f32::from(at) / 6., 1., 0.5, 1.);
                        div()
                            .flex_1()
                            .h_full()
                            .when(sixth == 0, |d| d.rounded_l(px(HANDLE / 2.)))
                            .when(sixth == 5, |d| d.rounded_r(px(HANDLE / 2.)))
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(stop(sixth), 0.),
                                linear_color_stop(stop(sixth + 1), 1.),
                            ))
                    })),
            )
            .child(handle(
                Hsv {
                    saturation: 1.,
                    value: 1.,
                    ..color
                }
                .to_rgb(),
                color.hue / 360.,
                0.5,
            ));
        kit::column()
            .gap(px(12.))
            .when(!enabled, |d| d.opacity(0.5))
            .child(square)
            .child(hue)
    }

    fn track(&self, part: Part, color: Hsv, enabled: bool, cx: &Context<Self>) -> Stateful<Div> {
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let measured = Rc::clone(&bounds);
        let (id, label, value) = match part {
            Part::Square => (
                "scheme-square",
                kit::tr(
                    "settings.components.verge.theme.fields.saturation",
                    "Saturation and brightness",
                ),
                format!("{:.0}% {:.0}%", color.saturation * 100., color.value * 100.),
            ),
            Part::Hue => (
                "scheme-hue",
                kit::tr("settings.components.verge.theme.fields.hue", "Hue"),
                format!("{:.0}°", color.hue),
            ),
        };
        let track = div()
            .id(id)
            .relative()
            .w_full()
            .role(Role::Slider)
            .aria_label(label)
            .aria_value(value)
            .child(
                canvas(move |area, _, _| measured.set(area), |_, (), _, _| {})
                    .absolute()
                    .inset_0()
                    .into_any_element(),
            );
        if !enabled {
            return track;
        }
        let track = track
            .cursor_crosshair()
            .focusable()
            .tab_stop(true)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.edit_color(|color| Some(part.pick(color, event.position, bounds.get())), window, cx);
                }),
            )
            .on_drag(Dragged(part), |_, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| EmptyView)
            })
            .on_drag_move(
                cx.listener(move |this, event: &gpui::DragMoveEvent<Dragged>, window, cx| {
                    if event.drag(cx).0 == part {
                        let (at, area) = (event.event.position, event.bounds);
                        this.edit_color(|color| Some(part.pick(color, at, area)), window, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if this.edit_color(|color| part.nudge(color, &key.key, key.modifiers.shift), window, cx) {
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }));
        focus_ring(track, cx)
    }
}

/// A ring that stays visible on every colour, centred on a fraction of its track.
fn handle(color: u32, x: f32, y: f32) -> Div {
    div()
        .absolute()
        .left(relative(x.clamp(0., 1.)))
        .top(relative(y.clamp(0., 1.)))
        .ml(px(-HANDLE / 2.))
        .mt(px(-HANDLE / 2.))
        .size(px(HANDLE))
        .rounded_full()
        .border_1()
        .border_color(gpui::black().opacity(0.6))
        .bg(gpui::white())
        .p(px(2.))
        .child(div().size_full().rounded_full().bg(rgb(color)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn pointer_and_keys_stay_inside_the_control() {
        let color = Hsv {
            hue: 200.,
            saturation: 0.5,
            value: 0.5,
        };
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(200.), px(100.)));
        let picked = Part::Square.pick(color, point(px(150.), px(75.)), bounds);
        assert_eq!((picked.hue, picked.saturation, picked.value), (200., 0.25, 0.75));
        // A drag keeps reporting positions after it leaves the square.
        let outside = Part::Square.pick(color, point(px(900.), px(0.)), bounds);
        assert_eq!((outside.saturation, outside.value), (1., 1.));
        assert_eq!(Part::Hue.pick(color, point(px(0.), px(0.)), bounds).hue, 0.);

        assert_eq!(Part::Hue.nudge(color, "right", true).map(|c| c.hue), Some(210.));
        let top = Part::Square
            .nudge(picked, "up", true)
            .and_then(|c| Part::Square.nudge(c, "up", true));
        assert_eq!(
            top.and_then(|c| Part::Square.nudge(c, "up", true)).map(|c| c.value),
            Some(1.)
        );
        assert_eq!(Part::Square.nudge(color, "tab", false), None);
    }
}
