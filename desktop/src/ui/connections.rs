mod history;
mod table;
use super::state::Preference;
use gpui_component::table::{DataTable, TableState};
use table::Grid;

const TABLE_VIEW: Preference<bool> = Preference::new("connections.table");

use super::{
    format,
    kit::{button, card, column, empty, error, icon_button, material, muted, notice, page, row, run},
    locale::t,
    quick_rule::{Dismiss, QuickRule},
    search::{Filter, Search},
    streams::subscribe_connections,
    style,
};
use crate::core::handle::Handle;
use crate::utils::connections_stream::ConnectionFrame as Frame;
use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
};
use phoenix_mihomo::models::Connection;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    sync::Arc,
    time::Instant,
};

const CLOSED_LIMIT: usize = 500;

#[derive(Clone)]
struct Transfer {
    connection: Arc<Connection>,
    down: u64,
    up: u64,
    started: Option<i64>,
}

impl Transfer {
    fn received(connection: Arc<Connection>, previous: Option<&Self>, seconds: Option<f64>) -> Self {
        let started = previous.map_or_else(
            || {
                chrono::DateTime::parse_from_rfc3339(&connection.start)
                    .ok()
                    .map(|time| time.timestamp_micros())
            },
            |old| old.started,
        );
        let (down, up) = match (previous, seconds) {
            (Some(previous), Some(interval)) => {
                let rate = |n: u64| (n as f64 / interval) as u64;
                (
                    rate(connection.download.saturating_sub(previous.connection.download)),
                    rate(connection.upload.saturating_sub(previous.connection.upload)),
                )
            }
            _ => (0, 0),
        };
        let connection = match previous {
            Some(previous) if previous.connection == connection => Arc::clone(&previous.connection),
            _ => connection,
        };
        Self {
            connection,
            down,
            up,
            started,
        }
    }

    fn start_key(&self) -> i64 {
        self.started.unwrap_or_default()
    }

    fn process(&self) -> &str {
        let meta = &self.connection.metadata;
        if meta.process.is_empty() {
            &meta.process_path
        } else {
            &meta.process
        }
    }

    fn destination(&self) -> &str {
        let meta = &self.connection.metadata;
        if meta.destination_ip.is_empty() {
            &meta.remote_destination
        } else {
            &meta.destination_ip
        }
    }

    fn host(&self) -> &str {
        let metadata = &self.connection.metadata;
        if !metadata.host.trim().is_empty() {
            &metadata.host
        } else if !metadata.sniff_host.trim().is_empty() {
            &metadata.sniff_host
        } else {
            self.destination()
        }
    }

    fn matches(&self, filter: &Filter) -> bool {
        if matches!(filter, Filter::All) {
            return true;
        }
        let c = &self.connection;
        let m = &c.metadata;
        [
            m.host.as_str(),
            &m.sniff_host,
            &m.source_ip,
            &m.destination_ip,
            &m.remote_destination,
            &m.source_port,
            &m.destination_port,
            &m.process,
            &m.process_path,
            m.network.as_str(),
            m.connection_type.as_str(),
            &c.rule,
            &c.rule_payload,
            &c.id,
        ]
        .into_iter()
        .chain(c.chains.iter().map(String::as_str))
        .any(|value| filter.matches(value))
    }
}

#[derive(Default)]
struct Monitor {
    active: Vec<Transfer>,
    closed: VecDeque<Transfer>,
    last: Option<Instant>,
    totals: (u64, u64),
}

