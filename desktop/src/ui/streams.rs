use super::kit::{column, material, row};
use crate::core::handle::Handle;
use gpui::{
    App, Bounds, ContentMask, Context, EntityId, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Path, PathBuilder, Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _, Task,
    Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::ActiveTheme as _;
use phoenix_logging::{Type, logging};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

/// The GPUI task owns the only receiver. Dropping it interrupts connection setup,
/// a blocked send, or an idle WebSocket, including while waiting to reconnect.
pub(super) fn receive<M: serde::de::DeserializeOwned + Send + 'static, T: Send + 'static>(
    endpoint: &'static str,
    capacity: usize,
    mut decode: impl FnMut(M) -> Option<T> + Send + 'static,
) -> async_channel::Receiver<T> {
    let (send, receive) = async_channel::bounded(capacity);
    tokio::spawn(async move {
        let pump = async {
            let mut backoff = Duration::from_millis(300);
            loop {
                match Handle::mihomo().stream(endpoint).await {
                    Ok(mut messages) => {
                        while let Some(message) = messages.recv().await {
                            backoff = Duration::from_millis(300);
                            if let Some(item) = decode(message)
                                && send.send(item).await.is_err()
                            {
                                return;
                            }
                        }
                    }
                    Err(err) => logging!(debug, Type::Core, "Could not subscribe to {endpoint}: {err}"),
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(5));
            }
        };
        tokio::select! { () = send.closed() => {}, () = pump => {} }
    });
    receive
}

pub(super) fn subscribe<V: 'static, M: serde::de::DeserializeOwned + Send + 'static, T: Send + 'static>(
    cx: &Context<V>,
    endpoint: &'static str,
    decode: impl FnMut(M) -> Option<T> + Send + 'static,
    mut consume: impl FnMut(&mut V, T, &mut Context<V>) + 'static,
) -> Task<()> {
    let receive = receive(endpoint, 4, decode);
    cx.spawn(async move |this, cx| {
        while let Ok(item) = receive.recv().await {
            if this.update(cx, |view, cx| consume(view, item, cx)).is_err() {
                return;
            }
        }
    })
}

pub(super) fn subscribe_connections<V: 'static>(
    cx: &Context<V>,
    mut consume: impl FnMut(&mut V, &crate::utils::connections_stream::ConnectionFrame, &mut Context<V>) + 'static,
) -> Task<()> {
    let stream = crate::utils::connections_stream::connections();
    cx.spawn(async move |this, cx| {
        while let Some(frame) = stream.recv().await {
            if this.update(cx, |view, cx| consume(view, &frame, cx)).is_err() {
                break;
            }
        }
    })
}

pub(super) fn format_bytes(n: u64) -> (String, &'static str) {
    super::format::byte_parts(n)
}

#[derive(Default, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Sample {
    pub down: u64,
    pub up: u64,
    #[serde(default, rename = "downTotal")]
    pub download_total: u64,
    #[serde(default, rename = "upTotal")]
    pub upload_total: u64,
}

#[derive(serde::Deserialize)]
struct Memory {
    inuse: u64,
}

const HISTORY: usize = 601;
const GAP: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy)]
pub(super) struct Reading {
    at: Instant,
    pub time: SystemTime,
    pub up: u64,
    pub down: u64,
}

impl Reading {
    fn new(sample: Sample) -> Self {
        Self {
            at: Instant::now(),
            time: SystemTime::now(),
            up: sample.up,
            down: sample.down,
        }
    }
}

#[derive(Default)]
pub(super) struct Meter {
    traffic: Option<Task<()>>,
    memory_stream: Option<Task<()>>,
    history: VecDeque<Reading>,
    fallback: Option<Task<()>>,
    pub current: Sample,
    pub memory: u64,
    pending_memory: u64,
    pub graph_enabled: bool,
    pub memory_enabled: bool,
    /// Whether anyone can see the readings. Recording continues either way.
    pub(super) visible: bool,
    linear: bool,
    graph: Graph,
}

