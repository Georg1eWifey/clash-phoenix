//! Hover, press and selection motion for custom controls.
//!
//! Each element paints from springs kept in its own element state. It asks for another frame only
//! while a spring moves, so a settled interface costs one state read and never redraws by itself.
use gpui::{
    AbsoluteLength, App, BorderStyle, Bounds, DispatchPhase, Edges, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Position, Rgba, SharedString, SpringConfig, SpringState, Style, TransformationMatrix, Window, point, px,
    quad, size,
};
use gpui_component::ActiveTheme as _;
use phoenix_logging::{Type, logging};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

/// Follows the pointer: settles in about 150 ms without overshoot.
const QUICK: SpringConfig = SpringConfig::new(1100., 66., 1.);
/// Moves a selection or a switch: about 250 ms with a trace of overshoot.
const GLIDE: SpringConfig = SpringConfig::new(560., 40., 1.);
/// A setting being saved for a moment should not flicker, so availability changes slowly.
const SLOW: SpringConfig = SpringConfig::new(120., 22., 1.);

#[derive(Clone, Copy)]
struct Spring(SpringState);

impl Spring {
    const fn at(position: f32) -> Self {
        Self(SpringState { position, velocity: 0. })
    }

    /// Advances toward `target` and reports whether it is still moving.
    fn advance(&mut self, target: f32, config: SpringConfig, step: f32, epsilon: f32) -> bool {
        self.0 = config.step(self.0, target, step);
        let moving = (self.0.position - target).abs() > epsilon || self.0.velocity.abs() > epsilon * 12.;
        if !moving {
            *self = Self::at(target);
        }
        moving
    }

    const fn value(self) -> f32 {
        self.0.position
    }
}

/// Time since the previous animated frame. A spring that rested must not jump by the time it slept.
#[derive(Clone, Copy, Default)]
struct Clock(Option<Instant>);

impl Clock {
    /// Seconds to advance, or `None` when motion is reduced and values should apply at once.
    fn step(self, now: Instant, cx: &App) -> Option<f32> {
        (!cx.reduce_motion()).then(|| self.0.map_or(0., |last| (now - last).as_secs_f32().min(0.05)))
    }

    fn settle(&mut self, now: Instant, moving: bool, window: &Window) {
        self.0 = moving.then_some(now);
        if moving {
            window.request_animation_frame();
        }
    }
}

fn mix(from: Hsla, to: Hsla, amount: f32) -> Hsla {
    let (from, to, t) = (from.to_rgb(), to.to_rgb(), amount.clamp(0., 1.));
    let part = |a: f32, b: f32| (b - a).mul_add(t, a);
    Rgba {
        r: part(from.r, to.r),
        g: part(from.g, to.g),
        b: part(from.b, to.b),
        a: part(from.a, to.a),
    }
    .into()
}

/// Fills the parent without taking part in its layout.
fn cover() -> Style {
    Style {
        position: Position::Absolute,
        inset: Edges::all(AbsoluteLength::Pixels(px(0.)).into()),
        ..Style::default()
    }
}

struct Feel {
    hover: Spring,
    press: Spring,
    pressed: Rc<Cell<bool>>,
    clock: Clock,
}

/// Tracks the pointer over `hitbox` and returns how far the hover and press have progressed.
fn feel(id: &GlobalElementId, hitbox: &Hitbox, enabled: bool, window: &mut Window, cx: &App) -> (f32, f32) {
    // Leaving the window sends no move, so its own hover state ends the highlight.
    let over = enabled && window.is_window_hovered() && hitbox.is_hovered(window);
    let now = Instant::now();
    let (values, pressed) = window.with_element_state::<Feel, _>(id, |state, window| {
        let mut feel = state.unwrap_or_else(|| Feel {
            hover: Spring::at(0.),
            press: Spring::at(0.),
            pressed: Rc::default(),
            clock: Clock::default(),
        });
        let hover = f32::from(u8::from(over));
        let press = f32::from(u8::from(over && feel.pressed.get()));
        if let Some(step) = feel.clock.step(now, cx) {
            let hovering = feel.hover.advance(hover, QUICK, step, 0.004);
            let pressing = feel.press.advance(press, QUICK, step, 0.004);
            feel.clock.settle(now, hovering || pressing, window);
        } else {
            feel.hover = Spring::at(hover);
            feel.press = Spring::at(press);
        }
        (
            ((feel.hover.value(), feel.press.value()), Rc::clone(&feel.pressed)),
            feel,
        )
    });
    if !enabled {
        return values;
    }

    let view = window.current_view();
    let target = hitbox.clone();
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && target.is_hovered(window) != over {
            cx.notify(view);
        }
    });
    let (target, down) = (hitbox.clone(), Rc::clone(&pressed));
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left && target.is_hovered(window) {
            down.set(true);
            cx.notify(view);
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && pressed.replace(false) {
            cx.notify(view);
        }
    });
    values
}