impl Monitor {
    /// Returns whether membership, order, or searchable/sortable metadata changed.
    fn push(&mut self, frame: &Frame, now: Instant) -> bool {
        let seconds = self
            .last
            .replace(now)
            .map(|start| now.saturating_duration_since(start).as_secs_f64().max(0.05));
        self.totals = (frame.download_total, frame.upload_total);
        let next = &frame.connections;
        if next.len() == self.active.len()
            && next
                .iter()
                .zip(&self.active)
                .all(|(new, old)| new.id == old.connection.id && new.start == old.connection.start)
        {
            let mut changed = false;
            for (old, new) in self.active.iter_mut().zip(next) {
                changed |= old.connection.metadata != new.metadata
                    || old.connection.chains != new.chains
                    || old.connection.rule != new.rule
                    || old.connection.rule_payload != new.rule_payload;
                *old = Transfer::received(Arc::clone(new), Some(old), seconds);
            }
            return changed;
        }
        let previous = std::mem::take(&mut self.active);
        let mut old: HashMap<_, _> = previous
            .iter()
            .map(|entry| (entry.connection.id.as_str(), entry))
            .collect();
        self.active.reserve(next.len());
        for connection in next {
            let id = connection.id.as_str();
            let prev = if old
                .get(id)
                .is_some_and(|prev| prev.connection.start == connection.start)
            {
                old.remove(id)
            } else {
                None
            };
            self.active
                .push(Transfer::received(Arc::clone(connection), prev, seconds));
        }
        if !old.is_empty() {
            for item in previous.iter().filter(|p| old.contains_key(p.connection.id.as_str())) {
                if self.closed.len() >= CLOSED_LIMIT {
                    self.closed.pop_front();
                }
                self.closed.push_back(item.clone());
            }
        }
        true
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Recent,
    Download,
    Upload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
enum Field {
    Host,
    Downloaded,
    Uploaded,
    Process,
    Route,
    Rule,
    Down,
    Up,
    Network,
    Source,
    Destination,
    Start,
}

impl Field {
    const ALL: [Self; 12] = [
        Self::Host,
        Self::Downloaded,
        Self::Uploaded,
        Self::Down,
        Self::Up,
        Self::Route,
        Self::Rule,
        Self::Process,
        Self::Start,
        Self::Source,
        Self::Destination,
        Self::Network,
    ];

    const fn traffic(self) -> bool {
        matches!(self, Self::Downloaded | Self::Uploaded | Self::Down | Self::Up)
    }

    fn compare(self, a: &Transfer, b: &Transfer) -> std::cmp::Ordering {
        let (x, y) = (&a.connection, &b.connection);
        let (m, n) = (&x.metadata, &y.metadata);
        match self {
            Self::Host => (a.host(), &m.destination_port).cmp(&(b.host(), &n.destination_port)),
            Self::Downloaded => x.download.cmp(&y.download),
            Self::Uploaded => x.upload.cmp(&y.upload),
            Self::Down => a.down.cmp(&b.down),
            Self::Up => a.up.cmp(&b.up),
            Self::Route => x.chains.iter().rev().cmp(y.chains.iter().rev()),
            Self::Rule => (&x.rule, &x.rule_payload).cmp(&(&y.rule, &y.rule_payload)),
            Self::Process => a.process().cmp(b.process()),
            Self::Network => {
                (m.network.as_str(), m.connection_type.as_str()).cmp(&(n.network.as_str(), n.connection_type.as_str()))
            }
            Self::Start => a.start_key().cmp(&b.start_key()),
            Self::Source => (&m.source_ip, &m.source_port).cmp(&(&n.source_ip, &n.source_port)),
            Self::Destination => (a.destination(), &m.destination_port).cmp(&(b.destination(), &n.destination_port)),
        }
    }

    fn label(self) -> gpui::SharedString {
        match self {
            Self::Host => t!("connections.components.fields.host"),
            Self::Downloaded => t!("shared.labels.downloaded"),
            Self::Uploaded => t!("shared.labels.uploaded"),
            Self::Process => t!("connections.components.fields.process"),
            Self::Route => t!("connections.components.fields.chains"),
            Self::Rule => t!("connections.components.fields.rule"),
            Self::Down => t!("connections.components.fields.dlSpeed"),
            Self::Up => t!("connections.components.fields.ulSpeed"),
            Self::Network => t!("connections.components.fields.type"),
            Self::Source => t!("connections.components.fields.source"),
            Self::Destination => t!("connections.components.fields.destination"),
            Self::Start => t!("connections.components.fields.time"),
        }
    }

    fn text(self, transfer: &Transfer) -> String {
        let c = &transfer.connection;
        let m = &c.metadata;
        match self {
            Self::Host => address(transfer.host(), &m.destination_port),
            Self::Downloaded => format::bytes(c.download),
            Self::Uploaded => format::bytes(c.upload),
            Self::Process => transfer.process().to_owned(),
            Self::Route => c
                .chains
                .iter()
                .rev()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" › "),
            Self::Rule => {
                if c.rule_payload.is_empty() {
                    c.rule.clone()
                } else {
                    format!("{} · {}", c.rule, c.rule_payload)
                }
            }
            Self::Down => format::speed(transfer.down),
            Self::Up => format::speed(transfer.up),
            Self::Network => format!("{} · {}", m.network.as_str().to_uppercase(), m.connection_type.as_str()),
            Self::Source => address(&m.source_ip, &m.source_port),
            Self::Destination => address(transfer.destination(), &m.destination_port),
            Self::Start => transfer
                .started
                .and_then(chrono::DateTime::from_timestamp_micros)
                .map_or_else(
                    || c.start.clone(),
                    |time| time.with_timezone(&chrono::Local).format("%H:%M:%S").to_string(),
                ),
        }
    }
}

fn close_label() -> gpui::SharedString {
    t!("connections.components.actions.closeConnection")
}

fn address(ip: &str, port: &str) -> String {
    if ip.is_empty() {
        return "—".to_string();
    }
    if port.is_empty() {
        return ip.to_string();
    }
    if ip.contains(':') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Active,
    Closed,
    Usage,
}

pub(super) struct Connections {
    proxy_source: super::ProxySource,
    monitor: Monitor,
    search: Entity<Search>,
    filter: Filter,
    tab: Tab,
    history: history::History,
    detailed: Option<Transfer>,
    editing: Option<Entity<QuickRule>>,
    network: &'static str,
    sort: Sort,
    visible: Vec<usize>,
    stream: Option<Task<()>>,
    table: bool,
    grid: Entity<TableState<Grid>>,
    manage: bool,
    confirm_close: bool,
    closing_all: bool,
    closing: HashSet<String>,
    running: bool,
}

impl Connections {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detailed.is_none() && self.editing.is_none() {
            self.search.update(cx, |search, cx| search.focus(window, cx));
        }
    }