impl Meter {
    /// Records traffic while the core runs, and redraws only while `visible`. Stopping the
    /// recording in the background would leave a hole for every visit to another window.
    pub(super) fn set_active(&mut self, running: bool, visible: bool, memory: bool, cx: &mut Context<Self>) {
        let memory_changed = self.memory_enabled != memory;
        self.memory_enabled = memory;
        if visible && !self.visible {
            self.memory = self.pending_memory;
            cx.emit(Sampled);
            cx.notify();
        } else if memory_changed {
            cx.notify();
        }
        self.visible = visible;
        if !running || !visible {
            self.fallback = None;
        }
        if !running {
            self.traffic = None;
            self.memory_stream = None;
            return;
        }
        if self.traffic.is_none() {
            self.traffic = Some(subscribe(
                cx,
                "/traffic",
                |sample: Sample| Some((sample, Reading::new(sample))),
                |this, (data, reading), cx| {
                    if this.record(data, reading) {
                        cx.notify();
                    }
                    // Clock subscribers still need a beat on a flat, graph-free connection.
                    cx.emit(Sampled);
                },
            ));
        }
        if !memory || !visible {
            self.memory_stream = None;
        } else if self.memory_stream.is_none() {
            self.memory_stream = Some(subscribe(
                cx,
                "/memory",
                |msg: Memory| Some(msg.inuse),
                |this, memory, cx| {
                    this.pending_memory = memory;
                    if this.memory != memory {
                        this.schedule_publish(cx);
                    }
                },
            ));
        }
    }

    /// Batch independent metrics with traffic, but bound the wait if that stream stalls.
    pub(super) fn schedule_publish(&mut self, cx: &Context<Self>) {
        if !self.visible || self.fallback.is_some() {
            return;
        }
        self.fallback = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |meter, cx| {
                if meter.publish_metrics() {
                    cx.notify();
                }
                cx.emit(Sampled);
            });
        }));
    }

    fn publish_metrics(&mut self) -> bool {
        self.fallback = None;
        let changed = self.memory != self.pending_memory;
        self.memory = self.pending_memory;
        changed
    }

    /// Keeps a sample and reports whether it changes what is on screen.
    fn record(&mut self, data: Sample, reading: Reading) -> bool {
        let changed = self.publish_metrics() || self.current != data;
        self.current = data;
        if self.graph_enabled {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(reading);
        }
        self.visible && (changed || self.graph_enabled)
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        self.fallback = None;
        self.current = Sample::default();
        self.memory = 0;
        self.pending_memory = 0;
        self.history.clear();
        cx.emit(Sampled);
        cx.notify();
    }

    pub(super) fn trace(&self, graph: &Graph, style: Style, cx: &App) -> Trace {
        let animate = !cx.reduce_motion();
        graph
            .0
            .borrow_mut()
            .update(&self.history, style, animate, Instant::now())
    }
}

/// Emitted for new readings, but not for the frames that animate them.
pub(super) struct Sampled;

impl EventEmitter<Sampled> for Meter {}

/// How a graph presents the recording.
#[derive(Default, Clone, Copy)]
pub(super) struct Style {
    pub seconds: u32,
    /// The pointer position, as a fraction of the width.
    pub hover: Option<f32>,
    pub smooth: bool,
    pub mini: bool,
}

pub(super) struct Trace {
    pub span: f32,
    pub peak: u64,
    pub selected: Option<Reading>,
}

/// A new sample slides in over this time. Nothing moves between samples.
const SLIDE: Duration = Duration::from_millis(320);
/// Time constant of the marker gliding from one sample to the next.
const GLIDE: Duration = Duration::from_millis(16);

fn between(from: Instant, to: Instant, t: f32) -> Instant {
    if to >= from {
        from + (to - from).mul_f32(t)
    } else {
        from - (from - to).mul_f32(t)
    }
}

/// The stretch of the recording on screen, and the highest rate of each line in it.
#[derive(Clone, Copy, PartialEq)]
struct Frame {
    edge: Instant,
    span: f32,
    down: f32,
    up: f32,
}