/// A highlight that fades in while growing to fill its parent, and deepens under a press.
/// Add it as the first child of a `relative` container, below the content.
pub(super) struct Wash {
    id: ElementId,
    color: Hsla,
    radius: Pixels,
    enabled: bool,
}

/// `color` is the resting hover tint at full strength.
pub(super) fn wash(color: Hsla, radius: f32) -> Wash {
    Wash {
        id: "wash".into(),
        color,
        radius: px(radius),
        enabled: true,
    }
}

impl Wash {
    pub(super) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

fn paint_wash(bounds: Bounds<Pixels>, radius: Pixels, color: Hsla, (hover, press): (f32, f32), window: &mut Window) {
    if hover <= 0.002 {
        return;
    }
    let shortest = bounds.size.width.min(bounds.size.height);
    let inset = (shortest * 0.16).min(px(7.)) * (1. - hover).max(0.) + px(1.) * press;
    window.paint_quad(quad(
        bounds.inset(inset),
        (radius - inset * 0.5).max(px(0.)),
        color.opacity((0.5f32.mul_add(press, 1.) * hover).min(1.8)),
        px(0.),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
}

impl Element for Wash {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(cover(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let values = feel(id, hitbox, self.enabled, window, cx);
        paint_wash(bounds, self.radius, self.color, values, window);
    }
}

/// An icon that swells under the pointer and dips when pressed, over its own [`Wash`].
pub(super) struct LiveIcon {
    path: SharedString,
    size: Pixels,
    color: Hsla,
    over: Hsla,
    tint: Hsla,
    outset: Pixels,
    radius: Pixels,
}

/// `target` is the size of the button around the icon, which the highlight fills.
pub(super) fn icon(path: impl Into<SharedString>, size: f32, target: f32, radius: f32, color: Hsla) -> LiveIcon {
    LiveIcon {
        path: path.into(),
        size: px(size),
        color,
        over: color,
        tint: color.opacity(0.16),
        outset: px((target - size) / 2.),
        radius: px(radius),
    }
}

impl LiveIcon {
    #[cfg(windows)]
    pub(super) const fn tint(mut self, tint: Hsla) -> Self {
        self.tint = tint;
        self
    }

    /// The icon's own color once the highlight is behind it.
    #[cfg(windows)]
    pub(super) const fn over(mut self, over: Hsla) -> Self {
        self.over = over;
        self
    }
}

impl Element for LiveIcon {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("icon".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(self.size.into(), self.size.into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds.dilate(self.outset), HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        // A disabled button fades the text color its children inherit.
        let enabled = window.text_style().color.a > 0.6;
        let (hover, press) = feel(id, hitbox, enabled, window, cx);
        paint_wash(hitbox.bounds, self.radius, self.tint, (hover, press), window);
        let color = mix(self.color, self.over, hover).opacity(if enabled { 1. } else { 0.4 });
        let scale = 0.12f32.mul_add(hover, 1.) - 0.16 * press;
        let center = bounds.center().scale(window.scale_factor());
        let transformation = TransformationMatrix::unit()
            .translate(center)
            .scale(size(scale, scale))
            .translate(point(-center.x, -center.y));
        if let Err(error) = window.paint_svg(bounds, self.path.clone(), None, transformation, color, cx) {
            logging!(debug, Type::Window, "Could not paint {}: {error}", self.path);
        }
    }
}

/// Where the choices of a group were laid out. Fill it from `on_children_prepainted`.
pub(super) type Slots = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// The filled shape behind the selected choice, which travels when the selection changes.
/// It must be the first child of the group, so choice `n` is child `n + 1`.
pub(super) struct Slide {
    id: &'static str,
    slots: Slots,
    index: usize,
    color: Hsla,
    radius: Pixels,
}

pub(super) fn slide(id: &'static str, slots: &Slots, index: usize, color: Hsla, radius: f32) -> Slide {
    Slide {
        id,
        slots: Rc::clone(slots),
        index,
        color,
        radius: px(radius),
    }
}

struct Travel {
    sides: [Spring; 4],
    group: gpui::Size<Pixels>,
    clock: Clock,
}

impl Element for Slide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(cover(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (Some(id), Some(slot)) = (id, self.slots.borrow().get(self.index + 1).copied()) else {
            return;
        };
        let origin = bounds.origin;
        let goal = [
            slot.left() - origin.x,
            slot.top() - origin.y,
            slot.right() - origin.x,
            slot.bottom() - origin.y,
        ]
        .map(f32::from);
        let now = Instant::now();
        let sides = window.with_element_state::<Travel, _>(id, |state, window| {
            // A resized group moves its choices without selecting another one.
            let mut travel = state
                .filter(|travel| travel.group == bounds.size)
                .unwrap_or_else(|| Travel {
                    sides: goal.map(Spring::at),
                    group: bounds.size,
                    clock: Clock::default(),
                });
            if let Some(step) = travel.clock.step(now, cx) {
                let mut moving = false;
                for (side, goal) in travel.sides.iter_mut().zip(goal) {
                    moving |= side.advance(goal, GLIDE, step, 0.1);
                }
                travel.clock.settle(now, moving, window);
            } else {
                travel.sides = goal.map(Spring::at);
            }
            (travel.sides.map(|side| px(side.value())), travel)
        });
        let [left, top, right, bottom] = sides;
        window.paint_quad(quad(
            Bounds::from_corners(origin + point(left, top), origin + point(right, bottom)),
            self.radius,
            self.color,
            px(0.),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
    }
}

/// The track and thumb of a switch. The thumb stretches while it travels or is held.
pub(super) struct Knob {
    pub on: bool,
    pub enabled: bool,
}

struct Throw {
    position: Spring,
    enabled: Spring,
    clock: Clock,
}

impl Element for Knob {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some("knob".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(cover(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let (hover, press) = feel(id, hitbox, self.enabled, window, cx);
        let goal = (f32::from(u8::from(self.on)), if self.enabled { 1. } else { 0.5 });
        let now = Instant::now();
        let (position, speed, strength) = window.with_element_state::<Throw, _>(id, |state, window| {
            let mut throw = state.unwrap_or_else(|| Throw {
                position: Spring::at(goal.0),
                enabled: Spring::at(goal.1),
                clock: Clock::default(),
            });
            if let Some(step) = throw.clock.step(now, cx) {
                let thrown = throw.position.advance(goal.0, GLIDE, step, 0.003);
                let faded = throw.enabled.advance(goal.1, SLOW, step, 0.004);
                throw.clock.settle(now, thrown || faded, window);
            } else {
                throw.position = Spring::at(goal.0);
                throw.enabled = Spring::at(goal.1);
            }
            let values = (
                throw.position.value(),
                throw.position.0.velocity.abs(),
                throw.enabled.value(),
            );
            (values, throw)
        });

        let theme = cx.theme();
        let track = mix(theme.switch, theme.primary, position);
        let track = mix(track, theme.foreground, 0.12 * hover).opacity(strength);
        let round = bounds.size.height / 2.;
        let none = gpui::transparent_black();
        window.paint_quad(quad(bounds, round, track, px(0.), none, BorderStyle::Solid));

        let inset = px(2.);
        let diameter = bounds.size.height - inset * 2.;
        let width = diameter + px((speed * 0.7).min(5.) + 4. * press);
        let room = bounds.size.width - inset * 2. - width;
        let left = bounds.left() + inset + room * position.clamp(0., 1.);
        window.paint_quad(quad(
            Bounds::new(point(left, bounds.top() + inset), size(width, diameter)),
            diameter / 2.,
            mix(theme.background, theme.switch_thumb, strength),
            px(0.),
            none,
            BorderStyle::Solid,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(config: SpringConfig, epsilon: f32) -> (usize, f32) {
        let (mut spring, mut frames, mut peak) = (Spring::at(0.), 0, 0f32);
        while spring.advance(1., config, 1. / 240., epsilon) {
            peak = peak.max(spring.value());
            frames += 1;
            assert!(frames < 480, "the spring never settled");
        }
        assert_eq!(spring.value().to_bits(), 1f32.to_bits());
        (frames, peak)
    }

    #[test]
    fn springs_settle_exactly_and_stop_asking_for_frames() {
        let (hover, peak) = run(QUICK, 0.004);
        assert!(hover < 72, "hover took {hover} frames at 240 Hz");
        assert!(peak <= 1.001);
        let (selection, peak) = run(GLIDE, 0.003);
        assert!(selection < 120, "selection took {selection} frames at 240 Hz");
        assert!(peak < 1.03);

        let mut resting = Spring::at(1.);
        assert!(!resting.advance(1., QUICK, 0.05, 0.004));
    }

    #[test]
    fn colors_mix_from_one_end_to_the_other() {
        let (from, to) = (gpui::black(), gpui::white());
        assert_eq!(mix(from, to, -1.), mix(from, to, 0.));
        assert_eq!(mix(from, to, 2.).to_rgb(), to.to_rgb());
        assert!((mix(from, to, 0.5).to_rgb().r - 0.5).abs() < 0.01);
    }
}