    pub(super) fn new(proxy_source: super::ProxySource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Search::new(window, cx));
        cx.subscribe(&search, |view, _, filter: &Filter, cx| {
            view.filter = filter.clone();
            view.rebuild(cx);
        })
        .detach();
        let grid = Grid::new(cx.weak_entity(), cx);
        let grid = cx.new(|cx| {
            TableState::new(grid, window, cx)
                .row_header(false)
                .col_selectable(false)
                .loop_selection(false)
        });
        cx.subscribe(&grid, Grid::event).detach();
        Self {
            proxy_source,
            monitor: Monitor::default(),
            search,
            filter: Filter::All,
            tab: Tab::Active,
            history: history::History::default(),
            detailed: None,
            editing: None,
            network: "all",
            sort: Sort::Recent,
            visible: Vec::new(),
            stream: None,
            table: TABLE_VIEW.get(cx).unwrap_or(true),
            grid,
            manage: false,
            confirm_close: false,
            closing_all: false,
            closing: HashSet::new(),
            running: false,
        }
    }

    pub(super) fn start(&mut self, snapshot: &super::Snapshot, cx: &mut Context<Self>) {
        self.history.enabled = snapshot.verge.enable_traffic_history.unwrap_or(false);
        if self.tab == Tab::Usage {
            self.start_history(cx);
            cx.notify();
        }
        if !snapshot.running() {
            self.stream = None;
            if self.running {
                self.monitor.push(&Frame::default(), Instant::now());
            }
            self.running = false;
            self.rebuild(cx);
            return;
        }
        self.running = true;
        if self.stream.is_some() {
            return;
        }
        self.monitor.last = None;
        self.stream = Some(subscribe_connections(cx, |this, frame, cx| {
            let changed = this.monitor.push(frame, frame.received_at);
            if let Some(detail) = &mut this.detailed
                && let Some(live) =
                    this.monitor.active.iter().find(|t| {
                        t.connection.id == detail.connection.id && t.connection.start == detail.connection.start
                    })
            {
                detail.clone_from(live);
            }
            if this.tab == Tab::Usage {
                if changed {
                    cx.notify();
                }
            } else if changed || (this.tab == Tab::Active && this.sorting(cx).0.traffic()) {
                this.rebuild(cx);
            } else {
                if this.table && this.tab == Tab::Active {
                    this.grid.update(cx, |_, cx| cx.notify());
                }
                cx.notify();
            }
        }));
    }

    pub(super) fn stop(&mut self) {
        self.history.stop();
        self.stream = None;
    }

    fn item(&self, index: usize) -> Option<&Transfer> {
        if self.tab == Tab::Closed {
            self.monitor.closed.get(index)
        } else {
            self.monitor.active.get(index)
        }
    }

    fn row(&self, index: usize) -> Option<&Transfer> {
        self.item(*self.visible.get(index)?)
    }

    fn sorting(&self, cx: &Context<Self>) -> (Field, bool) {
        if self.table {
            self.grid.read(cx).delegate().sorting().unwrap_or((Field::Start, true))
        } else {
            (
                match self.sort {
                    Sort::Recent => Field::Start,
                    Sort::Download => Field::Down,
                    Sort::Upload => Field::Up,
                },
                true,
            )
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Usage {
            self.refresh_history(cx);
            return;
        }
        let mut visible = std::mem::take(&mut self.visible);
        visible.clear();
        let count = if self.tab == Tab::Closed {
            self.monitor.closed.len()
        } else {
            self.monitor.active.len()
        };
        for i in 0..count {
            if let Some(item) = self.item(i)
                && (self.network == "all" || item.connection.metadata.network.as_str() == self.network)
                && item.matches(&self.filter)
            {
                visible.push(i);
            }
        }
        let (field, descending) = self.sorting(cx);
        visible.sort_unstable_by(|a, b| {
            let (Some(left), Some(right)) = (self.item(*a), self.item(*b)) else {
                return a.cmp(b);
            };
            let order = field.compare(left, right);
            let order = if descending { order.reverse() } else { order };
            order
                .then_with(|| right.start_key().cmp(&left.start_key()))
                .then_with(|| left.connection.id.cmp(&right.connection.id))
        });
        self.visible = visible;
        if self.table {
            self.grid.update(cx, |grid, cx| {
                Grid::update_rows(grid, self.visible.len(), self.tab == Tab::Closed, cx)
            });
        }
        cx.notify();
    }

    fn disconnect(&mut self, id: String, cx: &mut Context<Self>) {
        if self.closing_all || !self.closing.insert(id.clone()) {
            return;
        }
        let request_id = id.clone();
        run(
            cx,
            async move {
                Handle::mihomo().close_connection(&request_id).await?;
                Ok(())
            },
            move |this, result, _| {
                this.closing.remove(&id);
                if let Err(err) = result {
                    error(err);
                }
            },
        );
        cx.notify();
    }

    fn close_all(&mut self, cx: &mut Context<Self>) {
        self.confirm_close = false;
        if self.closing_all {
            return;
        }
        self.closing_all = true;
        run(
            cx,
            async {
                Handle::mihomo().close_all_connections().await?;
                Ok(())
            },
            |view, result, _| {
                view.closing_all = false;
                if let Err(err) = result {
                    error(err);
                }
            },
        );
        cx.notify();
    }

    fn open_rule(&mut self, connection: Arc<Connection>, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.new(|cx| QuickRule::new(connection, self.proxy_source.clone(), window, cx));
        cx.subscribe(&editor, |view, _, _: &Dismiss, cx| {
            view.editing = None;
            view.detailed = None;
            cx.notify();
        })
        .detach();
        self.editing = Some(editor);
        cx.notify();
    }

    fn detail(&self, transfer: &Transfer, cx: &Context<Self>) -> Div {
        let c = &transfer.connection;
        let id = c.id.clone();
        let rule_target = Arc::clone(c);
        let open = self
            .monitor
            .active
            .iter()
            .any(|entry| entry.connection.id == id && entry.connection.start == c.start);
        let fields = [
            (Field::Host.label(), Field::Host.text(transfer)),
            (
                t!("connections.components.fields.sniffHost"),
                if c.metadata.sniff_host == c.metadata.host {
                    String::new()
                } else {
                    c.metadata.sniff_host.clone()
                },
            ),
            (Field::Network.label(), Field::Network.text(transfer)),
            (Field::Source.label(), Field::Source.text(transfer)),
            (Field::Destination.label(), Field::Destination.text(transfer)),
            ("Remote".into(), c.metadata.remote_destination.clone()),
            (Field::Process.label(), c.metadata.process.clone()),
            ("Path".into(), c.metadata.process_path.clone()),
            (Field::Route.label(), Field::Route.text(transfer)),
            (Field::Rule.label(), Field::Rule.text(transfer)),
            ("DNS".into(), c.metadata.dns_mode.as_str().to_owned()),
            ("Inbound".into(), c.metadata.inbound_name.clone()),
            (t!("shared.labels.downloaded"), format::bytes(c.download)),
            (t!("shared.labels.uploaded"), format::bytes(c.upload)),
            (Field::Start.label(), c.start.clone()),
            ("ID".into(), id.clone()),
        ];
        let back = button("back", t!("shared.actions.close")).on_click(cx.listener(|view, _, _, cx| {
            view.detailed = None;
            cx.notify();
        }));
        let body = column()
            .size_full()
            .p(px(12.))
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .child(
                        button("quick-rule", t!("connections.ruleDialog.entry"))
                            .primary()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.open_rule(Arc::clone(&rule_target), window, cx)
                            })),
                    )
                    .when(open, |d| {
                        d.child(
                            button("close-one", close_label())
                                .disabled(self.closing_all || self.closing.contains(&id))
                                .on_click(cx.listener(move |view, _, _, cx| view.disconnect(id.clone(), cx))),
                        )
                    }),
            )
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    card(cx).children(
                        fields
                            .into_iter()
                            .filter(|(_, value)| !value.is_empty())
                            .enumerate()
                            .map(|(i, (label, value))| {
                                let copy = value.clone();
                                row()
                                    .id(("field", i))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .p_2()
                                    .hover(|d| d.bg(cx.theme().muted))
                                    .child(muted(label, cx).w(px(148.)).flex_shrink_0())
                                    .child(div().flex_1().min_w_0().child(crate::ui::kit::name(value)))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                        notice("Copied");
                                    })
                            }),
                    ),
                ),
            );
        page(transfer.host().to_owned(), back, body, cx)
    }

    fn toolbar(&self, width: f32, cx: &Context<Self>) -> Div {
        let totals = self.monitor.totals;
        let compact = width < 1000.;
        let total = |name: gpui::SharedString, symbol, value, color| {
            row()
                .gap(px(5.))
                .text_size(px(style::TEXT_MD))
                .text_color(color)
                .flex_shrink_0()
                .child(material(symbol, 16., color))
                .when(!compact, |r| r.child(name))
                .child(format::traffic(value))
        };
        row()
            .gap(px(if compact { 8. } else { 16. }))
            .when(width >= 625., |d| {
                d.child(total(
                    t!("shared.labels.downloaded"),
                    "ArrowDownwardRounded",
                    totals.0,
                    cx.theme().primary,
                ))
                .child(total(
                    t!("shared.labels.uploaded"),
                    "ArrowUpwardRounded",
                    totals.1,
                    cx.theme().secondary,
                ))
            })
            .child(
                icon_button(
                    "toggle-table",
                    if self.table {
                        "TableRowsRounded"
                    } else {
                        "TableChartRounded"
                    },
                    if self.table {
                        t!("shared.actions.listView")
                    } else {
                        t!("shared.actions.tableView")
                    },
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.table = !view.table;
                    TABLE_VIEW.set(&view.table, cx);
                    view.manage = false;
                    view.rebuild(cx);
                })),
            )
            .child(
                button("close-all", t!("shared.actions.closeAll").to_uppercase())
                    .primary()
                    .rounded(px(4.))
                    .h(px(31.))
                    .min_w(px(86.))
                    .text_size(px(style::TEXT_MD))
                    .disabled(self.closing_all || self.monitor.active.is_empty())
                    .on_click(cx.listener(|view, _, _, cx| {
                        if !view.monitor.active.is_empty() {
                            view.confirm_close = true;
                            cx.notify();
                        }
                    })),
            )
    }

    fn filter_bar(&self, cx: &Context<Self>) -> Div {
        let active = self.monitor.active.len();
        let closed = self.monitor.closed.len();
        let handle = cx.weak_entity();
        let network = self.network;
        let network_label = |value: &str| {
            if value == "all" {
                "All".into()
            } else {
                value.to_ascii_uppercase()
            }
        };
        let picker = |id, title: String| {
            Button::new(id)
                .ghost()
                .h(px(34.))
                .px(px(8.))
                .border_1()
                .border_color(cx.theme().input)
                .rounded(px(4.))
                .bg(cx.theme().background)
                .child(
                    row()
                        .flex_1()
                        .justify_between()
                        .text_size(px(14.))
                        .child(title)
                        .child(material("ArrowDropDown", 24., cx.theme().muted_foreground)),
                )
        };
        let protocol = picker("network-select", network_label(network))
            .w(px(80.))
            .dropdown_menu(move |mut menu, _, _| {
                for name in ["all", "tcp", "udp"] {
                    let handle = handle.clone();
                    menu = menu.item(
                        PopupMenuItem::new(network_label(name))
                            .checked(name == network)
                            .on_click(move |_, _, cx| {
                                let _ = handle.update(cx, |view, cx| {
                                    view.network = name;
                                    view.rebuild(cx);
                                });
                            }),
                    );
                }
                menu
            });
        let sort_label = |sort| match sort {
            Sort::Recent => t!("connections.components.order.default"),
            Sort::Download => t!("connections.components.order.downloadSpeed"),
            Sort::Upload => t!("connections.components.order.uploadSpeed"),
        };
        let handle = cx.weak_entity();
        let sort = self.sort;
        let order = picker("sort-select", sort_label(sort).to_string()).dropdown_menu(move |mut menu, _, _| {
            for choice in [Sort::Recent, Sort::Download, Sort::Upload] {
                let handle = handle.clone();
                menu = menu.item(PopupMenuItem::new(sort_label(choice)).checked(choice == sort).on_click(
                    move |_, _, cx| {
                        let _ = handle.update(cx, |view, cx| {
                            view.sort = choice;
                            view.rebuild(cx);
                        });
                    },
                ));
            }
            menu
        });
        let usage = self.tab == Tab::Usage;
        let tabs = row()
            .min_w_0()
            .max_w_full()
            .flex_wrap()
            .gap_0()
            .mr(px(8.))
            .rounded(px(4.))
            .overflow_hidden()
            .children(
                [
                    (
                        Tab::Active,
                        format!("{} {active}", t!("connections.components.actions.active")),
                    ),
                    (
                        Tab::Closed,
                        format!("{} {closed}", t!("connections.components.actions.closed")),
                    ),
                    (Tab::Usage, t!("connections.usage.title").to_string()),
                ]
                .into_iter()
                .map(|(tab, title)| {
                    button(("connections-tab", tab as usize), title.to_uppercase())
                        .when_else(
                            self.tab == tab,
                            |b| b.primary(),
                            |b| {
                                b.ghost()
                                    .border_1()
                                    .border_color(cx.theme().primary.opacity(0.5))
                                    .text_color(cx.theme().primary)
                            },
                        )
                        .rounded(px(0.))
                        .h(px(30.))
                        .text_size(px(style::TEXT_MD))
                        .px(px(10.))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.tab = tab;
                            view.confirm_close = false;
                            view.manage = false;
                            if tab == Tab::Usage {
                                view.start_history(cx);
                            } else {
                                view.history.stop();
                                view.rebuild(cx);
                            }
                            cx.notify();
                        }))
                }),
            );
        row()
            .w_full()
            .pt(px(8.))
            .pb(px(4.))
            .px(px(10.))
            .gap(px(8.))
            .flex_wrap()
            .flex_shrink_0()
            .child(tabs)
            .when(!usage && !self.table, |d| d.child(order))
            .when(!usage, |d| d.child(protocol))
            .child(div().min_w(px(170.)).flex_1().child(self.search.clone()))
            .when(!usage && self.table, |d| {
                d.child(
                    icon_button(
                        "columns",
                        "ViewColumnRounded",
                        t!("connections.components.columnManager.title"),
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.manage = !view.manage;
                        cx.notify();
                    })),
                )
            })
    }

    fn columns(&self, cx: &Context<Self>) -> Div {
        row()
            .flex_wrap()
            .p_2()
            .gap_1()
            .bg(cx.theme().background)
            .children(
                self.grid
                    .read(cx)
                    .delegate()
                    .choices()
                    .enumerate()
                    .map(|(i, (field, visible))| {
                        button(("col", i), field.label())
                            .when_else(visible, |b| b.primary(), |b| b.ghost())
                            .on_click(cx.listener(move |view, _, _, cx| view.toggle_column(Some(field), cx)))
                    }),
            )
            .child(
                button("reset-columns", t!("shared.actions.resetToDefault"))
                    .ghost()
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_column(None, cx))),
            )
    }

    fn toggle_column(&mut self, field: Option<Field>, cx: &mut Context<Self>) {
        self.grid.update(cx, |state, cx| Grid::toggle(state, field, cx));
        self.rebuild(cx);
    }

    fn line(&self, n: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let item = self.item(*self.visible.get(n)?)?;
        let id = item.connection.id.clone();
        let c = &item.connection;
        let selection = item.clone();
        let hover = cx.theme().muted;
        let body = row()
            .flex_1()
            .min_w_0()
            .child(
                column()
                    .gap_0()
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .child(div().truncate().child(Field::Host.text(item)))
                            .child(muted(c.metadata.network.as_str().to_uppercase(), cx)),
                    )
                    .child(muted(format!("{}  ·  {}", item.process(), Field::Rule.text(item)), cx).truncate()),
            )
            .child(muted(Field::Route.text(item), cx).flex_1().min_w_0().truncate())
            .child(
                column()
                    .gap_0()
                    .w(px(108.))
                    .child(
                        div()
                            .text_color(cx.theme().primary)
                            .child(format!("↓ {}", format::speed(item.down))),
                    )
                    .child(muted(format!("↑ {}", format::speed(item.up)), cx)),
            );
        Some(
            row()
                .id(("connection", n))
                .w_full()
                .h(px(58.))
                .px_3()
                .border_b_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .child(body)
                .when(self.tab == Tab::Active, |d| {
                    d.child(
                        button(("disconnect", n), "×")
                            .ghost()
                            .tooltip(close_label())
                            .disabled(self.closing_all || self.closing.contains(&id))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.disconnect(id.clone(), cx);
                            })),
                    )
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.detailed = Some(selection.clone());
                    cx.notify();
                }))
                .into_any_element(),
        )
    }
}