impl Frame {
    const fn peak(&self) -> f32 {
        self.down.max(self.up).max(1.)
    }

    /// Seconds before the right edge, negative for a sample that is still sliding in.
    fn age(&self, at: Instant) -> f32 {
        self.edge.duration_since(at).as_secs_f32() - at.duration_since(self.edge).as_secs_f32()
    }

    fn ease(self, to: Self, t: f32) -> Self {
        let t = 1. - (1. - t).powi(3);
        // A rising scale leads and a falling one trails, so a spike crossing
        // either edge stays inside the plot.
        let scale = |from: f32, to: f32| {
            let t = if to > from { 1. - (1. - t).powi(2) } else { t * t };
            from + (to - from) * t
        };
        Self {
            edge: between(self.edge, to.edge, t),
            span: self.span + (to.span - self.span) * t,
            down: scale(self.down, to.down),
            up: scale(self.up, to.up),
        }
    }
}

/// Grow the visible interval with the recording, then scroll at the selected limit.
/// A gap between samples is missing data, such as a core restart or a sleeping computer.
#[derive(Default)]
struct Plot {
    style: Style,
    bounds: Bounds<Pixels>,
    /// The visible readings and the one before them, so lines reach the left edge.
    readings: Vec<Reading>,
    target: Option<Frame>,
    shown: Option<Frame>,
    slide: Option<(Frame, Instant)>,
    selected: Option<Reading>,
    marker: Option<Instant>,
    updated: Option<Instant>,
    /// Built paths outlive a frame, because most redraws do not change the graph.
    shapes: Option<(Chart, [Line; 2])>,
    waiting: bool,
}

impl Plot {
    fn update(&mut self, history: &VecDeque<Reading>, style: Style, animate: bool, now: Instant) -> Trace {
        let limit = Duration::from_secs(u64::from(style.seconds));
        self.style = style;
        let Some(last) = history.back() else {
            *self = Self {
                style,
                bounds: self.bounds,
                waiting: self.waiting,
                ..Self::default()
            };
            return Trace {
                span: limit.as_secs_f32(),
                peak: 0,
                selected: None,
            };
        };
        let first = history.partition_point(|reading| last.at.duration_since(reading.at) > limit);
        let (mut down, mut up, mut level) = (0, 0, true);
        let mut previous = last;
        for reading in history.range(first..).rev() {
            down = down.max(reading.down);
            up = up.max(reading.up);
            level &= (reading.up, reading.down) == (last.up, last.down) && previous.at - reading.at <= GAP;
            previous = reading;
        }
        let target = Frame {
            edge: last.at,
            span: last
                .at
                .duration_since(history[0].at)
                .as_secs_f32()
                .max(15.)
                .min(limit.as_secs_f32()),
            down: down as f32,
            up: up as f32,
        };
        if self.target != Some(target) {
            // Skip a slide nobody can see: a level line, or less than two pixels of travel.
            let from = self.frame(now).filter(|from| {
                let still = level && (from.down, from.up) == (target.down, target.up);
                !still && target.edge.duration_since(from.edge) <= GAP && self.travel(from, &target) >= 2.
            });
            self.slide = from.map(|from| (from, now));
            self.target = Some(target);
        }
        if !animate || self.slide.is_some_and(|(_, start)| now.duration_since(start) >= SLIDE) {
            self.slide = None;
        }
        let shown = self.frame(now).unwrap_or(target);
        self.shown = Some(shown);
        let first = history.partition_point(|reading| shown.age(reading.at) > shown.span);
        self.readings.clear();
        self.readings.extend(history.range(first.saturating_sub(1)..).copied());

        self.selected = style.hover.and_then(|x| self.nearest(x));
        let elapsed = self.updated.replace(now).map_or(GLIDE, |last| now.duration_since(last));
        self.marker = self.selected.map(|reading| {
            let step = 1. - (-elapsed.min(GLIDE).as_secs_f32() / GLIDE.as_secs_f32()).exp();
            self.marker
                .filter(|at| animate && self.value(*at, |r| r.down).is_some())
                .map(|at| between(at, reading.at, step))
                .filter(|at| {
                    let distance = shown.age(*at) - shown.age(reading.at);
                    self.bounds.size.width * (distance.abs() / shown.span) >= px(1.)
                })
                .unwrap_or(reading.at)
        });
        Trace {
            span: target.span,
            peak: down.max(up),
            selected: self.selected,
        }
    }

