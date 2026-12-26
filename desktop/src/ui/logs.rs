use super::{
    kit::{button, column, empty, error, icon_button, material, notice, page, row, run, scroll_frame},
    locale::t,
    search::{Filter, Search},
    state::Preference,
    streams::receive,
    style,
};
use crate::core::CoreManager;
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Task, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    button::ButtonVariants as _,
    input::{Editor, EditorState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
};
use std::{
    cmp::Ordering,
    collections::{HashSet, VecDeque},
    ops::Range,
    time::Duration,
};

const MAX_LOGS: usize = 1000;
const MAX_BUFFER_BYTES: usize = 2 * 1024 * 1024;
const MAX_PENDING_LOGS: usize = 500;
const MAX_PENDING_BYTES: usize = 1024 * 1024;
const INACTIVE_RETAIN_LOGS: usize = 200;
const MAX_ENTRY_TEXT_BYTES: usize = 8 * 1024;
const ROW_HEIGHT: f32 = 32.0;
const EDGE_TOLERANCE: f32 = 2.0;
const TRUNCATED_SUFFIX: &str = " ... [truncated]";

const LOG_ORDER: Preference<bool> = Preference::new("logs.newestFirst");
const LOG_LEVEL: Preference<String> = Preference::new("logs.level");

const ALL_THRESHOLDS: [LogThreshold; 4] = [
    LogThreshold::All,
    LogThreshold::Info,
    LogThreshold::Warn,
    LogThreshold::Error,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
    Fatal,
}

impl LogLevel {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "debug" => Self::Debug,
            "warn" | "warning" => Self::Warning,
            "err" | "error" => Self::Error,
            "fatal" | "panic" => Self::Fatal,
            _ => Self::Info,
        }
    }

    const fn badge(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
            Self::Fatal => "FATAL",
        }
    }

    fn color(self, theme: &gpui_component::Theme) -> Hsla {
        match self {
            Self::Debug => theme.muted_foreground,
            Self::Info => theme.info,
            Self::Warning => theme.warning,
            Self::Error | Self::Fatal => theme.danger,
        }
    }

    fn badge_text_color(self, theme: &gpui_component::Theme) -> Hsla {
        if !theme.is_dark() && self == Self::Warning {
            theme.foreground
        } else {
            self.color(theme)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogThreshold {
    All,
    Info,
    Warn,
    Error,
}

impl LogThreshold {
    const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Info => 1,
            Self::Warn => 2,
            Self::Error => 3,
        }
    }

    fn from_saved(saved: Option<&str>) -> Self {
        match saved {
            Some("all" | "debug") => Self::All,
            Some("warn" | "warning") => Self::Warn,
            Some("err" | "error") => Self::Error,
            _ => Self::Info,
        }
    }

    const fn pref_key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "err",
        }
    }

    const fn endpoint(self) -> &'static str {
        match self {
            Self::All => "/logs?level=debug",
            Self::Info => "/logs?level=info",
            Self::Warn => "/logs?level=warning",
            Self::Error => "/logs?level=error",
        }
    }

    const fn includes(self, level: LogLevel) -> bool {
        match self {
            Self::All => true,
            Self::Info => (level as u8) >= (LogLevel::Info as u8),
            Self::Warn => (level as u8) >= (LogLevel::Warning as u8),
            Self::Error => (level as u8) >= (LogLevel::Error as u8),
        }
    }

    fn label(self) -> SharedString {
        match self {
            Self::All => t!("shared.filters.logLevels.all"),
            Self::Info => format!("{}+", t!("shared.filters.logLevels.info")).into(),
            Self::Warn => format!("{}+", t!("shared.filters.logLevels.warn")).into(),
            Self::Error => format!("{}+", t!("shared.filters.logLevels.error")).into(),
        }
    }
}

fn truncate_utf8(text: &str, max_bytes: usize) -> SharedString {
    if text.len() <= max_bytes {
        return text.to_owned().into();
    }
    let budget = max_bytes.saturating_sub(TRUNCATED_SUFFIX.len());
    let mut end = budget;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + TRUNCATED_SUFFIX.len());
    out.push_str(&text[..end]);
    out.push_str(TRUNCATED_SUFFIX);
    out.into()
}

/// The message as one line, since a line break would draw over the next row.
/// Byte offsets stay the same, so search matches in `text` still apply.
fn single_line(text: &SharedString) -> SharedString {
    if text.contains(['\r', '\n']) {
        text.replace(['\r', '\n'], " ").into()
    } else {
        text.clone()
    }
}

fn parse_logfmt_fields(raw: &str) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let mut time = None;
    let mut level = None;
    let mut msg = None;
    let mut rest = raw.trim_start();
    let mut parsed_any = false;

    while !rest.is_empty() {
        let eq = rest.find('=')?;
        let key = &rest[..eq];
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return None;
        }
        let after_eq = &rest[eq + 1..];
        let (value, tail) = if let Some(quoted) = after_eq.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = quoted.char_indices();
            let mut closed = None;
            while let Some((idx, ch)) = chars.next() {
                match ch {
                    '\\' => {
                        if let Some((_, esc)) = chars.next() {
                            match esc {
                                'n' => out.push('\n'),
                                'r' => out.push('\r'),
                                't' => out.push('\t'),
                                '"' => out.push('"'),
                                '\\' => out.push('\\'),
                                other => {
                                    out.push('\\');
                                    out.push(other);
                                }
                            }
                        } else {
                            out.push('\\');
                        }
                    }
                    '"' => {
                        closed = Some(idx + 1);
                        break;
                    }
                    other => out.push(other),
                }
            }
            let end = closed?;
            (out, &quoted[end..])
        } else {
            let end = after_eq.find(char::is_whitespace).unwrap_or(after_eq.len());
            (after_eq[..end].to_owned(), &after_eq[end..])
        };

        parsed_any = true;
        match key {
            "time" => time = Some(value),
            "level" => level = Some(value),
            "msg" => msg = Some(value),
            _ => {}
        }
        rest = tail.trim_start();
    }

    (parsed_any && msg.is_some() && (time.is_some() || level.is_some())).then_some((time, level, msg))
}

fn infer_plain_level(raw: &str) -> LogLevel {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("fatal") || lower.contains("panic") {
        LogLevel::Fatal
    } else if lower.contains("error") || lower.contains("failed") {
        LogLevel::Error
    } else {
        LogLevel::Info
    }
}

