//! Ease discrete wheel notches while preserving native high-resolution input.
use gpui::{App, Context, Pixels, ScrollDelta, ScrollEvent, ScrollHandle, WeakEntity, Window, px};
use std::{cell::Cell, rc::Rc, time::Instant};

#[derive(Clone, Copy)]
struct Slide {
    from: Pixels,
    last: Pixels,
    to: Pixels,
    start: Instant,
}

#[derive(Clone, Default)]
pub(super) struct Wheel(Rc<Cell<Option<Slide>>>);

impl Wheel {
    pub(super) fn listener<V: 'static>(
        &self,
        handle: &ScrollHandle,
        cx: &Context<V>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + use<V> {
        self.listener_for(handle, cx.weak_entity())
    }

    pub(super) fn listener_for<V: 'static>(
        &self,
        handle: &ScrollHandle,
        view: WeakEntity<V>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + use<V> {
        let wheel = self.clone();
        let handle = handle.clone();
        move |event, window, cx| {
            let ScrollDelta::Lines(lines) = event.delta else {
                wheel.0.set(None);
                return;
            };
            if cx.reduce_motion() || lines.x != 0. || lines.y == 0. || lines.y.fract() != 0. {
                wheel.0.set(None);
                return;
            }
            // GPUI's built-in scroll handler runs first in the bubble phase.
            // Retain its destination, including the OS wheel line count.
            let offset = handle.offset();
            let lower = -handle.max_offset().y;
            let delta = lines.y * 24.;
            let mut from = (offset.y - px(delta)).clamp(lower, px(0.));
            let running = wheel.0.get();
            let remaining = running
                .filter(|step| (step.last - from).abs() < px(1.))
                .map_or(px(0.), |step| step.to - step.last);
            let to = (offset.y + remaining).clamp(lower, px(0.));
            if (to - from).abs() < px(1.) {
                wheel.0.set(None);
                handle.set_offset(gpui::point(offset.x, to));
                return;
            }
            // Deliver part of the new step now. Bound the tail during fast spins.
            from = to - ((to - from) * 0.8).clamp(px(-144.), px(144.));
            handle.set_offset(gpui::point(offset.x, from));
            wheel.0.set(Some(Slide {
                from,
                last: from,
                to,
                start: Instant::now(),
            }));
            if running.is_none() {
                wheel.clone().advance(handle.clone(), view.clone(), window);
            }
        }
    }

    fn advance<V: 'static>(self, handle: ScrollHandle, view: WeakEntity<V>, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let Some(mut step) = self.0.take() else { return };
            let offset = handle.offset();
            // A scrollbar drag, keyboard navigation, filtering or a list reset wins.
            if offset.y != step.last || view.upgrade().is_none() || !window.is_visible() {
                return;
            }
            let t = (step.start.elapsed().as_secs_f32() / 0.092).min(1.);
            let position = step.to + (step.from - step.to) * (1. - t).powi(3);
            let done = cx.reduce_motion() || (position - step.to).abs() < px(0.35);
            step.last = if done { step.to } else { position };
            handle.set_offset(gpui::point(offset.x, step.last));
            cx.notify(view.entity_id());
            if !done {
                self.0.set(Some(step));
                self.advance(handle, view, window);
            }
        });
    }
}