impl Render for Connections {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(editor) = &self.editing {
            return editor.clone().into_any_element();
        }
        if let Some(detail) = &self.detailed {
            return self.detail(detail, cx).into_any_element();
        }
        if self.tab == Tab::Usage {
            return page(
                t!("connections.page.title"),
                div(),
                column()
                    .size_full()
                    .gap_0()
                    .child(self.filter_bar(cx))
                    .child(self.history_view(cx)),
                cx,
            )
            .into_any_element();
        }
        let count = self.visible.len();
        let body = column()
            .size_full()
            .gap_0()
            .relative()
            .child(self.filter_bar(cx))
            .when(self.confirm_close, |d| {
                d.child(
                    row()
                        .justify_end()
                        .child(muted("Disconnect all active connections?", cx))
                        .child(
                            button("cancel-close", t!("shared.actions.cancel")).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.confirm_close = false;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            button("confirm-close", t!("shared.actions.confirm"))
                                .danger()
                                .on_click(cx.listener(|view, _, _, cx| view.close_all(cx))),
                        ),
                )
            })
            .when(self.manage, |d| d.child(self.columns(cx)))
            .child(
                column()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .gap_0()
                    .when(count == 0, |d| d.child(empty(cx)))
                    .when(count > 0 && self.table, |d| {
                        d.child(
                            DataTable::new(&self.grid)
                                .accessibility_label(t!("connections.page.title"))
                                .bordered(false)
                                .header_row_height(px(36.)),
                        )
                    })
                    .when(count > 0 && !self.table, |d| {
                        d.child(
                            uniform_list(
                                "connections",
                                count,
                                cx.processor(|view, range: Range<usize>, _, cx| {
                                    range.filter_map(|i| view.line(i, cx)).collect()
                                }),
                            )
                            .flex_1()
                            .w_full(),
                        )
                    }),
            )
            .when(self.tab == Tab::Closed && count > 0, |d| {
                d.child(div().absolute().bottom_4().right_4().child(
                    icon_button("clear-closed", "DeleteForeverRounded", t!("shared.actions.clear"), cx).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.monitor.closed.clear();
                            view.rebuild(cx);
                        }),
                    ),
                ))
            });
        page(
            t!("connections.page.title"),
            self.toolbar(window.viewport_size().width.into(), cx),
            body,
            cx,
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn frame(ids: std::ops::Range<usize>, bytes: u64) -> Frame {
        Frame {
            connections: ids
                .map(|id| {
                    Arc::new(Connection {
                        id: id.to_string(),
                        download: bytes,
                        ..Default::default()
                    })
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn start_uses_the_parsed_time_and_preserves_invalid_values() {
        let transfer = |start: &str| {
            Transfer::received(
                Arc::new(Connection {
                    start: start.to_owned(),
                    ..Default::default()
                }),
                None,
                None,
            )
        };
        let epoch = transfer("1970-01-01T01:00:00+01:00");
        assert_eq!(epoch.start_key(), 0);
        assert_eq!(
            Field::Start.text(&epoch),
            chrono::DateTime::UNIX_EPOCH
                .with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        );
        assert_eq!(Field::Start.text(&transfer("unknown")), "unknown");
    }

    #[test]
    fn sniffed_host_is_a_display_fallback_and_always_searchable() {
        let mut connection = Connection::default();
        connection.metadata.sniff_host = "sniffed.example.org".into();
        connection.metadata.destination_ip = "192.0.2.1".into();
        let mut item = Transfer::received(Arc::new(connection), None, None);
        assert_eq!(item.host(), "sniffed.example.org");
        Arc::get_mut(&mut item.connection).unwrap().metadata.host = "explicit.example.org".into();
        assert_eq!(item.host(), "explicit.example.org");
        assert!(item.matches(&Filter::plain("sniffed", false)));
    }

    #[test]
    fn follows_ids_across_reordering_and_bounds_closed_history() {
        let mut monitor = Monitor::default();
        let now = Instant::now();
        monitor.push(&frame(0..504, 30), now);
        monitor.push(&frame(503..505, 80), now + Duration::from_secs(2));
        assert_eq!(monitor.active[0].down, 25);
        assert_eq!(monitor.active[1].down, 0);
        assert_eq!(monitor.closed.len(), CLOSED_LIMIT);
        monitor.push(&frame(503..504, 1), now + Duration::from_secs(3));
        assert_eq!(monitor.active[0].down, 0);
        assert_eq!(
            monitor.closed.back().map(|item| item.connection.id.as_str()),
            Some("504")
        );
    }
}