fn format_local_times(raw: &str) -> (SharedString, SharedString) {
    chrono::DateTime::parse_from_rfc3339(raw).map_or_else(
        |_| (SharedString::from(""), SharedString::from("")),
        |dt| {
            let local = dt.with_timezone(&chrono::Local);
            (
                local.format("%H:%M:%S").to_string().into(),
                local.format("%Y-%m-%d %H:%M:%S").to_string().into(),
            )
        },
    )
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    id: u64,
    time: SharedString,
    full_time: SharedString,
    level: LogLevel,
    text: SharedString,
}

impl Entry {
    fn from_live(id: u64, data: phoenix_mihomo::models::Log) -> Self {
        let now = chrono::Local::now();
        Self {
            id,
            time: now.format("%H:%M:%S").to_string().into(),
            full_time: now.format("%Y-%m-%d %H:%M:%S").to_string().into(),
            level: LogLevel::parse(&data.log_type),
            text: truncate_utf8(&data.payload, MAX_ENTRY_TEXT_BYTES),
        }
    }

    fn from_snapshot(id: u64, raw: String) -> Self {
        if let Some((raw_time, raw_level, raw_msg)) = parse_logfmt_fields(&raw) {
            let (time, full_time) = raw_time
                .as_deref()
                .map_or_else(|| (SharedString::from(""), SharedString::from("")), format_local_times);
            let level = raw_level.as_deref().map_or(LogLevel::Info, LogLevel::parse);
            let text = raw_msg.unwrap_or_default();
            return Self {
                id,
                time,
                full_time,
                level,
                text: truncate_utf8(&text, MAX_ENTRY_TEXT_BYTES),
            };
        }
        let level = infer_plain_level(&raw);
        Self {
            id,
            time: "".into(),
            full_time: "".into(),
            level,
            text: truncate_utf8(&raw, MAX_ENTRY_TEXT_BYTES),
        }
    }

    fn byte_len(&self) -> usize {
        self.time.len() + self.full_time.len() + self.text.len()
    }

    fn full_line(&self) -> String {
        if self.time.is_empty() {
            format!("[{}] {}", self.level.badge(), self.text)
        } else {
            format!("{} [{}] {}", self.time, self.level.badge(), self.text)
        }
    }

    fn matches(&self, threshold: LogThreshold, filter: &Filter) -> bool {
        threshold.includes(self.level)
            && (!filter.is_active()
                || filter.matches(&self.text)
                || filter.matches(&self.time)
                || filter.matches(self.level.badge())
                || filter.matches(&self.full_line()))
    }
}

fn compensated_offset(offset_y: f32, newest: bool, added_visible: usize, evicted_visible: usize) -> f32 {
    if newest && added_visible > 0 {
        offset_y - added_visible as f32 * ROW_HEIGHT
    } else if !newest && evicted_visible > 0 {
        (offset_y + evicted_visible as f32 * ROW_HEIGHT).min(0.0)
    } else {
        offset_y
    }
}

/// When the log was cleared, and the newest line it had then: times are only exact to the second.
struct Cleared {
    time: String,
    last: Option<(LogLevel, SharedString)>,
}

impl Cleared {
    /// How many of `lines`, newest first, came after the log was cleared.
    fn lines_since(&self, lines: &[Entry]) -> usize {
        let after = |line: &Entry| match line.full_time.as_ref().cmp(self.time.as_str()) {
            _ if line.full_time.is_empty() => true,
            Ordering::Greater => true,
            Ordering::Equal => !matches!(&self.last, Some((level, text)) if *level == line.level && *text == line.text),
            Ordering::Less => false,
        };
        lines.iter().take_while(|line| after(line)).count()
    }
}

struct LogBuffer {
    entries: VecDeque<Entry>,
    /// Leading entries from before the stream was last opened, which the next history read covers again.
    retained: usize,
    entries_bytes: usize,
    pending: VecDeque<Entry>,
    pending_bytes: usize,
    visible: VecDeque<usize>,
    first: usize,
    next_id: u64,
    counts: [usize; 4],
}

