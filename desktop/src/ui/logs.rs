use super::{
    kit::{button, column, empty, icon_button, material, muted, notice, page, row, run, tr},
    search::{Filter, Search},
    state::Preference,
    streams::receive,
};
use crate::cmd;
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Task,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::{
    ActiveTheme as _,
    button::ButtonVariants as _,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use std::{collections::VecDeque, ops::Range, time::Duration};

const MAX_LOGS: usize = 1000;
const LOG_ORDER: Preference<bool> = Preference::new("logs.newestFirst");
const LOG_LEVEL: Preference<String> = Preference::new("logs.level");
const LEVELS: [(&str, &str); 5] = [
    ("all", "ALL"),
    ("debug", "DEBUG"),
    ("info", "INFO"),
    ("warn", "WARNING"),
    ("err", "ERROR"),
];

#[derive(PartialEq, Eq)]
struct Entry {
    time: String,
    level: String,
    text: String,
}

impl Entry {
    fn snapshot(raw: String) -> Self {
        let level = raw
            .split_once("level=")
            .and_then(|(_, tail)| tail.split_whitespace().next())
            .unwrap_or("info")
            .to_ascii_lowercase();
        let text = raw
            .split_once("msg=")
            .map_or_else(|| raw.clone(), |(_, msg)| msg.trim_matches('"').to_string());
        let time = raw
            .split_once("time=\"")
            .and_then(|(_, tail)| tail.split_once('"'))
            .map(|(time, _)| time)
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
            .map_or_default(|time| time.with_timezone(&chrono::Local).format("%H:%M:%S").to_string());
        Self { time, level, text }
    }

    fn matches(&self, level: &str, filter: &Filter) -> bool {
        (level == "all" || self.level.starts_with(level))
            && (filter.matches(&self.text) || filter.matches(&self.time) || filter.matches(&self.level))
    }
}

pub(super) struct Logs {
    entries: VecDeque<Entry>,
    visible: VecDeque<usize>,
    first: usize,
    search: Entity<Search>,
    filter: Filter,
    level: &'static str,
    paused: bool,
    newest: bool,
    running: bool,
    history_loaded: bool,
    generation: u64,
    stream: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    wheel: super::wheel::Wheel,
}

impl Logs {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Search::new(window, cx));
        cx.subscribe(&search, |view, _, filter: &Filter, cx| {
            view.filter = filter.clone();
            view.rebuild(cx);
        })
        .detach();
        let saved_level = LOG_LEVEL.get(cx);
        let level = LEVELS
            .iter()
            .find(|(name, _)| Some(*name) == saved_level.as_deref())
            .map_or("all", |&(name, _)| name);
        Self {
            entries: VecDeque::with_capacity(MAX_LOGS),
            visible: VecDeque::new(),
            first: 0,
            search,
            filter: Filter::All,
            level,
            paused: false,
            newest: LOG_ORDER.get(cx).unwrap_or(false),
            running: false,
            history_loaded: false,
            generation: 0,
            stream: None,
            scroll: UniformListScrollHandle::new(),
            wheel: Default::default(),
        }
    }

    pub(super) fn stop(&mut self) {
        self.stream = None;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn start(&mut self, running: bool, cx: &mut Context<Self>) {
        self.running = running;
        if self.paused || !running {
            self.stop();
            self.rebuild(cx);
            return;
        }
        if self.stream.is_some() {
            return;
        }
        self.rebuild(cx);
        if !self.history_loaded {
            let generation = self.generation;
            run(
                cx,
                async {
                    let lines = cmd::get_clash_logs().await?;
                    Ok(lines
                        .into_iter()
                        .rev()
                        .take(MAX_LOGS)
                        .map(Entry::snapshot)
                        .collect::<Vec<_>>())
                },
                move |view, result, cx| {
                    if generation != view.generation {
                        return;
                    }
                    if let Ok(lines) = result {
                        view.history_loaded = true;
                        // A live frame may have arrived before the history read. Keep both
                        // and avoid repeating the overlap at the snapshot boundary.
                        let overlap = (0..=lines.len().min(view.entries.len()))
                            .rev()
                            .find(|&n| lines[..n].iter().rev().eq(view.entries.iter().take(n)))
                            .unwrap_or_default();
                        for entry in lines.into_iter().skip(overlap).take(MAX_LOGS - view.entries.len()) {
                            view.entries.push_front(entry);
                        }
                        view.rebuild(cx);
                    }
                },
            );
        }
        let lines = receive(
            "/logs?level=debug",
            MAX_LOGS,
            |data: clash_verge_mihomo::models::Log| {
                Some(Entry {
                    time: chrono::Local::now().format("%H:%M:%S").to_string(),
                    level: data.log_type.to_ascii_lowercase(),
                    text: data.payload,
                })
            },
        );
        self.stream = Some(cx.spawn(async move |this, cx| {
            // One UI update for a burst. While idle no timer or polling task runs.
            while let Ok(first) = lines.recv().await {
                cx.background_executor().timer(Duration::from_millis(32)).await;
                if this
                    .update(cx, |view, cx| {
                        let follow = view.at_edge();
                        view.append(first);
                        for _ in 1..MAX_LOGS {
                            let Ok(entry) = lines.try_recv() else { break };
                            view.append(entry);
                        }
                        if follow {
                            view.follow_tail();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn at_edge(&self) -> bool {
        let scroll = self.scroll.0.borrow().base_handle.clone();
        if self.newest {
            scroll.offset().y >= px(-20.)
        } else {
            scroll.max_offset().y + scroll.offset().y <= px(20.)
        }
    }

    fn append(&mut self, entry: Entry) {
        if self.entries.len() == MAX_LOGS {
            self.entries.pop_front();
            if self.visible.front() == Some(&self.first) {
                self.visible.pop_front();
            }
            self.first += 1;
        }
        if entry.matches(self.level, &self.filter) {
            self.visible.push_back(self.first + self.entries.len());
        }
        self.entries.push_back(entry);
    }

    fn follow_tail(&self) {
        if self.visible.is_empty() {
            return;
        }
        if self.newest {
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        } else {
            self.scroll
                .scroll_to_item_strict(self.visible.len() - 1, ScrollStrategy::Bottom);
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.first = 0;
        self.visible.clear();
        self.visible.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.matches(self.level, &self.filter))
                .map(|(i, _)| i),
        );
        self.follow_tail();
        cx.notify();
    }

    fn entry(&self, index: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let position = if self.newest {
            self.visible.len().checked_sub(index + 1)?
        } else {
            index
        };
        let entry = self.entries.get(self.visible.get(position)?.checked_sub(self.first)?)?;
        let color = match entry.level.as_str() {
            "warning" | "warn" => cx.theme().warning,
            "error" | "fatal" => cx.theme().danger,
            "debug" => cx.theme().muted_foreground,
            _ => cx.theme().primary,
        };
        let hover = cx.theme().muted;
        let text = format!("{} [{}] {}", entry.time, entry.level, entry.text);
        let tooltip = text.clone();
        Some(
            row()
                .id(("line", index))
                .w_full()
                .h(px(34.))
                .px_3()
                .gap_3()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(muted(entry.time.clone(), cx).w(px(64.)))
                .child(
                    div()
                        .w(px(64.))
                        .text_size(px(11.))
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(entry.level.to_ascii_uppercase()),
                )
                .child(div().flex_1().min_w_0().truncate().child(entry.text.clone()))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    notice(tr("shared.feedback.notifications.copied", "Log entry copied"));
                })
                .into_any_element(),
        )
    }
}

impl Render for Logs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let levels = LEVELS;
        let count = self.visible.len();
        let selected = self.level;
        let handle = cx.weak_entity();
        let level_label = |level: &str, fallback: &str| {
            let key = if level == "err" { "error" } else { level };
            tr(&format!("shared.filters.logLevels.{key}"), fallback)
        };
        let label = levels
            .iter()
            .find(|(name, _)| *name == selected)
            .map_or_else(|| "ALL".to_owned(), |(key, fallback)| level_label(key, fallback));
        let picker = gpui_component::button::Button::new("level")
            .ghost()
            .w(px(105.))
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
                    .text_size(px(16.))
                    .child(label)
                    .child(material("ArrowDropDown", 24., cx.theme().muted_foreground)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for (level, title) in levels {
                    let handle = handle.clone();
                    menu = menu.item(
                        PopupMenuItem::new(level_label(level, title))
                            .checked(level == selected)
                            .on_click(move |_, _, cx| {
                                let _ = handle.update(cx, |view, cx| {
                                    view.level = level;
                                    LOG_LEVEL.set(&level.to_owned(), cx);
                                    view.rebuild(cx);
                                });
                            }),
                    );
                }
                menu
            });
        let actions = row()
            .gap(px(16.))
            .child(
                icon_button(
                    "pause",
                    if self.paused {
                        "PlayCircleOutlineRounded"
                    } else {
                        "PauseCircleOutlineRounded"
                    },
                    if self.paused {
                        tr("shared.actions.resume", "Resume")
                    } else {
                        tr("shared.actions.pause", "Pause")
                    },
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.paused = !view.paused;
                    view.start(view.running, cx);
                })),
            )
            .child(
                icon_button(
                    "order",
                    "SwapVertRounded",
                    if self.newest {
                        tr("logs.actions.showAscending", "Oldest first")
                    } else {
                        tr("logs.actions.showDescending", "Newest first")
                    },
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.newest = !view.newest;
                    LOG_ORDER.set(&view.newest, cx);
                    view.rebuild(cx);
                })),
            )
            .child(
                button("clear", tr("shared.actions.clear", "Clear").to_uppercase())
                    .primary()
                    .min_w(px(64.))
                    .h(px(31.))
                    .text_size(px(13.))
                    .rounded(px(4.))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.stop();
                        view.history_loaded = true;
                        view.entries.clear();
                        view.start(view.running, cx);
                    })),
            );
        let body = column()
            .size_full()
            .gap_0()
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(52.))
                    .px(px(10.))
                    .gap(px(8.))
                    .child(picker)
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .when_else(
                count == 0,
                |d| d.child(div().flex_1().min_h_0().child(empty(cx))),
                |d| {
                    d.child(
                        uniform_list(
                            "logs",
                            count,
                            cx.processor(|view, range: Range<usize>, _, cx| {
                                range.filter_map(|i| view.entry(i, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .on_scroll(self.wheel.listener(&self.scroll.0.borrow().base_handle, cx))
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    )
                },
            );
        page(tr("logs.page.title", "Logs"), actions, body, cx)
    }
}
