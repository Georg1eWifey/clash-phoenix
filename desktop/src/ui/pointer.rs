//! Pointer controls people know from a browser: side buttons for the page history and the middle
//! button to scroll.
use super::{Workspace, icon};
use gpui::{
    App, Context, CursorStyle, Deferred, DispatchPhase, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, NavigationDirection, ParentElement as _, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent,
    Styled as _, WeakEntity, Window, canvas, deferred, div, point, px,
};
use gpui_component::{ActiveTheme as _, WindowExt as _};
use std::{cell::Cell, rc::Rc, time::Instant};

/// The middle button pastes the selection on Linux.
const ENABLED: bool = !cfg!(target_os = "linux");
/// The pointer can rest this close to where scrolling started.
const DEAD_ZONE: f32 = 15.;
const MARKER: f32 = 28.;

/// Visited pages, with everything after a new visit forgotten.
pub(super) struct History<T> {
    entries: Vec<T>,
    index: usize,
}

impl<T: Copy + PartialEq> History<T> {
    pub(super) fn new(first: T) -> Self {
        Self {
            entries: vec![first],
            index: 0,
        }
    }

    pub(super) fn visit(&mut self, entry: T) {
        if self.entries.get(self.index) != Some(&entry) {
            self.entries.truncate(self.index + 1);
            self.entries.push(entry);
            self.index += 1;
        }
    }

    pub(super) fn step(&mut self, direction: NavigationDirection) -> Option<T> {
        let index = match direction {
            NavigationDirection::Back => self.index.checked_sub(1)?,
            NavigationDirection::Forward => self.index + 1,
        };
        let entry = *self.entries.get(index)?;
        self.index = index;
        Some(entry)
    }
}

#[derive(Clone, Copy)]
struct Scroll {
    origin: Point<Pixels>,
    pointer: Point<Pixels>,
    /// A click without movement keeps scrolling after the button is released.
    held: bool,
    /// Whether a frame is due. There is none while the pointer rests near the origin.
    running: bool,
    last: Instant,
}

impl Scroll {
    /// Pixels per second. The content moves against the pointer.
    fn velocity(&self) -> Point<f32> {
        let axis = |from: Pixels, to: Pixels| {
            let distance = f32::from(to - from);
            if distance.abs() <= DEAD_ZONE {
                0.
            } else {
                -distance.signum() * 0.008 * distance.abs().powf(2.2)
            }
        };
        point(axis(self.origin.x, self.pointer.x), axis(self.origin.y, self.pointer.y))
    }

    fn is_resting(&self) -> bool {
        self.velocity() == Point::default()
    }
}

#[derive(Clone, Default)]
pub(super) struct Autoscroll(Rc<Cell<Option<Scroll>>>);

impl Autoscroll {
    /// Returns whether it was scrolling.
    pub(super) fn stop(&self) -> bool {
        self.0.take().is_some()
    }

    fn start(&self, origin: Point<Pixels>) {
        self.0.set(Some(Scroll {
            origin,
            pointer: origin,
            held: true,
            running: false,
            last: Instant::now(),
        }));
    }

    fn track(&self, pointer: Point<Pixels>, window: &Window) {
        let Some(mut scroll) = self.0.get() else { return };
        scroll.pointer = pointer;
        let resume = !scroll.running && !scroll.is_resting();
        if resume {
            scroll.running = true;
            scroll.last = Instant::now();
        }
        self.0.set(Some(scroll));
        if resume {
            self.clone().advance(window);
        }
    }

    /// Returns whether the release ended the scroll.
    fn release(&self) -> bool {
        let Some(mut scroll) = self.0.get().filter(|scroll| scroll.held) else {
            return false;
        };
        if scroll.is_resting() {
            scroll.held = false;
            self.0.set(Some(scroll));
            return false;
        }
        self.stop()
    }