    fn frame(&self, now: Instant) -> Option<Frame> {
        let target = self.target?;
        let Some((from, start)) = self.slide else {
            return Some(target);
        };
        let t = now.duration_since(start).as_secs_f32() / SLIDE.as_secs_f32();
        Some(if t < 1. { from.ease(target, t) } else { target })
    }

    /// The furthest any point moves between two frames, in pixels.
    fn travel(&self, from: &Frame, to: &Frame) -> f32 {
        let across = (from.age(to.edge).abs() / to.span).max((from.span / to.span - 1.).abs());
        let scale = if self.style.mini {
            0.
        } else {
            (from.peak() / to.peak() - 1.).abs()
        };
        let size = self.bounds.size.map(f32::from);
        (size.width * across).max(size.height * scale)
    }

    fn moving(&self) -> bool {
        self.slide.is_some() || self.marker != self.selected.map(|reading| reading.at)
    }

    /// Whether drawing now would visibly differ from what is on screen.
    fn due(&self, now: Instant, scale: f32) -> bool {
        self.marker != self.selected.map(|reading| reading.at)
            || self
                .shown
                .zip(self.frame(now))
                .is_none_or(|(shown, next)| self.target == Some(next) || self.travel(&shown, &next) * scale >= 0.5)
    }

    fn nearest(&self, x: f32) -> Option<Reading> {
        let shown = self.shown?;
        let age = (1. - x.clamp(0., 1.)) * shown.span;
        let distance = |reading: &Reading| (shown.age(reading.at) - age).abs();
        let index = self.readings.partition_point(|reading| shown.age(reading.at) > age);
        [index.saturating_sub(1), index]
            .into_iter()
            .filter_map(|i| self.readings.get(i))
            // The reading before the left edge is not on screen.
            .filter(|reading| shown.age(reading.at) <= shown.span + 0.01)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .filter(|reading| distance(reading) <= GAP.as_secs_f32() * 0.5)
            .copied()
    }

    /// The height of a drawn line, which only equals a sample at that sample's time.
    fn value(&self, at: Instant, value: fn(&Reading) -> u64) -> Option<f32> {
        let next = self.readings.partition_point(|reading| reading.at < at);
        let to = self.readings.get(next)?;
        if to.at == at {
            return Some(value(to) as f32);
        }
        let from = self.readings.get(next.checked_sub(1)?)?;
        let step = to.at - from.at;
        if step > GAP {
            return None;
        }
        let mut rise = (at - from.at).as_secs_f32() / step.as_secs_f32();
        if self.style.smooth {
            // Solve the cubic drawn by `Chart::line`, whose handles meet halfway.
            let t = ((4. * (rise - 0.5)).asinh() / 3.).sinh() + 0.5;
            rise = t * t * (3. - 2. * t);
        }
        let (from, to) = (value(from) as f32, value(to) as f32);
        Some(from + (to - from) * rise)
    }
}

/// A graph's motion and built paths, shared by its view and its canvas.
#[derive(Clone, Default)]
pub(super) struct Graph(Rc<RefCell<Plot>>);

impl Graph {
    /// The pointer position to keep, and whether it selects another reading than the drawn one.
    pub(super) fn point(&self, x: Pixels) -> Option<(f32, bool)> {
        let plot = self.0.borrow();
        let Bounds { origin, size } = plot.bounds;
        (size.width > px(0.)).then(|| {
            let x = ((x - origin.x) / size.width).clamp(0., 1.);
            let at = |reading: Option<Reading>| reading.map(|reading| reading.at);
            (x, at(plot.nearest(x)) != at(plot.selected))
        })
    }