impl LogBuffer {
    const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            retained: 0,
            entries_bytes: 0,
            pending: VecDeque::new(),
            pending_bytes: 0,
            visible: VecDeque::new(),
            first: 0,
            next_id: 1,
            counts: [0; 4],
        }
    }

    const fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    fn add_counts(&mut self, level: LogLevel) {
        for threshold in ALL_THRESHOLDS {
            if threshold.includes(level) {
                self.counts[threshold.index()] += 1;
            }
        }
    }

    fn sub_counts(&mut self, level: LogLevel) {
        for threshold in ALL_THRESHOLDS {
            if threshold.includes(level) {
                self.counts[threshold.index()] = self.counts[threshold.index()].saturating_sub(1);
            }
        }
    }

    fn push_entry(&mut self, mut entry: Entry, threshold: LogThreshold, filter: &Filter) -> (usize, usize) {
        if entry.id == 0 {
            entry.id = self.alloc_id();
        }
        let mut evicted_visible = 0usize;
        let incoming_bytes = entry.byte_len();
        while self.entries.len() >= MAX_LOGS
            || (!self.entries.is_empty() && self.entries_bytes.saturating_add(incoming_bytes) > MAX_BUFFER_BYTES)
        {
            let Some(evicted) = self.entries.pop_front() else {
                break;
            };
            self.entries_bytes = self.entries_bytes.saturating_sub(evicted.byte_len());
            self.sub_counts(evicted.level);
            self.retained = self.retained.saturating_sub(1);
            if self.visible.front() == Some(&self.first) {
                self.visible.pop_front();
                evicted_visible += 1;
            }
            self.first += 1;
        }
        let added_visible = usize::from(entry.matches(threshold, filter));
        if added_visible == 1 {
            self.visible.push_back(self.first + self.entries.len());
        }
        self.entries_bytes = self.entries_bytes.saturating_add(incoming_bytes);
        self.add_counts(entry.level);
        self.entries.push_back(entry);
        (evicted_visible, added_visible)
    }

    fn push_pending(&mut self, mut entry: Entry) {
        if entry.id == 0 {
            entry.id = self.alloc_id();
        }
        let incoming_bytes = entry.byte_len();
        while self.pending.len() >= MAX_PENDING_LOGS
            || (!self.pending.is_empty() && self.pending_bytes.saturating_add(incoming_bytes) > MAX_PENDING_BYTES)
        {
            let Some(evicted) = self.pending.pop_front() else {
                break;
            };
            self.pending_bytes = self.pending_bytes.saturating_sub(evicted.byte_len());
        }
        self.pending_bytes = self.pending_bytes.saturating_add(incoming_bytes);
        self.pending.push_back(entry);
    }

    fn flush_pending(&mut self, threshold: LogThreshold, filter: &Filter) -> (usize, usize) {
        let mut evicted_total = 0usize;
        let mut added_total = 0usize;
        while let Some(entry) = self.pending.pop_front() {
            self.pending_bytes = self.pending_bytes.saturating_sub(entry.byte_len());
            let (evicted, added) = self.push_entry(entry, threshold, filter);
            evicted_total += evicted;
            added_total += added;
        }
        (evicted_total, added_total)
    }

    /// Merge history lines (ordered newest-first) in front of current entries,
    /// matching overlap by `(level, text)` so clock skew never duplicates lines.
    /// Retained entries give way to them, except those from before the history begins.
    fn merge_history(&mut self, lines: Vec<Entry>, threshold: LogThreshold, filter: &Filter) -> usize {
        if lines.is_empty() {
            return 0;
        }
        let retained: Vec<Entry> = self.entries.drain(..self.retained.min(self.entries.len())).collect();
        self.retained = 0;
        self.entries_bytes -= retained.iter().map(Entry::byte_len).sum::<usize>();
        let replaces = !retained.is_empty();
        let begins = lines
            .iter()
            .rev()
            .map(|line| line.full_time.clone())
            .find(|time| !time.is_empty());
        // The history may begin in the middle of a second.
        let first_second: HashSet<_> = lines
            .iter()
            .rev()
            .take_while(|line| line.full_time.is_empty() || Some(&line.full_time) == begins.as_ref())
            .map(|line| (line.level, line.text.clone()))
            .collect();
        let older = retained.into_iter().rev().filter(|entry| {
            begins.as_ref().is_some_and(|begins| {
                !entry.full_time.is_empty()
                    && match entry.full_time.as_ref().cmp(begins.as_ref()) {
                        Ordering::Less => true,
                        Ordering::Equal => !first_second.contains(&(entry.level, entry.text.clone())),
                        Ordering::Greater => false,
                    }
            })
        });
        let max_overlap = lines.len().min(self.entries.len());
        let overlap = (0..=max_overlap)
            .rev()
            .find(|&n| {
                lines[..n].iter().rev().map(|e| (e.level, e.text.as_ref())).eq(self
                    .entries
                    .iter()
                    .take(n)
                    .map(|e| (e.level, e.text.as_ref())))
            })
            .unwrap_or_default();
        let mut inserted = 0usize;
        for mut entry in lines.into_iter().skip(overlap).chain(older) {
            if self.entries.len() >= MAX_LOGS {
                break;
            }
            let size = entry.byte_len();
            if !self.entries.is_empty() && self.entries_bytes.saturating_add(size) > MAX_BUFFER_BYTES {
                break;
            }
            if entry.id == 0 {
                entry.id = self.alloc_id();
            }
            self.entries_bytes = self.entries_bytes.saturating_add(size);
            self.entries.push_front(entry);
            inserted += 1;
        }
        if inserted > 0 || replaces {
            self.refilter(threshold, filter);
        }
        inserted
    }

    fn refilter(&mut self, threshold: LogThreshold, filter: &Filter) {
        self.first = 0;
        self.visible.clear();
        let mut counts = [0; 4];
        for (idx, entry) in self.entries.iter().enumerate() {
            for candidate in ALL_THRESHOLDS {
                if candidate.includes(entry.level) {
                    counts[candidate.index()] += 1;
                }
            }
            if entry.matches(threshold, filter) {
                self.visible.push_back(idx);
            }
        }
        self.counts = counts;
    }

    fn trim_to(&mut self, keep: usize, threshold: LogThreshold, filter: &Filter) {
        while self.entries.len() > keep {
            if let Some(evicted) = self.entries.pop_front() {
                self.entries_bytes = self.entries_bytes.saturating_sub(evicted.byte_len());
            }
        }
        if self.entries.capacity() > keep.saturating_mul(2) {
            self.entries.shrink_to_fit();
        }
        self.refilter(threshold, filter);
        if self.visible.capacity() > keep.saturating_mul(2) {
            self.visible.shrink_to_fit();
        }
    }

    fn last_received(&self) -> Option<&Entry> {
        self.pending.back().or_else(|| self.entries.back())
    }

    fn clear_pending(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.retained = 0;
        self.entries_bytes = 0;
        self.pending.clear();
        self.pending_bytes = 0;
        self.visible.clear();
        self.first = 0;
        self.counts = [0; 4];
    }

    fn release(&mut self) {
        self.clear();
        self.entries.shrink_to_fit();
        self.pending.shrink_to_fit();
        self.visible.shrink_to_fit();
    }

    fn visible_entry(&self, visual_index: usize, newest: bool) -> Option<&Entry> {
        let position = if newest {
            self.visible.len().checked_sub(visual_index + 1)?
        } else {
            visual_index
        };
        let entry_index = self.visible.get(position)?.checked_sub(self.first)?;
        self.entries.get(entry_index)
    }

    fn visual_index_of(&self, id: u64, newest: bool) -> Option<usize> {
        let pos = self.visible.iter().position(|&logical| {
            logical
                .checked_sub(self.first)
                .and_then(|idx| self.entries.get(idx))
                .is_some_and(|entry| entry.id == id)
        })?;
        if newest {
            self.visible.len().checked_sub(pos + 1)
        } else {
            Some(pos)
        }
    }

    /// Every shown line in the order shown.
    fn visible_text(&self, newest: bool) -> String {
        let mut text = String::new();
        for entry in (0..self.visible.len()).filter_map(|index| self.visible_entry(index, newest)) {
            if entry.full_time.is_empty() {
                text.push_str(&entry.full_line());
            } else {
                text.push_str(&format!("{} [{}] {}", entry.full_time, entry.level.badge(), entry.text));
            }
            text.push('\n');
        }
        text
    }

    fn find_by_id(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }
}