    /// Scroll whatever is under the origin, through the same path as the wheel.
    fn advance(self, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let Some(mut scroll) = self.0.get() else { return };
            let velocity = scroll.velocity();
            scroll.running = !scroll.is_resting();
            if !scroll.running {
                self.0.set(Some(scroll));
                return;
            }
            let elapsed = scroll.last.elapsed().as_secs_f32().min(0.05);
            scroll.last = Instant::now();
            self.0.set(Some(scroll));
            // A list that scrolls one way takes the other axis when its own is exactly zero.
            let step = |speed: f32| px(if speed == 0. { f32::EPSILON } else { speed * elapsed });
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: scroll.origin,
                    delta: ScrollDelta::Pixels(point(step(velocity.x), step(velocity.y))),
                    ..ScrollEvent::default()
                }),
                cx,
            );
            self.advance(window);
        });
    }

    /// Listens to the whole window, because an open dialog covers the workspace.
    pub(super) fn listener(&self, cx: &Context<Workspace>) -> impl IntoElement + use<> {
        let scroll = self.clone();
        let view = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if scroll.0.get().is_some() {
                    window.set_window_cursor_style(CursorStyle::ResizeUpDown);
                }
                window.on_mouse_event({
                    let (scroll, view) = (scroll.clone(), view.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            press(&scroll, &view, event, window, cx);
                        }
                    }
                });
                window.on_mouse_event({
                    let (scroll, view) = (scroll.clone(), view.clone());
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        // A release outside the window is not reported after a press on the title bar.
                        if event.pressed_button != Some(MouseButton::Middle) && scroll.release() {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        }
                        scroll.track(event.position, window);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Middle && scroll.release() {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Shows where scrolling started, above any dialog.
    pub(super) fn marker(&self, cx: &App) -> Option<Deferred> {
        let origin = self.0.get()?.origin;
        let theme = cx.theme();
        Some(
            deferred(
                div()
                    .absolute()
                    .left(origin.x - px(MARKER / 2.))
                    .top(origin.y - px(MARKER / 2.))
                    .size(px(MARKER))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .child(icon("chevrons-up-down", 18., theme.foreground)),
            )
            .with_priority(usize::MAX),
        )
    }
}

fn press(scroll: &Autoscroll, view: &WeakEntity<Workspace>, event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if scroll.stop() {
        // This press only ends the scroll.
    } else {
        match event.button {
            MouseButton::Middle if ENABLED && !cx.has_active_drag() => scroll.start(event.position),
            MouseButton::Navigate(direction) if !window.has_active_dialog(cx) => {
                let _ = view.update(cx, |workspace, cx| workspace.travel(direction, window, cx));
                // An open menu closes on this press too.
                return;
            }
            _ => return,
        }
    }
    cx.stop_propagation();
    let _ = view.update(cx, |_, cx| cx.notify());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_steps_back_and_forward_until_a_new_visit() {
        use NavigationDirection::{Back, Forward};
        let mut history = History::new('a');
        assert_eq!(history.step(Back), None);
        history.visit('b');
        history.visit('b');
        history.visit('c');
        assert_eq!(history.step(Forward), None);
        assert_eq!(history.step(Back), Some('b'));
        // Showing the page a step leads to is not a new visit.
        history.visit('b');
        assert_eq!(history.step(Forward), Some('c'));
        assert_eq!(history.step(Back), Some('b'));
        assert_eq!(history.step(Back), Some('a'));
        history.visit('d');
        assert_eq!(history.step(Forward), None);
        assert_eq!(history.step(Back), Some('a'));
    }

    #[test]
    fn scrolling_speeds_up_with_distance_and_rests_near_the_origin() {
        let at = |x: f32, y: f32| Scroll {
            origin: point(px(100.), px(100.)),
            pointer: point(px(100. + x), px(100. + y)),
            held: true,
            running: false,
            last: Instant::now(),
        };
        assert!(at(15., -15.).is_resting());
        let (near, far) = (at(0., 50.).velocity(), at(0., 200.).velocity());
        assert_eq!(near.x, 0.);
        assert!(near.y < 0. && far.y < near.y * 4.);
        assert_eq!(at(0., -50.).velocity().y, -near.y);
    }

    #[test]
    fn a_still_click_keeps_scrolling_and_a_drag_ends_on_release() {
        let scroll = |pointer: f32| {
            let state = Autoscroll::default();
            state.0.set(Some(Scroll {
                origin: Point::default(),
                pointer: point(px(0.), px(pointer)),
                held: true,
                running: false,
                last: Instant::now(),
            }));
            state
        };
        let clicked = scroll(3.);
        assert!(!clicked.release());
        assert!(clicked.stop());
        let dragged = scroll(80.);
        assert!(dragged.release());
        assert!(!dragged.stop());
    }
}