    pub(super) fn element(&self, cx: &App) -> impl IntoElement + use<> {
        let t = cx.theme();
        let (lines, grid, surface) = ([t.chart_1, t.chart_2], t.chart_grid.opacity(0.5), t.background);
        let (graph, painted) = (self.clone(), self.clone());
        canvas(
            move |bounds, window, _| {
                let mut plot = graph.0.borrow_mut();
                plot.bounds = bounds;
                let visible = window.is_visible() && window.content_mask().bounds.intersects(&bounds);
                if visible && plot.moving() && !plot.waiting {
                    plot.waiting = true;
                    drop(plot);
                    graph.advance(window.current_view(), window);
                }
            },
            move |bounds, (), window, _| {
                if bounds.size.width > px(2.)
                    && bounds.size.height > px(4.)
                    && window.content_mask().bounds.intersects(&bounds)
                {
                    painted.0.borrow_mut().paint(bounds, lines, grid, surface, window);
                }
            },
        )
        .size_full()
    }

    /// Redraw at the display's rate while something moves, and stop once it settles.
    fn advance(self, view: EntityId, window: &Window) {
        window.on_next_frame(move |window, cx| {
            let mut plot = self.0.borrow_mut();
            if !plot.moving() {
                plot.waiting = false;
            } else if !window.is_visible() || plot.due(Instant::now(), window.scale_factor()) {
                plot.waiting = false;
                drop(plot);
                cx.notify(view);
            } else {
                drop(plot);
                self.advance(view, window);
            }
        });
    }
}

struct Line {
    /// The fill, and where its gradient starts within the path.
    area: Option<(Path, f32)>,
    stroke: Option<Path>,
    dots: Vec<Point<Pixels>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Chart {
    bounds: Bounds<Pixels>,
    frame: Frame,
    smooth: bool,
    mini: bool,
}

impl Chart {
    fn x(&self, at: Instant) -> Pixels {
        self.bounds.right() - self.bounds.size.width * (self.frame.age(at) / self.frame.span)
    }

    fn y(&self, amount: f32) -> Pixels {
        let proportion = if self.mini {
            // The small meter shows orders of magnitude from bytes to 10 MiB/s.
            (amount.ln_1p() / (10. * 1024. * 1024_f32).ln_1p()).min(1.)
        } else {
            // A sample outside the plot may exceed the scale. Only bound the path's size.
            (amount / self.frame.peak()).min(4.)
        };
        self.bounds.bottom() - px(3.) - (self.bounds.size.height - px(6.)) * proportion
    }

