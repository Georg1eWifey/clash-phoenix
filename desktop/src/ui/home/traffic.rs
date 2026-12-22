//! Traffic stats card body: the history graph and the six compact metric tiles.

use gpui::{
    Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ActiveTheme as _;

use super::{Snapshot, visible};
use crate::ui::{
    kit::{column, material, row, tr},
    streams::{Graph, Meter, Sampled, Style, bytes, format_bytes, subscribe},
};

use crate::ui::state::Preference;

const INTERVAL: Preference<u32> = Preference::new("home.trafficMinutes");
const SMOOTH: Preference<bool> = Preference::new("home.smoothTraffic");

#[derive(serde::Deserialize)]
struct ConnectionCount {
    connections: Option<Vec<serde::de::IgnoredAny>>,
}

pub(super) struct Traffic {
    meter: Entity<Meter>,
    graph: bool,
    memory: bool,
    smooth: bool,
    minutes: u32,
    hover: Option<f32>,
    plot: Graph,
    connections: usize,
    count: Option<Task<()>>,
    observing: bool,
}

impl Traffic {
    pub(super) fn new(meter: Entity<Meter>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&meter, |this, _, _: &Sampled, cx| {
            if this.observing {
                cx.notify();
            }
        })
        .detach();
        Self {
            meter,
            graph: true,
            memory: true,
            smooth: SMOOTH.get(cx).unwrap_or(true),
            minutes: INTERVAL.get(cx).filter(|m| matches!(m, 1 | 5 | 10)).unwrap_or(10),
            hover: None,
            plot: Graph::default(),
            connections: 0,
            count: None,
            observing: false,
        }
    }

    pub(super) fn stop(&mut self) {
        self.hover = None;
        self.count = None;
        self.observing = false;
    }

    pub(super) fn sync(&mut self, snapshot: &Snapshot, cx: &mut Context<Self>) {
        self.graph = snapshot.verge.traffic_graph.unwrap_or(true);
        if !self.graph || !snapshot.running() {
            self.hover = None;
        }
        self.memory = snapshot.verge.enable_memory_usage.unwrap_or(true);
        self.observing = snapshot.running() && visible(&snapshot.verge, "traffic");
        if self.observing {
            if self.count.is_none() {
                self.count = Some(subscribe(
                    cx,
                    "/connections?interval=2000",
                    |frame: ConnectionCount| Some(frame.connections.map_or(0, |list| list.len())),
                    |this, count, cx| {
                        if this.connections != count {
                            this.connections = count;
                            cx.notify();
                        }
                    },
                ));
            }
        } else {
            self.connections = 0;
            self.count = None;
        }
        cx.notify();
    }

    fn chart(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, primary, secondary) = (t.muted_foreground, t.chart_1, t.chart_2);
        let style = Style {
            seconds: self.minutes * 60,
            hover: self.hover,
            smooth: self.smooth,
            mini: false,
        };
        let trace = self.meter.read(cx).trace(&self.plot, style, cx);
        let selected = trace.selected;
        let stamp = selected.map(|r| {
            chrono::DateTime::<chrono::Local>::from(r.time)
                .format("%H:%M:%S")
                .to_string()
        });
        let duration = trace.span.round() as u32;
        let elapsed = format!("−{}:{:02}", duration / 60, duration % 60);
        let peak = (trace.peak > 0).then(|| format!("{}/s", bytes(trace.peak)));
        let legend = |symbol, color, text: String| {
            row()
                .gap(px(3.))
                .min_w_0()
                .text_color(color)
                .child(material(symbol, 14., color))
                .child(div().min_w_0().truncate().child(text))
        };
        let slots = crate::ui::motion::Slots::default();
        let picked = [1, 5, 10].iter().position(|minutes| *minutes == self.minutes);
        let range = row()
            .on_children_prepainted({
                let slots = std::rc::Rc::clone(&slots);
                move |bounds, _, _| *slots.borrow_mut() = bounds
            })
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(t.foreground.opacity(0.05))
            .flex_shrink_0()
            .children(picked.map(|index| crate::ui::motion::slide("range", &slots, index, t.background, 5.)))
            .children([1, 5, 10].into_iter().map(|minutes| {
                let selected = self.minutes == minutes;
                div()
                    .id(("traffic-range", minutes as usize))
                    .rounded(px(5.))
                    .px(px(7.))
                    .cursor_pointer()
                    .text_color(if selected { primary } else { muted })
                    .relative()
                    .when(selected, |d| d.font_weight(FontWeight::BOLD))
                    .child(crate::ui::motion::wash(primary.opacity(0.14), 5.).enabled(!selected))
                    .child(format!("{minutes}m"))
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(
                            tr("home.components.traffic.patterns.minutes", "{{time}} Minutes")
                                .replace("{{time}}", &minutes.to_string()),
                        )
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.minutes = minutes;
                        INTERVAL.set(&minutes, cx);
                        view.hover = None;
                        cx.notify();
                    }))
            }));
        let labels = row()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .child(range)
            .child(div().flex_1())
            .children(stamp.map(|time| div().text_color(t.foreground).child(time)))
            .child(legend(
                "ArrowDownwardRounded",
                primary,
                selected.map_or_else(
                    || tr("home.components.traffic.legends.download", "Download"),
                    |r| format!("{}/s", bytes(r.down)),
                ),
            ))
            .child(legend(
                "ArrowUpwardRounded",
                secondary,
                selected.map_or_else(
                    || tr("home.components.traffic.legends.upload", "Upload"),
                    |r| format!("{}/s", bytes(r.up)),
                ),
            ));
        let plot = div()
            .w_full()
            .h(px(94.))
            .flex_shrink_0()
            .child(self.plot.element(cx))
            .id("traffic-graph")
            .cursor(gpui::CursorStyle::Crosshair)
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                // Pointer motion within one reading changes nothing on screen.
                if let Some((x, moved)) = view.plot.point(event.position.x) {
                    view.hover = Some(x);
                    if moved {
                        cx.notify();
                    }
                }
            }))
            .on_hover(cx.listener(|view, inside: &bool, _, cx| {
                if !inside && view.hover.take().is_some() {
                    cx.notify();
                }
            }));
        let footer = row()
            .w_full()
            .gap(px(12.))
            .flex_shrink_0()
            .text_color(muted)
            .child(elapsed)
            .child(div().flex_1())
            .children(peak.map(|text| div().child(format!("↥ {text}"))))
            .child(
                div()
                    .id("chart-style")
                    .cursor_pointer()
                    .rounded(px(5.))
                    .px(px(5.))
                    .bg(primary.opacity(0.06))
                    .text_color(primary)
                    .hover(move |d| d.bg(primary.opacity(0.13)))
                    .child(if self.smooth {
                        tr("home.components.traffic.chartStyles.smooth", "Smooth")
                    } else {
                        tr("home.components.traffic.chartStyles.linear", "Linear")
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.smooth = !view.smooth;
                        SMOOTH.set(&view.smooth, cx);
                        cx.notify();
                    })),
            );
        column()
            .w_full()
            .flex_shrink_0()
            .gap(px(4.))
            .px(px(11.))
            .py(px(7.))
            .rounded(px(10.))
            .text_size(px(12.))
            .line_height(px(19.))
            .bg(primary.opacity(0.035))
            .border_1()
            .border_color(primary.opacity(0.10))
            .child(labels)
            .child(plot)
            .child(footer)
    }
}