pub(super) struct Logs {
    buffer: LogBuffer,
    saving: bool,
    search: Entity<Search>,
    detail_editor: Entity<EditorState>,
    pending_detail_text: Option<String>,
    filter: Filter,
    threshold: LogThreshold,
    stream_threshold: Option<LogThreshold>,
    selected_id: Option<u64>,
    paused: bool,
    newest: bool,
    following: bool,
    unseen: usize,
    running: bool,
    history_loaded: bool,
    /// The core still has the lines from before.
    cleared: Option<Cleared>,
    history_request: u64,
    generation: u64,
    stream: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    wheel: super::wheel::Wheel,
    list_focus: FocusHandle,
}

impl Logs {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Search::new(window, cx));
        cx.subscribe(&search, |view, _, filter: &Filter, cx| {
            view.filter = filter.clone();
            view.filter.highlight_pattern();
            view.buffer.refilter(view.threshold, &view.filter);
            view.unseen = 0;
            cx.notify();
        })
        .detach();
        let detail_editor = cx.new(|cx| EditorState::new(window, cx).line_number(false).soft_wrap(true));
        let threshold = LogThreshold::from_saved(LOG_LEVEL.get(cx).as_deref());
        Self {
            buffer: LogBuffer::new(),
            saving: false,
            search,
            detail_editor,
            pending_detail_text: None,
            filter: Filter::All,
            threshold,
            stream_threshold: None,
            selected_id: None,
            paused: false,
            newest: LOG_ORDER.get(cx).unwrap_or(false),
            following: true,
            unseen: 0,
            running: false,
            history_loaded: false,
            cleared: None,
            history_request: 0,
            generation: 0,
            stream: None,
            scroll: UniformListScrollHandle::new(),
            wheel: Default::default(),
            list_focus: cx.focus_handle(),
        }
    }

    /// Stop live streaming when leaving the tab, retaining a small tail for instant return.
    pub(super) fn stop(&mut self) {
        self.stream = None;
        self.stream_threshold = None;
        self.generation = self.generation.wrapping_add(1);
        self.buffer.clear_pending();
        self.buffer.trim_to(INACTIVE_RETAIN_LOGS, self.threshold, &self.filter);
        self.buffer.retained = self.buffer.entries.len();
        self.history_loaded = false;
        self.unseen = 0;
    }

    /// Drop buffered log memory when the window is hidden to the tray.
    pub(super) fn release_memory(&mut self) {
        self.stream = None;
        self.stream_threshold = None;
        self.generation = self.generation.wrapping_add(1);
        self.buffer.release();
        self.selected_id = None;
        self.pending_detail_text = Some(String::new());
        self.history_loaded = false;
        self.unseen = 0;
    }

    pub(super) fn start(&mut self, running: bool, cx: &mut Context<Self>) {
        if self.running == running
            && (!running || (self.stream.is_some() && self.stream_threshold == Some(self.threshold)))
        {
            return;
        }
        self.running = running;
        if !running {
            self.stream = None;
            self.stream_threshold = None;
            self.generation = self.generation.wrapping_add(1);
            self.buffer.clear_pending();
            cx.notify();
            return;
        }
        if !self.history_loaded {
            self.load_history(cx);
        }
        if self.stream.is_none() || self.stream_threshold != Some(self.threshold) {
            self.start_stream(cx);
        }
    }

    fn load_history(&mut self, cx: &Context<Self>) {
        let generation = self.generation;
        // An earlier request that still runs would add the same lines a second time.
        self.history_request = self.history_request.wrapping_add(1);
        let request = self.history_request;
        run(
            cx,
            async {
                let lines = CoreManager::global().get_clash_logs().await.unwrap_or_default();
                Ok(lines
                    .into_iter()
                    .rev()
                    .take(MAX_LOGS)
                    .map(|raw| Entry::from_snapshot(0, raw))
                    .collect::<Vec<_>>())
            },
            move |view, result, cx| {
                if generation != view.generation || request != view.history_request {
                    return;
                }
                if let Ok(mut lines) = result {
                    view.history_loaded = true;
                    if let Some(cleared) = &view.cleared {
                        lines.truncate(cleared.lines_since(&lines));
                    }
                    let inserted = view.buffer.merge_history(lines, view.threshold, &view.filter);
                    if inserted > 0 && view.following {
                        view.follow_tail();
                    }
                    cx.notify();
                }
            },
        );
    }

    fn start_stream(&mut self, cx: &Context<Self>) {
        let threshold = self.threshold;
        let endpoint = threshold.endpoint();
        self.stream_threshold = Some(threshold);
        let lines = receive(endpoint, MAX_LOGS, |data: phoenix_mihomo::models::Log| {
            Some(Entry::from_live(0, data))
        });
        self.stream = Some(cx.spawn(async move |this, cx| {
            // One UI update for a burst. While idle no timer or polling task runs.
            while let Ok(first) = lines.recv().await {
                cx.background_executor().timer(Duration::from_millis(32)).await;
                if this
                    .update(cx, |view, cx| {
                        if view.paused {
                            view.buffer.push_pending(first);
                            for _ in 1..MAX_PENDING_LOGS {
                                let Ok(entry) = lines.try_recv() else { break };
                                view.buffer.push_pending(entry);
                            }
                            cx.notify();
                            return;
                        }
                        view.sync_following_from_scroll();
                        let (mut evicted_visible, mut added_visible) =
                            view.buffer.push_entry(first, view.threshold, &view.filter);
                        for _ in 1..MAX_LOGS {
                            let Ok(entry) = lines.try_recv() else { break };
                            let (evicted, added) = view.buffer.push_entry(entry, view.threshold, &view.filter);
                            evicted_visible += evicted;
                            added_visible += added;
                        }
                        view.apply_scroll_after_batch(evicted_visible, added_visible);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn at_edge(&self, handle: &gpui::ScrollHandle) -> bool {
        let max_y = handle.max_offset().y;
        if max_y <= px(0.) {
            return true;
        }
        if self.newest {
            handle.offset().y >= px(-EDGE_TOLERANCE)
        } else {
            max_y + handle.offset().y <= px(EDGE_TOLERANCE)
        }
    }

    fn sync_following_from_scroll(&mut self) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let at_edge = self.at_edge(&handle);
        self.following = at_edge;
        if at_edge {
            self.unseen = 0;
        }
    }

    fn apply_scroll_after_batch(&mut self, evicted_visible: usize, added_visible: usize) {
        if self.following {
            self.follow_tail();
            return;
        }
        self.unseen += added_visible;
        let handle = self.scroll.0.borrow().base_handle.clone();
        let offset = handle.offset();
        let next_y = compensated_offset(f32::from(offset.y), self.newest, added_visible, evicted_visible);
        if (next_y - f32::from(offset.y)).abs() > f32::EPSILON {
            handle.set_offset(gpui::point(offset.x, px(next_y)));
        }
    }

    fn follow_tail(&self) {
        if self.buffer.visible.is_empty() {
            return;
        }
        if self.newest {
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        } else {
            self.scroll
                .scroll_to_item_strict(self.buffer.visible.len() - 1, ScrollStrategy::Bottom);
        }
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        self.paused = !self.paused;
        if !self.paused && !self.buffer.pending.is_empty() {
            self.sync_following_from_scroll();
            let (evicted, added) = self.buffer.flush_pending(self.threshold, &self.filter);
            self.apply_scroll_after_batch(evicted, added);
        }
        cx.notify();
    }

    fn set_threshold(&mut self, next: LogThreshold, cx: &mut Context<Self>) {
        if self.threshold == next {
            return;
        }
        let widening = (next.index()) < (self.threshold.index());
        self.threshold = next;
        LOG_LEVEL.set(&next.pref_key().to_owned(), cx);
        self.buffer.refilter(self.threshold, &self.filter);
        self.unseen = 0;
        if self.running {
            if widening {
                self.history_loaded = false;
                self.buffer.retained = self.buffer.entries.len();
                self.load_history(cx);
            }
            self.start_stream(cx);
        }
        cx.notify();
    }

    fn save_shown(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        let text = self.buffer.visible_text(self.newest);
        let name = format!(
            "clash-phoenix-core-{}.log",
            chrono::Local::now().format("%Y-%m-%d-%H%M%S")
        );
        run(
            cx,
            async move {
                let file = rfd::AsyncFileDialog::new()
                    .set_file_name(name)
                    .add_filter("Log", &["log", "txt"])
                    .save_file()
                    .await;
                let Some(file) = file else { return Ok(false) };
                tokio::fs::write(file.path(), text).await?;
                Ok(true)
            },
            |view, result, _| {
                view.saving = false;
                match result {
                    Ok(true) => notice(t!("logs.feedback.saved")),
                    Ok(false) => {}
                    Err(err) => error(err),
                }
            },
        );
        cx.notify();
    }

    fn select_entry(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.selected_id == id {
            self.selected_id = None;
            self.pending_detail_text = Some(String::new());
        } else {
            self.selected_id = id;
            let text = id
                .and_then(|target| self.buffer.find_by_id(target))
                .map_or_default(|entry| entry.text.to_string());
            self.pending_detail_text = Some(text);
        }
        cx.notify();
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.secondary(cx) && !key.modifiers.alt && !key.modifiers.shift && key.key == "c" {
            if self.list_focus.is_focused(window)
                && let Some(entry) = self.selected_id.and_then(|id| self.buffer.find_by_id(id))
            {
                cx.write_to_clipboard(ClipboardItem::new_string(entry.full_line()));
                notice(t!("shared.feedback.notifications.copied"));
                cx.stop_propagation();
            }
            return;
        }
        let count = self.buffer.visible.len();
        match key.key.as_str() {
            "escape" if self.selected_id.is_some() => {
                self.selected_id = None;
                self.pending_detail_text = Some(String::new());
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "down" if count > 0 => {
                let current = self
                    .selected_id
                    .and_then(|id| self.buffer.visual_index_of(id, self.newest));
                let next_idx = match (current, key.key.as_str()) {
                    (Some(i), "up") => i.saturating_sub(1),
                    (Some(i), "down") => (i + 1).min(count - 1),
                    (None, "up") => count - 1,
                    _ => 0,
                };
                if let Some(id) = self.buffer.visible_entry(next_idx, self.newest).map(|e| e.id) {
                    self.selected_id = Some(id);
                    if let Some(entry) = self.buffer.find_by_id(id) {
                        self.pending_detail_text = Some(entry.text.to_string());
                    }
                    self.following = false;
                    self.scroll.scroll_to_item(next_idx, ScrollStrategy::Nearest);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" if count > 0 => {
                self.following = self.newest;
                if self.following {
                    self.unseen = 0;
                }
                self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                cx.stop_propagation();
                cx.notify();
            }
            "end" if count > 0 => {
                self.following = !self.newest;
                if self.following {
                    self.unseen = 0;
                }
                self.scroll.scroll_to_item_strict(count - 1, ScrollStrategy::Bottom);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn badge(level: LogLevel, theme: &gpui_component::Theme) -> gpui::Div {
        let color = level.color(theme);
        let text_color = level.badge_text_color(theme);
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .w(px(52.))
            .h(px(20.))
            .rounded(px(4.))
            .bg(color.opacity(0.14))
            .border_l_2()
            .border_color(color)
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_color)
            .child(level.badge())
    }

    fn render_entry(&self, index: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let entry = self.buffer.visible_entry(index, self.newest)?;
        let theme = cx.theme();
        let entry_id = entry.id;
        let selected = self.selected_id == Some(entry_id);
        let error_row = matches!(entry.level, LogLevel::Error | LogLevel::Fatal);
        let base_bg = if selected {
            theme.list_active
        } else if error_row {
            theme.danger.opacity(0.05)
        } else {
            gpui::transparent_black()
        };
        let hover_bg = if selected { theme.list_active } else { theme.list_hover };
        let accent = theme.primary;
        let border_color = theme.foreground.opacity(0.04);
        let copy_line = entry.full_line();
        let copy_label = t!("shared.actions.copy");
        let list_focus = self.list_focus.clone();

        let line = single_line(&entry.text);
        let message = if self.filter.is_active() {
            let ranges = self.filter.match_ranges(&entry.text);
            if ranges.is_empty() {
                line.into_any_element()
            } else {
                let style = HighlightStyle {
                    background_color: Some(theme.primary.opacity(0.24)),
                    ..Default::default()
                };
                let highlights = ranges.into_iter().map(|range| (range, style));
                StyledText::new(line).with_highlights(highlights).into_any_element()
            }
        } else {
            line.into_any_element()
        };

        let owner = cx.weak_entity();
        Some(
            row()
                .id(("line", entry_id))
                .w_full()
                .h(px(ROW_HEIGHT))
                .px(px(12.))
                .gap(px(10.))
                .text_size(px(style::TEXT_MD))
                .bg(base_bg)
                .border_b_1()
                .border_color(border_color)
                .when(selected, |d| d.border_l_2().border_color(accent))
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .child(
                    div()
                        .w(px(60.))
                        .flex_shrink_0()
                        .text_size(px(style::TEXT_SM))
                        .text_color(theme.muted_foreground)
                        .child(entry.time.clone()),
                )
                .child(Self::badge(entry.level, theme))
                .child(div().flex_1().min_w_0().truncate().child(message))
                .on_click(cx.listener(move |view, _, window, cx| {
                    window.focus(&list_focus, cx);
                    view.select_entry(Some(entry_id), cx);
                }))
                .context_menu(move |menu, _, _| {
                    let text = copy_line.clone();
                    let owner = owner.clone();
                    menu.item(PopupMenuItem::new(copy_label.clone()).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        notice(t!("shared.feedback.notifications.copied"));
                    }))
                    .item(
                        PopupMenuItem::new(t!("logs.actions.copyShown")).on_click(move |_, _, cx| {
                            let shown = owner.read_with(cx, |view, _| view.buffer.visible_text(view.newest));
                            if let Ok(text) = shown {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                notice(t!("shared.feedback.notifications.copied"));
                            }
                        }),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_empty(&self, cx: &Context<Self>) -> gpui::AnyElement {
        if self.filter.is_invalid() {
            let color = cx.theme().danger;
            return column()
                .gap_3()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(color)
                .child(material("ErrorOutlineRounded", 44., color.opacity(0.85)))
                .child(div().text_size(px(14.)).child(t!("shared.validation.invalidRegex")))
                .child(
                    button("clear-log-filter", t!("shared.placeholders.resetInput")).on_click(cx.listener(
                        |view, _, window, cx| {
                            view.search.update(cx, |search, cx| search.clear(window, cx));
                        },
                    )),
                )
                .into_any_element();
        }
        if !self.buffer.entries.is_empty() {
            let color = cx.theme().muted_foreground;
            return column()
                .gap_3()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(color)
                .child(material("SearchOffRounded", 44., color.opacity(0.75)))
                .child(div().text_size(px(14.)).child(t!("shared.statuses.empty")))
                .child(
                    button("reset-log-filters", t!("shared.placeholders.resetInput")).on_click(cx.listener(
                        |view, _, window, cx| {
                            view.set_threshold(LogThreshold::All, cx);
                            view.search.update(cx, |search, cx| search.clear(window, cx));
                        },
                    )),
                )
                .into_any_element();
        }
        empty(cx).into_any_element()
    }

    fn render_detail(&self, entry: &Entry, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let theme = cx.theme();
        let pane_height = (f32::from(window.viewport_size().height) * 0.34).clamp(110., 170.);
        let copy_text = entry.full_line();
        let timestamp = if entry.full_time.is_empty() {
            entry.time.clone()
        } else {
            entry.full_time.clone()
        };
        column()
            .gap_0()
            .flex_shrink_0()
            .w_full()
            .h(px(pane_height))
            .bg(theme.background)
            .border_t_1()
            .border_color(theme.border)
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(32.))
                    .px(px(12.))
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme.border.opacity(0.6))
                    .child(Self::badge(entry.level, theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(style::TEXT_SM))
                            .text_color(theme.muted_foreground)
                            .child(timestamp),
                    )
                    .child(
                        icon_button("log-detail-copy", "ContentCopyRounded", t!("shared.actions.copy"), cx).on_click(
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                notice(t!("shared.feedback.notifications.copied"));
                            },
                        ),
                    )
                    .child(
                        icon_button("log-detail-close", "CloseRounded", t!("shared.actions.close"), cx).on_click(
                            cx.listener(|view, _, _, cx| {
                                view.select_entry(None, cx);
                            }),
                        ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().px(px(8.)).py(px(4.)).child(
                    Editor::new(&self.detail_editor)
                        .bordered(false)
                        .readonly(true)
                        .size_full()
                        .text_size(px(style::TEXT_MD)),
                ),
            )
    }
}

impl Render for Logs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(value) = self.pending_detail_text.take() {
            self.detail_editor
                .update(cx, |editor, cx| editor.set_value(value, window, cx));
        }

        let base_handle = self.scroll.0.borrow().base_handle.clone();
        let count = self.buffer.visible.len();
        let total = self.buffer.entries.len();
        let pending_count = self.buffer.pending.len();
        let selected_threshold = self.threshold;
        let counts = self.buffer.counts;
        let handle = cx.weak_entity();
        let theme = cx.theme();
        let scrolled_away = count > 0 && (!self.following || !self.at_edge(&base_handle));

        let picker = gpui_component::button::Button::new("level")
            .ghost()
            .min_w(px(96.))
            .h(px(34.))
            .px(px(10.))
            .border_1()
            .border_color(theme.input)
            .rounded(px(style::RADIUS_SM))
            .bg(theme.background)
            .child(
                row()
                    .flex_1()
                    .justify_between()
                    .gap(px(4.))
                    .text_size(px(style::TEXT_MD))
                    .child(selected_threshold.label())
                    .child(material("ArrowDropDown", 20., theme.muted_foreground)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for threshold in ALL_THRESHOLDS {
                    let handle = handle.clone();
                    let label = format!("{} ({})", threshold.label(), counts[threshold.index()]);
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(threshold == selected_threshold)
                            .on_click(move |_, _, cx| {
                                let _ = handle.update(cx, |view, cx| {
                                    view.set_threshold(threshold, cx);
                                });
                            }),
                    );
                }
                menu
            });

        let count_text = if count == total {
            total.to_string()
        } else {
            format!("{count} / {total}")
        };

        let paused_tint = theme.warning.opacity(0.14);
        let actions = row()
            .gap(px(4.))
            .child(
                icon_button(
                    "pause",
                    if self.paused {
                        "PlayCircleOutlineRounded"
                    } else {
                        "PauseCircleOutlineRounded"
                    },
                    if self.paused {
                        t!("shared.actions.resume")
                    } else {
                        t!("shared.actions.pause")
                    },
                    cx,
                )
                .when(self.paused, |btn| btn.bg(paused_tint))
                .on_click(cx.listener(|view, _, _, cx| {
                    view.toggle_pause(cx);
                })),
            )
            .child(
                icon_button(
                    "order",
                    "SwapVertRounded",
                    if self.newest {
                        t!("logs.actions.showAscending")
                    } else {
                        t!("logs.actions.showDescending")
                    },
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.newest = !view.newest;
                    LOG_ORDER.set(&view.newest, cx);
                    if view.following {
                        view.follow_tail();
                    }
                    cx.notify();
                })),
            )
            .child(
                icon_button("save-logs", "SaveOutlined", t!("logs.actions.save"), cx)
                    .disabled(self.saving || self.buffer.visible.is_empty())
                    .on_click(cx.listener(|view, _, _, cx| view.save_shown(cx))),
            )
            .child(
                icon_button(
                    "open-logs-dir",
                    "OpenInNewRounded",
                    t!("proxies.page.empty.actions.openLogs"),
                    cx,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    run(cx, async { crate::feat::open_logs_dir() }, |_, result, _| {
                        if let Err(err) = result {
                            error(err);
                        }
                    });
                })),
            )
            .child(
                icon_button("clear", "DeleteOutlineRounded", t!("shared.actions.clear"), cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.cleared = Some(Cleared {
                            time: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                            last: view
                                .buffer
                                .last_received()
                                .map(|entry| (entry.level, entry.text.clone())),
                        });
                        view.buffer.clear();
                        view.selected_id = None;
                        view.pending_detail_text = Some(String::new());
                        view.unseen = 0;
                        view.following = true;
                        cx.notify();
                    },
                )),
            );

        let list_area = div()
            .id("logs-list-region")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .track_focus(&self.list_focus)
            .on_key_down(cx.listener(Self::on_list_key))
            .when_else(
                count == 0,
                |d| d.child(self.render_empty(cx)),
                |d| {
                    let list = uniform_list(
                        "logs",
                        count,
                        cx.processor(|view, range: Range<usize>, _, cx| {
                            range.filter_map(|i| view.render_entry(i, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .on_scroll(self.wheel.listener(&base_handle, cx))
                    .size_full();
                    d.child(scroll_frame(list, &base_handle).size_full())
                },
            )
            .when(scrolled_away, |d| {
                let arrow = if self.newest {
                    "ArrowUpwardRounded"
                } else {
                    "ArrowDownwardRounded"
                };
                let label = if self.unseen > 0 {
                    format!("+{}", self.unseen)
                } else {
                    String::new()
                };
                d.child(
                    div().absolute().bottom_3().right_4().child(
                        gpui_component::button::Button::new("jump-latest")
                            .primary()
                            .h(px(28.))
                            .px(if label.is_empty() { px(6.) } else { px(10.) })
                            .rounded_full()
                            .child(
                                row()
                                    .gap(px(4.))
                                    .child(material(arrow, 16., theme.primary_foreground))
                                    .when(!label.is_empty(), |r| {
                                        r.child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(label))
                                    }),
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.following = true;
                                view.unseen = 0;
                                view.follow_tail();
                                cx.notify();
                            })),
                    ),
                )
            });

        let selected_entry = self.selected_id.and_then(|id| self.buffer.find_by_id(id));

        let body = column()
            .size_full()
            .gap_0()
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(48.))
                    .px(px(12.))
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme.foreground.opacity(0.06))
                    .child(picker)
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(
                        row()
                            .flex_shrink_0()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(count_text),
                            )
                            .when(self.paused && pending_count > 0, |r| {
                                r.child(
                                    div()
                                        .id("pending-resume")
                                        .px(px(6.))
                                        .h(px(20.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .bg(theme.warning.opacity(0.16))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if theme.is_dark() {
                                            theme.warning
                                        } else {
                                            theme.foreground
                                        })
                                        .cursor_pointer()
                                        .child(format!("+{pending_count}"))
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.toggle_pause(cx);
                                        })),
                                )
                            }),
                    ),
            )
            .child(list_area)
            .when_some(selected_entry, |col, entry| {
                col.child(self.render_detail(entry, window, cx))
            });

        page(t!("logs.page.title"), actions, body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_logfmt_and_plain_snapshots_accurately() {
        let line = r#"time="2026-12-24T12:04:31Z" level=warning msg="level=error \"quoted\" path=a\\b""#;
        let entry = Entry::from_snapshot(1, line.to_owned());
        assert_eq!(entry.level, LogLevel::Warning);
        assert_eq!(entry.text.as_ref(), r#"level=error "quoted" path=a\b"#);
        assert!(!entry.time.is_empty());
        assert!(entry.full_time.len() == 19);

        let fatal = Entry::from_snapshot(2, r#"time="2026-12-24T12:04:31Z" level=fatal msg="boom""#.to_owned());
        assert_eq!(fatal.level, LogLevel::Fatal);
        assert!(LogThreshold::Error.includes(fatal.level));

        let plain = Entry::from_snapshot(3, "thread panic: unexpected EOF".to_owned());
        assert_eq!(plain.level, LogLevel::Fatal);
        assert_eq!(plain.time.as_ref(), "");
        assert_eq!(plain.text.as_ref(), "thread panic: unexpected EOF");
    }

    #[test]
    fn a_message_with_line_breaks_is_shown_as_one_line_of_the_same_length() {
        let raw = r#"level=warning msg="dial error: 中 timeout\nconnect failed\r\ntimeout""#;
        let entry = Entry::from_snapshot(1, raw.to_owned());
        assert!(entry.text.contains('\n'));
        let line = single_line(&entry.text);
        assert!(!line.contains(['\r', '\n']));
        assert_eq!(line.len(), entry.text.len());
    }

    #[test]
    fn exported_text_holds_the_shown_lines_in_the_shown_order() {
        let mut buffer = LogBuffer::new();
        for (id, level, text) in [(1, "debug", "hidden"), (2, "info", "first"), (3, "error", "second")] {
            let raw = format!("level={level} msg={text}");
            buffer.push_entry(Entry::from_snapshot(id, raw), LogThreshold::Info, &Filter::All);
        }
        assert_eq!(buffer.visible_text(false), "[INFO] first\n[ERROR] second\n");
        assert_eq!(buffer.visible_text(true), "[ERROR] second\n[INFO] first\n");
        buffer.refilter(LogThreshold::Error, &Filter::All);
        assert_eq!(buffer.visible_text(false), "[ERROR] second\n");
    }

    #[test]
    fn buffer_enforces_caps_truncates_utf8_and_deduplicates_history() {
        let long_utf8 = "中".repeat(MAX_ENTRY_TEXT_BYTES);
        let truncated = truncate_utf8(&long_utf8, MAX_ENTRY_TEXT_BYTES);
        assert!(truncated.len() <= MAX_ENTRY_TEXT_BYTES);
        assert!(truncated.ends_with(TRUNCATED_SUFFIX));

        let mut buffer = LogBuffer::new();
        for i in 0..(MAX_LOGS + 25) {
            buffer.push_entry(
                Entry {
                    id: 0,
                    time: "12:00:00".into(),
                    full_time: "2026-12-24 12:00:00".into(),
                    level: if i % 2 == 0 { LogLevel::Info } else { LogLevel::Error },
                    text: format!("line-{i}").into(),
                },
                LogThreshold::All,
                &Filter::All,
            );
        }
        assert_eq!(buffer.entries.len(), MAX_LOGS);
        assert_eq!(buffer.visible.len(), MAX_LOGS);

        let mut dedup = LogBuffer::new();
        dedup.push_entry(
            Entry {
                id: 0,
                time: "12:00:01".into(),
                full_time: "2026-12-24 12:00:01".into(),
                level: LogLevel::Warning,
                text: "dup".into(),
            },
            LogThreshold::All,
            &Filter::All,
        );
        let history = vec![
            Entry {
                id: 0,
                time: "12:00:00".into(),
                full_time: "2026-12-24 12:00:00".into(),
                level: LogLevel::Warning,
                text: "dup".into(),
            },
            Entry {
                id: 0,
                time: "11:59:59".into(),
                full_time: "2026-12-24 11:59:59".into(),
                level: LogLevel::Info,
                text: "older".into(),
            },
        ];
        assert_eq!(dedup.merge_history(history, LogThreshold::All, &Filter::All), 1);
        assert_eq!(dedup.entries.len(), 2);
        assert_eq!(dedup.entries[0].text.as_ref(), "older");
        assert_eq!(dedup.entries[1].text.as_ref(), "dup");
    }

    #[test]
    fn retained_lines_are_not_repeated_by_the_history_read_on_return() {
        let line = |second: u32, text: &str| Entry {
            id: 0,
            time: format!("12:00:{second:02}").into(),
            full_time: format!("2026-12-24 12:00:{second:02}").into(),
            level: LogLevel::Info,
            text: text.to_owned().into(),
        };
        let mut buffer = LogBuffer::new();
        for (second, text) in [(1, "before"), (2, "a"), (3, "b")] {
            buffer.push_entry(line(second, text), LogThreshold::All, &Filter::All);
        }
        buffer.retained = buffer.entries.len();
        // Arrived after the return, while the history was being read.
        buffer.push_entry(line(5, "live"), LogThreshold::All, &Filter::All);

        let history = [(5, "live"), (4, "missed"), (3, "b"), (2, "a")];
        let lines = history.map(|(second, text)| line(second, text)).into();
        buffer.merge_history(lines, LogThreshold::All, &Filter::All);

        let texts: Vec<&str> = buffer.entries.iter().map(|entry| entry.text.as_ref()).collect();
        assert_eq!(texts, ["before", "a", "b", "missed", "live"]);
        assert_eq!(buffer.visible.len(), 5);
        assert_eq!(
            buffer.entries_bytes,
            buffer.entries.iter().map(Entry::byte_len).sum::<usize>()
        );
        assert_eq!(buffer.counts[LogThreshold::All.index()], 5);
    }

    #[test]
    fn lines_of_the_second_in_which_the_history_begins_or_was_cleared_are_kept_apart() {
        let line = |second: u32, text: &str| Entry {
            id: 0,
            time: format!("12:00:{second:02}").into(),
            full_time: format!("2026-12-24 12:00:{second:02}").into(),
            level: LogLevel::Info,
            text: text.to_owned().into(),
        };
        let mut buffer = LogBuffer::new();
        for (second, text) in [(1, "cut off"), (1, "a"), (2, "b")] {
            buffer.push_entry(line(second, text), LogThreshold::All, &Filter::All);
        }
        buffer.retained = buffer.entries.len();
        let history = vec![line(2, "b"), line(1, "a")];
        buffer.merge_history(history, LogThreshold::All, &Filter::All);
        let texts: Vec<&str> = buffer.entries.iter().map(|entry| entry.text.as_ref()).collect();
        assert_eq!(texts, ["cut off", "a", "b"]);

        let cleared = |last: Option<&str>| Cleared {
            time: "2026-12-24 12:00:02".to_owned(),
            last: last.map(|text| (LogLevel::Info, text.to_owned().into())),
        };
        let lines = [line(3, "d"), line(2, "c"), line(2, "b"), line(1, "a")];
        assert_eq!(cleared(Some("b")).lines_since(&lines), 2);
        assert_eq!(cleared(Some("a")).lines_since(&lines), 3);
        assert_eq!(cleared(None).lines_since(&lines), 3);
    }

    #[test]
    fn buffer_flushes_pending_and_computes_scroll_compensation() {
        let mut buffer = LogBuffer::new();
        buffer.push_pending(Entry {
            id: 0,
            time: "12:00:00".into(),
            full_time: "2026-12-24 12:00:00".into(),
            level: LogLevel::Info,
            text: "queued-1".into(),
        });
        buffer.push_pending(Entry {
            id: 0,
            time: "12:00:01".into(),
            full_time: "2026-12-24 12:00:01".into(),
            level: LogLevel::Debug,
            text: "queued-2".into(),
        });
        let (evicted, added) = buffer.flush_pending(LogThreshold::Info, &Filter::All);
        assert_eq!((evicted, added), (0, 1));
        assert!(buffer.pending.is_empty());
        assert_eq!(buffer.entries.len(), 2);
        assert_eq!(buffer.visible.len(), 1);
        assert_eq!(buffer.counts[LogThreshold::All.index()], 2);
        assert_eq!(buffer.counts[LogThreshold::Info.index()], 1);

        assert_eq!(compensated_offset(-100.0, true, 3, 0), -100.0 - 3.0 * ROW_HEIGHT);
        assert_eq!(compensated_offset(-100.0, false, 0, 2), -100.0 + 2.0 * ROW_HEIGHT);
        assert_eq!(compensated_offset(-10.0, false, 0, 5), 0.0);
    }
}