    fn line(&self, data: &[Reading], value: fn(&Reading) -> u64, highest: f32) -> Line {
        let mut line = PathBuilder::stroke(px(if self.mini { 1.7 } else { 2. }));
        let mut area = PathBuilder::fill();
        let mut dots = Vec::new();
        let bottom = self.y(0.);
        let mut top = bottom;
        let at = |reading: &Reading| point(self.x(reading.at), self.y(value(reading) as f32));
        for segment in data.chunk_by(|a, b| b.at.duration_since(a.at) <= GAP) {
            let first = at(&segment[0]);
            if segment.len() == 1 {
                dots.push(first);
                continue;
            }
            let mut previous = first;
            top = top.min(first.y);
            line.move_to(first);
            area.move_to(first);
            for sample in &segment[1..] {
                let next = at(sample);
                top = top.min(next.y);
                // A curve narrower than this looks the same as a straight line and costs far more.
                let curved = self.smooth && previous.y != next.y && next.x - previous.x > px(3.);
                for path in [&mut line, &mut area] {
                    if curved {
                        let middle = (next.x + previous.x) * 0.5;
                        path.cubic_bezier_to(next, point(middle, previous.y), point(middle, next.y));
                    } else {
                        path.line_to(next);
                    }
                }
                previous = next;
            }
            area.line_to(point(previous.x, bottom));
            area.line_to(point(first.x, bottom));
            area.close();
        }
        // A gradient spans its path, including any part outside the plot. Anchor
        // it to the visible maximum, so it holds still while samples slide past.
        let start = ((self.y(highest) - top) / (bottom - top).max(px(1.))).clamp(0., 0.99);
        Line {
            area: area.build().ok().map(|path| (path, start)),
            stroke: line.build().ok(),
            dots,
        }
    }
}

impl Plot {
    fn paint(&mut self, bounds: Bounds<Pixels>, tints: [Hsla; 2], grid: Hsla, surface: Hsla, window: &mut Window) {
        let Style { smooth, mini, .. } = self.style;
        let mut lines = PathBuilder::stroke(px(1.));
        let divisions = if mini { 2 } else { 4 };
        for step in 1..=divisions {
            let y = bounds.bottom() - (bounds.size.height - px(6.)) * (step as f32 / divisions as f32) - px(3.);
            lines.move_to(point(bounds.origin.x, y));
            lines.line_to(point(bounds.right(), y));
        }
        if !mini {
            for step in 1..6 {
                let x = bounds.origin.x + bounds.size.width * (step as f32 / 6.);
                lines.move_to(point(x, bounds.origin.y));
                lines.line_to(point(x, bounds.bottom()));
            }
        }
        if let Ok(path) = lines.build() {
            window.paint_path(path, grid);
        }
        let Some(frame) = self.shown else { return };
        let chart = Chart {
            bounds,
            frame,
            smooth,
            mini,
        };
        let lines = match &mut self.shapes {
            Some((built, lines)) if *built == chart => lines,
            shapes => {
                let lines = [
                    chart.line(&self.readings, |r| r.down, frame.down),
                    chart.line(&self.readings, |r| r.up, frame.up),
                ];
                &mut shapes.insert((chart, lines)).1
            }
        };
        for (line, color) in lines.iter().zip(tints) {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                if let Some((path, start)) = &line.area {
                    window.paint_path(
                        path.clone(),
                        linear_gradient(
                            180.,
                            linear_color_stop(color.opacity(if mini { 0.15 } else { 0.26 }), *start),
                            linear_color_stop(color.opacity(0.015), 1.),
                        ),
                    );
                }
                if let Some(path) = &line.stroke {
                    window.paint_path(path.clone(), color);
                }
            });
            for dot in &line.dots {
                if (bounds.left()..=bounds.right()).contains(&dot.x) {
                    window.paint_quad(
                        fill(Bounds::new(*dot - point(px(2.), px(2.)), size(px(4.), px(4.))), color)
                            .corner_radii(px(2.)),
                    );
                }
            }
        }
        let Some((marker, selected)) = self.marker.zip(self.selected) else {
            return;
        };
        // While it glides, the marker rides the drawn line. It rests on the selected sample.
        let marker = marker.min(frame.edge);
        let x = chart.x(marker);
        window.paint_quad(fill(
            Bounds::new(point(x, bounds.top()), size(px(1.), bounds.size.height)),
            tints[0].opacity(0.55),
        ));
        let values: [fn(&Reading) -> u64; 2] = [|r| r.down, |r| r.up];
        for (value, tint) in values.into_iter().zip(tints) {
            let amount = self.value(marker, value).unwrap_or_else(|| value(&selected) as f32);
            let origin = point(x - px(4.), chart.y(amount) - px(4.));
            window.paint_quad(
                fill(Bounds::new(origin, size(px(8.), px(8.))), tint)
                    .corner_radii(px(4.))
                    .border_widths(px(1.5))
                    .border_color(surface),
            );
        }
    }
}