fn tile(
    symbol: &'static str,
    title: String,
    value: String,
    unit: String,
    color: Hsla,
    cx: &Context<Traffic>,
) -> gpui::Div {
    let muted = cx.theme().muted_foreground;
    row()
        .flex_1()
        .min_w_0()
        .gap_0()
        .p(px(8.))
        .rounded(px(8.))
        .bg(color.opacity(0.05))
        .border_1()
        .border_color(color.opacity(0.15))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .size(px(32.))
                .ml(px(2.))
                .mr(px(8.))
                .rounded_full()
                .bg(color.opacity(0.1))
                .child(material(symbol, 20., color)),
        )
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(muted)
                        .child(title),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .items_baseline()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(16.))
                                .line_height(px(24.))
                                .font_weight(FontWeight::BOLD)
                                .child(value),
                        )
                        .child(div().text_size(px(12.)).text_color(muted).child(unit)),
                ),
        )
}

impl Render for Traffic {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let meter = self.meter.read(cx);
        let (sample, memory) = (meter.current, meter.memory);
        let t = cx.theme();
        let (primary, secondary, success, danger) = (t.chart_1, t.chart_2, t.success, t.danger);
        let split = |n: u64| format_bytes(n);
        let (up, up_unit) = split(sample.up);
        let (down, down_unit) = split(sample.down);
        let (up_total, up_total_unit) = split(sample.upload_total);
        let (down_total, down_total_unit) = split(sample.download_total);
        let mut tiles = vec![
            tile(
                "ArrowUpwardRounded",
                tr("home.components.traffic.metrics.uploadSpeed", "Upload Speed"),
                up,
                format!("{up_unit}/s"),
                secondary,
                cx,
            ),
            tile(
                "ArrowDownwardRounded",
                tr("home.components.traffic.metrics.downloadSpeed", "Download Speed"),
                down,
                format!("{down_unit}/s"),
                primary,
                cx,
            ),
            tile(
                "LinkRounded",
                tr(
                    "home.components.traffic.metrics.activeConnections",
                    "Active Connections",
                ),
                self.connections.to_string(),
                String::new(),
                success,
                cx,
            ),
            tile(
                "CloudUploadRounded",
                tr("shared.labels.uploaded", "Uploaded"),
                up_total,
                up_total_unit.into(),
                secondary,
                cx,
            ),
            tile(
                "CloudDownloadRounded",
                tr("shared.labels.downloaded", "Downloaded"),
                down_total,
                down_total_unit.into(),
                primary,
                cx,
            ),
        ];
        if self.memory {
            let (value, unit) = split(memory);
            tiles.push(tile(
                "MemoryRounded",
                tr("home.components.traffic.metrics.memoryUsage", "Core Usage"),
                value,
                unit.into(),
                danger,
                cx,
            ));
        }
        // Keep transfer rates and totals aligned across rows at desktop widths.
        let per_row = if window.viewport_size().width >= px(900.) { 3 } else { 2 };
        let mut grid = column().w_full().gap(px(8.));
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let chunk: Vec<_> = tiles.by_ref().take(per_row).collect();
            let fill = per_row - chunk.len();
            grid = grid.child(
                row()
                    .w_full()
                    .gap(px(8.))
                    .children(chunk)
                    .children((0..fill).map(|_| div().flex_1())),
            );
        }
        column()
            .w_full()
            .gap(px(8.))
            .when(self.graph, |d| d.child(self.chart(cx)))
            .child(grid)
    }
}