impl Render for Meter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let speed = |symbol, n, color: Hsla, rate: bool| {
            let (value, unit) = format_bytes(n);
            let label = if rate { format!("{unit}/s") } else { unit.to_owned() };
            let tint = if n == 0 && rate {
                cx.theme().foreground.alpha(0.26)
            } else {
                color
            };
            row()
                .w_full()
                .gap_0()
                .h(px(24.))
                .child(material(symbol, 16., tint))
                .child(
                    div()
                        .ml(px(8.))
                        .flex_1()
                        .text_center()
                        .text_size(px(16.))
                        .text_color(color)
                        .child(value),
                )
                .child(div().text_right().w(px(30.)).text_size(px(12.)).child(label))
        };
        if self.graph_enabled {
            let style = Style {
                seconds: 32,
                smooth: !self.linear,
                mini: true,
                ..Style::default()
            };
            self.trace(&self.graph, style, cx);
        }
        column()
            .size_full()
            .gap(px(6.))
            .px(px(20.))
            .flex_shrink_0()
            .when(self.graph_enabled, |pane| {
                pane.child(
                    div()
                        .id("mini-graph")
                        .w_full()
                        .h(px(60.))
                        .cursor_pointer()
                        .child(self.graph.element(cx))
                        .on_click(cx.listener(|meter, _, _, cx| {
                            meter.linear = !meter.linear;
                            cx.notify();
                        })),
                )
            })
            .child(speed("ArrowUpwardRounded", self.current.up, cx.theme().chart_2, true))
            .child(speed(
                "ArrowDownwardRounded",
                self.current.down,
                cx.theme().chart_1,
                true,
            ))
            .when(self.memory_enabled, |pane| {
                pane.child(speed("MemoryRounded", self.memory, cx.theme().foreground, false))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(origin: Instant, samples: &[(u64, u64)]) -> VecDeque<Reading> {
        samples
            .iter()
            .map(|&(second, down)| Reading {
                at: origin + Duration::from_secs(second),
                time: SystemTime::UNIX_EPOCH,
                up: second,
                down,
            })
            .collect()
    }

    fn plot() -> Plot {
        Plot {
            bounds: Bounds::new(Point::default(), size(px(600.), px(94.))),
            ..Plot::default()
        }
    }

    fn style(seconds: u32, hover: Option<f32>) -> Style {
        Style {
            seconds,
            hover,
            smooth: true,
            mini: false,
        }
    }

    #[test]
    fn graph_uses_elapsed_time_and_does_not_snap_across_pauses() {
        let now = Instant::now();
        let history = history(now, &[(0, 100), (1, 99), (20, 80), (21, 79), (80, 20)]);
        let select = |seconds, x| plot().update(&history, style(seconds, Some(x)), true, now);
        let trace = select(60, 0.5);
        assert_eq!(trace.peak, 80);
        assert!(trace.selected.is_none());
        assert_eq!(select(60, 0.).selected.map(|r| r.up), Some(20));
        assert_eq!(select(600, 1.).selected.map(|r| r.up), Some(80));
        assert!(
            plot()
                .update(&VecDeque::new(), style(60, Some(0.)), true, now)
                .selected
                .is_none()
        );
    }

    #[test]
    fn stalled_traffic_can_publish_memory_without_inventing_graph_samples() {
        let mut meter = Meter {
            visible: true,
            pending_memory: 42,
            ..Meter::default()
        };
        assert!(meter.publish_metrics());
        assert_eq!(meter.memory, 42);
        assert!(!meter.publish_metrics());
        assert!(meter.history.is_empty());
        let idle = Sample::default();
        assert!(!meter.record(idle, Reading::new(idle)));
    }

    #[test]
    fn memory_is_published_once_with_the_next_traffic_sample() {
        let mut meter = Meter {
            visible: true,
            pending_memory: 27,
            ..Meter::default()
        };
        let idle = Sample::default();
        assert!(meter.record(idle, Reading::new(idle)));
        assert_eq!(meter.memory, 27);
        assert!(!meter.record(idle, Reading::new(idle)));
    }

    #[test]
    fn readings_are_kept_in_the_background_without_redrawing() {
        let mut meter = Meter {
            graph_enabled: true,
            ..Meter::default()
        };
        let sample = Sample {
            down: 5,
            ..Sample::default()
        };
        assert!(!meter.record(sample, Reading::new(sample)));
        meter.visible = true;
        assert!(meter.record(sample, Reading::new(sample)));
        assert_eq!(meter.history.len(), 2);
    }

    #[test]
    fn a_sample_slides_in_then_rests_on_its_exact_time_and_scale() {
        let origin = Instant::now();
        let mut samples: Vec<_> = (0..=60).map(|second| (second, 100 + second % 7)).collect();
        let mut plot = plot();
        let now = origin + Duration::from_secs(60);
        plot.update(&history(origin, &samples), style(60, None), true, now);
        assert!(!plot.moving(), "the first frame has nothing to move from");

        samples.push((61, 1_000));
        let history = history(origin, &samples);
        let before = plot.shown;
        plot.update(&history, style(60, None), true, now);
        assert!(plot.moving());
        assert!(plot.shown == before, "motion starts from the drawn position");
        assert!(!plot.due(now + Duration::from_micros(10), 1.), "no visible change yet");
        assert!(plot.due(now + SLIDE / 4, 1.));

        plot.update(&history, style(60, None), true, now + SLIDE / 4);
        let edge = plot.shown.map(|shown| shown.age(origin + Duration::from_secs(61)));
        assert!(edge.is_some_and(|age| (-1. ..0.).contains(&age)));

        plot.update(&history, style(60, None), true, now + SLIDE);
        assert!(!plot.moving(), "motion ends without another sample");
        assert!(plot.shown == plot.target);
        assert_eq!(plot.target.map(|frame| frame.peak()), Some(1_000.));
    }

    #[test]
    fn pauses_level_lines_and_reduced_motion_do_not_animate() {
        let origin = Instant::now();
        let moves = |samples: &[(u64, u64)], next: (u64, u64), animate| {
            let mut plot = plot();
            let level = |samples: &[(u64, u64)]| {
                let mut history = history(origin, samples);
                history.iter_mut().for_each(|reading| reading.up = 0);
                history
            };
            plot.update(&level(samples), style(60, None), animate, origin);
            let samples = [samples, &[next]].concat();
            plot.update(&level(&samples), style(60, None), animate, origin);
            plot.moving()
        };
        let idle: Vec<_> = (0..70).map(|second| (second, 0)).collect();
        assert!(moves(&idle, (70, 9), true));
        assert!(!moves(&idle, (70, 9), false));
        assert!(!moves(&idle, (70, 0), true));
        assert!(!moves(&idle, (90, 9), true));
    }

    #[test]
    fn the_marker_glides_to_real_readings_and_never_through_a_gap() {
        let now = Instant::now();
        let samples = [(0, 10), (1, 50), (2, 20), (3, 90), (20, 40), (21, 60)];
        let history = history(now, &samples);
        let mut plot = plot();
        let mut hover = |second: f32, now| {
            let trace = plot.update(&history, style(60, Some(second / 21.)), true, now);
            (trace.selected.map(|r| r.down), plot.moving())
        };
        assert_eq!(hover(1., now), (Some(50), false));
        // The readout is immediate, even while the marker is on its way.
        assert_eq!(hover(2.1, now + GLIDE), (Some(20), true));
        assert_eq!(hover(2.1, now + GLIDE * 12).0, Some(20));
        assert_eq!(hover(10., now + GLIDE * 13), (None, false));
        assert_eq!(hover(20., now + GLIDE * 14), (Some(40), false));

        let half = now + Duration::from_millis(500);
        let height = plot.value(half, |r| r.down);
        assert!(height.is_some_and(|value| (value - 30.).abs() < 0.01));
        assert!(plot.value(now + Duration::from_secs(9), |r| r.down).is_none());
    }

    #[test]
    fn samples_preserve_rates_and_totals_and_ignore_malformed_frames() -> anyhow::Result<()> {
        let data = serde_json::json!({"up":3,"down":7,"upTotal":55,"downTotal":101});
        let sample = serde_json::from_value::<Sample>(data)?;
        assert_eq!(
            (sample.up, sample.down, sample.upload_total, sample.download_total),
            (3, 7, 55, 101)
        );
        assert!(serde_json::from_value::<Sample>(serde_json::json!({"up": -1, "down":7})).is_err());
        assert_eq!(crate::ui::format::bytes(1024), "1.00 KB");
        Ok(())
    }
}
