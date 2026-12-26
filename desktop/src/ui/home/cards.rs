//! Dashboard cards and their actions.

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, img,
    prelude::FluentBuilder as _, px, relative, rgb,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::{Popover, PopoverState},
    scroll::ScrollableElement as _,
};

use serde_json::Value;

use super::{Home, PRESET, Sort, visible};
use crate::{
    config::IVerge,
    core::{handle::Handle, manager::RunningMode, runstate::PendingAction},
    desktop, feat,
    ui::{
        Page, format,
        kit::{column, error, material, muted, row, run, toggle},
        locale::t,
        proxies::model::{DelayTier, DelayValue, MemberEntry, tr_count},
        style,
    },
};

pub(super) use crate::ui::home_cards::HOME_CARDS as CARD_SETTINGS;

/// The key under `home_cards` that holds the user's order. Its other entries are switches.
pub(super) const ORDER: &str = "order";

/// Every card once: the stored order first, then any card it does not mention, in default order.
pub(super) fn card_order(home_cards: Option<&Value>) -> Vec<&'static str> {
    let stored = home_cards
        .and_then(|cards| cards.get(ORDER))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut order = Vec::with_capacity(CARD_SETTINGS.len());
    for name in stored.chain(CARD_SETTINGS.iter().map(|(key, ..)| *key)) {
        if let Some((key, ..)) = CARD_SETTINGS.iter().find(|(key, ..)| *key == name)
            && !order.contains(key)
        {
            order.push(*key);
        }
    }
    order
}

pub(super) fn is_default_order(order: &[&str]) -> bool {
    order.iter().copied().eq(CARD_SETTINGS.iter().map(|(key, ..)| *key))
}

/// Moves the card at `from` to `to`, shifting the ones between.
fn moved(mut order: Vec<&'static str>, from: usize, to: usize) -> Vec<&'static str> {
    if from < order.len() && to < order.len() {
        let card = order.remove(from);
        order.insert(to, card);
    }
    order
}

/// Rows of one or two cards. Traffic always takes a whole row, as does every card in a narrow
/// window; a half-width card that finds no partner stretches, so no order leaves a hole.
fn pack(cards: &[&'static str], wide: bool) -> Vec<(&'static str, Option<&'static str>)> {
    let mut rows = Vec::new();
    let mut waiting = None;
    for &card in cards {
        if !wide || card == "traffic" {
            rows.extend(waiting.take().map(|left| (left, None)));
            rows.push((card, None));
        } else if let Some(left) = waiting.take() {
            rows.push((left, Some(card)));
        } else {
            waiting = Some(card);
        }
    }
    rows.extend(waiting.map(|left| (left, None)));
    rows
}

#[derive(Clone)]
struct DraggedCard {
    key: &'static str,
    label: gpui::SharedString,
}

impl Render for DraggedCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(cx.theme().muted)
            .text_color(cx.theme().foreground)
            .child(self.label.clone())
    }
}

impl Home {
    /// Reorders the dialog's draft; `None` restores the default order.
    fn reorder_cards(&mut self, change: Option<(&str, CardMove)>, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.cards_draft else { return };
        let order = match change {
            None => CARD_SETTINGS.iter().map(|(key, ..)| *key).collect(),
            Some((key, change)) => {
                let order = card_order(Some(&Value::Object(draft.clone())));
                let Some(from) = order.iter().position(|card| *card == key) else {
                    return;
                };
                let to = match change {
                    CardMove::Up => from.saturating_sub(1),
                    CardMove::Down => from + 1,
                    CardMove::Onto(target) => order.iter().position(|card| *card == target).unwrap_or(from),
                };
                moved(order, from, to)
            }
        };
        draft.insert(ORDER.into(), order.into());
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum CardMove {
    Up,
    Down,
    Onto(&'static str),
}

fn move_button(home: &WeakEntity<Home>, key: &'static str, change: CardMove, enabled: bool) -> Button {
    let (id, icon, label) = match change {
        CardMove::Up => ("card-up", IconName::ArrowUp, t!("home.page.settings.moveUp")),
        _ => ("card-down", IconName::ArrowDown, t!("home.page.settings.moveDown")),
    };
    let home = home.clone();
    Button::new(gpui::SharedString::from(format!("{id}-{key}")))
        .ghost()
        .xsmall()
        .icon(icon)
        .accessibility_label(label.clone())
        .tooltip(label)
        .disabled(!enabled)
        .on_click(move |_, _, cx| {
            let _ = home.update(cx, |view, cx| view.reorder_cards(Some((key, change)), cx));
        })
}

fn card_rows(home: &WeakEntity<Home>, draft: &serde_json::Map<String, Value>, cx: &App) -> Vec<AnyElement> {
    let order = card_order(Some(&Value::Object(draft.clone())));
    let last = order.len().saturating_sub(1);
    let accent = cx.theme().primary;
    order
        .into_iter()
        .enumerate()
        .filter_map(|(index, key)| {
            let (_, label_key, default_visible) = CARD_SETTINGS.into_iter().find(|(card, ..)| *card == key)?;
            let label = crate::ui::locale::tr_dynamic(label_key);
            let dragged = DraggedCard {
                key,
                label: label.clone(),
            };
            let (toggle_home, drop_home) = (home.clone(), home.clone());
            let checkbox = Checkbox::new(key)
                .checked(draft.get(key).and_then(Value::as_bool).unwrap_or(default_visible))
                .label(label)
                .on_click(move |checked, _, cx| {
                    let _ = toggle_home.update(cx, |view, cx| {
                        if let Some(draft) = &mut view.cards_draft {
                            draft.insert(key.into(), (*checked).into());
                        }
                        cx.notify();
                    });
                });
            Some(
                row()
                    .id(gpui::SharedString::from(format!("card-row-{key}")))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .child(material("DragIndicatorRounded", 18., cx.theme().muted_foreground))
                    .child(div().flex_1().min_w_0().child(checkbox))
                    .child(move_button(home, key, CardMove::Up, index > 0))
                    .child(move_button(home, key, CardMove::Down, index < last))
                    .on_drag(dragged, |card, _, _, cx| cx.new(|_| card.clone()))
                    .drag_over::<DraggedCard>(move |style, _, _, _| style.bg(accent.opacity(0.15)))
                    .on_drop(move |card: &DraggedCard, _, cx| {
                        let _ = drop_home.update(cx, |view, cx| {
                            view.reorder_cards(Some((card.key, CardMove::Onto(key))), cx);
                        });
                    })
                    .into_any_element(),
            )
        })
        .collect()
}

fn paper(cx: &App) -> Hsla {
    cx.theme().background
}

fn divider(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.08)
}

fn segment(cx: &App) -> Hsla {
    cx.theme().muted
}

fn icon_box(symbol: &str, tint: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(32.))
        .mr(px(10.))
        .rounded(px(10.))
        .bg(tint.opacity(0.10))
        .child(material(symbol, 21., tint))
}

fn title_text(text: impl Into<gpui::SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(16.))
        .line_height(px(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(crate::ui::kit::name(text))
}

fn shell(icon: Div, title: impl IntoElement, action: Option<AnyElement>, body: impl IntoElement, cx: &App) -> Div {
    column()
        .gap_0()
        .flex_1()
        .min_w_0()
        .rounded(px(13.))
        .bg(paper(cx))
        .border_1()
        .border_color(cx.theme().foreground.opacity(0.06))
        .child(
            row()
                .gap_0()
                .px(px(14.))
                .py(px(6.))
                .border_b_1()
                .border_color(divider(cx))
                .child(
                    row()
                        .gap_0()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(icon)
                        .child(div().flex_1().min_w_0().child(title)),
                )
                .children(action.map(|action| div().ml(px(16.)).flex_shrink_0().child(action))),
        )
        .child(column().gap_0().flex_1().p(px(12.)).child(body))
}

fn outlined(id: &'static str, label: gpui::SharedString, symbol: &str, cx: &App) -> Button {
    let primary = cx.theme().primary;
    Button::new(id)
        .ghost()
        .small()
        .h(px(30.))
        .px(px(10.))
        .rounded(px(style::RADIUS_MD))
        .bg(primary.opacity(0.06))
        .child(
            row()
                .gap(px(style::RADIUS_SM))
                .text_size(px(style::TEXT_MD))
                .text_color(primary)
                .child(label)
                .child(material(symbol, 18., primary)),
        )
}

fn small_icon(id: impl Into<gpui::ElementId>, symbol: &str, label: gpui::SharedString, cx: &App) -> Button {
    tinted_icon(id, symbol, label, cx.theme().foreground)
}

fn tinted_icon(id: impl Into<gpui::ElementId>, symbol: &str, label: gpui::SharedString, color: Hsla) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .size(px(30.))
        .p_0()
        .rounded_full()
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(crate::ui::motion::icon(
            format!("material/{symbol}.svg"),
            22.,
            30.,
            15.,
            color,
        ))
}

fn chip(text: impl Into<gpui::SharedString>, color: Option<Hsla>, cx: &App) -> Div {
    let base = div()
        .flex_shrink_0()
        .h(px(24.))
        .px(px(8.))
        .rounded_full()
        .flex()
        .items_center()
        .text_size(px(13.));
    match color {
        Some(color) => base.bg(color).text_color(crate::ui::style::on_color(color, cx)),
        None => base.border_1().border_color(cx.theme().foreground.opacity(0.23)),
    }
    .child(text.into())
}

fn delay_color(value: DelayValue, timeout: u32, cx: &App) -> Option<Hsla> {
    let t = cx.theme();
    match value.tier(timeout) {
        DelayTier::Good => Some(t.success),
        DelayTier::Primary => Some(t.primary),
        DelayTier::Warn => Some(t.warning),
        DelayTier::Bad => Some(t.danger),
        DelayTier::Neutral => None,
    }
}

fn signal(value: DelayValue, cx: &App) -> (&'static str, Hsla, gpui::SharedString) {
    let t = cx.theme();
    match value {
        DelayValue::Testing => (
            "SignalWifi0Bar",
            t.muted_foreground,
            t!("home.components.currentProxy.status.testing"),
        ),
        DelayValue::Untested => (
            "SignalWifi0Bar",
            t.muted_foreground,
            t!("home.components.currentProxy.status.untested"),
        ),
        DelayValue::Error => ("WifiOff", t.danger, t!("home.components.currentProxy.status.error")),
        DelayValue::Timeout => ("WifiOff", t.danger, t!("home.components.currentProxy.status.timeout")),
        DelayValue::Measured(ms) if ms >= 500 => (
            "SignalWifi1Bar",
            t.danger,
            t!("home.components.currentProxy.status.latencyHigh"),
        ),
        DelayValue::Measured(ms) if ms >= 300 => (
            "SignalWifi2Bar",
            t.warning,
            t!("home.components.currentProxy.status.latencyMedium"),
        ),
        DelayValue::Measured(ms) if ms >= 200 => (
            "SignalWifi3Bar",
            t.info,
            t!("home.components.currentProxy.status.latencyGood"),
        ),
        DelayValue::Measured(_) => (
            "SignalWifi4Bar",
            t.success,
            t!("home.components.currentProxy.status.latencyExcellent"),
        ),
    }
}

/// An outlined select with a floating label, opening a dropdown menu.
fn select(
    id: impl Into<gpui::ElementId>,
    label: gpui::SharedString,
    display: AnyElement,
    disabled: bool,
    cx: &App,
    menu: impl FnOnce(Button) -> AnyElement,
) -> Div {
    let t = cx.theme();
    let (fg, muted_fg, bg) = (t.foreground, t.muted_foreground, paper(cx));
    let button = Button::new(id)
        .ghost()
        .w_full()
        .h(px(36.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(fg.opacity(0.23))
        .disabled(disabled)
        .child(
            row()
                .w_full()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().text_left().child(display))
                .child(material("ArrowDropDown", 24., muted_fg)),
        );
    let button = if disabled {
        button.into_any_element()
    } else {
        menu(button)
    };
    div().relative().w_full().child(button).child(
        div()
            .absolute()
            .top(px(-9.))
            .left(px(9.))
            .px(px(4.))
            .bg(bg)
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(muted_fg)
            .child(label),
    )
}

struct PickerTarget {
    group: String,
    level: usize,
    revision: u64,
}

impl PickerTarget {
    fn matches(&self, revision: u64, levels: &[super::node::Level]) -> bool {
        self.revision == revision && levels.get(self.level).is_some_and(|level| level.group == self.group)
    }
}

struct NodePicker {
    home: WeakEntity<Home>,
    popup: WeakEntity<PopoverState>,
    target: PickerTarget,
    members: Vec<(MemberEntry, DelayValue)>,
    timeout: u32,
    current: Option<usize>,
    cursor: Option<usize>,
    scroll: gpui::UniformListScrollHandle,
    wheel: crate::ui::wheel::Wheel,
    focus: gpui::FocusHandle,
}

impl NodePicker {
    fn new(
        home: WeakEntity<Home>,
        target: PickerTarget,
        now: &str,
        popup: WeakEntity<PopoverState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (members, timeout) = home.upgrade().map_or_default(|owner| {
            let view = owner.read(cx);
            let timeout = view.timeout();
            let mut members: Vec<_> = view
                .members(&target.group)
                .into_iter()
                .map(|member| {
                    let delay = view.delay_of(&target.group, &member);
                    (member, delay)
                })
                .collect();
            match view.sort {
                Sort::Default => {}
                Sort::Delay => members.sort_by(|a, b| a.1.compare(b.1, timeout).then_with(|| a.0.name.cmp(&b.0.name))),
                Sort::Name => members.sort_by(|a, b| a.0.name.cmp(&b.0.name)),
            }
            (members, timeout)
        });
        let current = members.iter().position(|(m, _)| m.name == now);
        let scroll = gpui::UniformListScrollHandle::new();
        if let Some(i) = current {
            scroll.scroll_to_item(i, gpui::ScrollStrategy::Center);
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            home,
            popup,
            target,
            members,
            timeout,
            current,
            cursor: current,
            scroll,
            wheel: Default::default(),
            focus,
        }
    }

    fn choose(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((member, _)) = self.members.get(index) else {
            return;
        };
        if member.is_unresolved() {
            return;
        }
        let _ = self.home.update(cx, |home, cx| {
            if home.active && !home.is_direct() && self.target.matches(home.info.revision, &home.selection().2) {
                home.select_member(self.target.group.clone(), member.name.clone(), cx);
            }
        });
        let _ = self.popup.update(cx, |popup, cx| popup.dismiss(window, cx));
    }

    fn key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "enter" | "space" => {
                if let Some(index) = self.cursor {
                    self.choose(index, window, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                let count = self.members.len();
                let forward = matches!(key, "down" | "home");
                let start = match (key, self.cursor) {
                    ("down", Some(i)) => i + 1,
                    ("up", Some(i)) => i,
                    _ => 0,
                };
                self.cursor = (0..count)
                    .map(|step| {
                        if forward {
                            (start + step) % count
                        } else {
                            (start + count - 1 - step) % count
                        }
                    })
                    .find(|&i| !self.members[i].0.is_unresolved());
                if let Some(i) = self.cursor {
                    self.scroll.scroll_to_item(i, gpui::ScrollStrategy::Nearest);
                }
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn item(&self, index: usize, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let (member, delay) = &self.members[index];
        let theme = cx.theme();
        let enabled = !member.is_unresolved();
        let label = if PRESET.contains(&member.name.as_str()) {
            String::new()
        } else {
            delay.format_label(self.timeout)
        };
        row()
            .id(("node-option", index))
            .w_full()
            .h(px(46.))
            .px(px(6.))
            .gap(px(8.))
            .rounded(px(6.))
            .when(self.cursor == Some(index), |d| d.bg(theme.primary.opacity(0.12)))
            .when_else(
                enabled,
                |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(theme.accent))
                        .on_click(cx.listener(move |picker, _, window, cx| picker.choose(index, window, cx)))
                },
                |d| d.opacity(0.45),
            )
            .child(div().w(px(16.)).when(self.current == Some(index), |d| {
                d.child(material("CheckRounded", 16., theme.primary))
            }))
            .child(
                column()
                    .gap_0()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .line_height(px(21.))
                            .child(crate::ui::kit::name(member.name.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(theme.muted_foreground)
                            .child(member.proxy_type.clone()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(delay_color(*delay, self.timeout, cx).unwrap_or(theme.muted_foreground))
                    .child(label),
            )
    }
}

impl Render for NodePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = px(46. * self.members.len() as f32)
            .min(px(500.))
            .min(window.viewport_size().height * 0.65);
        div()
            .relative()
            .w(px(300.))
            .h(height)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                gpui::uniform_list(
                    "home-node-options",
                    self.members.len(),
                    cx.processor(|picker, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| picker.item(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .on_scroll(self.wheel.listener(&self.scroll.0.borrow().base_handle, cx))
                .size_full(),
            )
            .vertical_scrollbar(&self.scroll)
    }
}

pub(super) fn header(cx: &Context<Home>) -> Div {
    row()
        .gap(px(4.))
        .child(
            small_icon(
                "lightweight",
                "HistoryEduOutlined",
                t!("home.page.tooltips.lightweightMode"),
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                run(
                    cx,
                    crate::core::lightweight::request_lightweight_mode(),
                    |_, result, _| {
                        if let Err(err) = result {
                            error(err);
                        }
                    },
                )
            })),
        )
        .child(
            small_icon("manual", "HelpOutlineRounded", t!("home.page.tooltips.manual"), cx)
                .on_click(|_, _, cx| cx.open_url("https://github.com/Georg1eWifey/clash-phoenix#readme")),
        )
        .child(
            small_icon(
                "home-settings",
                "SettingsOutlined",
                t!("home.page.tooltips.settings"),
                cx,
            )
            .on_click(cx.listener(|view, _, window, cx| view.open_cards_dialog(window, cx))),
        )
}

pub(super) fn open_cards_dialog(home: WeakEntity<Home>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let draft = home
            .upgrade()
            .and_then(|h| h.read(cx).cards_draft.clone())
            .unwrap_or_default();
        let reset_home = home.clone();
        let default_order = is_default_order(&card_order(Some(&Value::Object(draft.clone()))));
        // Scrolls in a short window so the buttons below stay in reach.
        let list = div()
            .id("cards-list")
            .max_h((window.viewport_size().height - px(260.)).max(px(120.)))
            .overflow_y_scroll()
            .child(column().gap(px(4.)).py(px(8.)).children(card_rows(&home, &draft, cx)));
        let reset = Button::new("cards-reset")
            .ghost()
            .small()
            .label(t!("shared.actions.resetToDefault"))
            .disabled(default_order)
            .on_click(move |_, _, cx| {
                let _ = reset_home.update(cx, |view, cx| view.reorder_cards(None, cx));
            });
        let (cancel_home, save_home) = (home.clone(), home.clone());
        let footer = row()
            .w_full()
            .justify_end()
            .gap(px(style::RADIUS_MD))
            .child(
                Button::new("cards-cancel")
                    .ghost()
                    .label(t!("shared.actions.cancel").to_uppercase())
                    .on_click(move |_, window, cx| {
                        let _ = cancel_home.update(cx, |view, _| view.cards_draft = None);
                        window.close_dialog(cx);
                    }),
            )
            .child(
                Button::new("cards-save")
                    .ghost()
                    .label(t!("shared.actions.save").to_uppercase())
                    .on_click(move |_, window, cx| {
                        let _ = save_home.update(cx, |view, cx| view.save_cards(cx));
                        window.close_dialog(cx);
                    }),
            );
        dialog
            .centered()
            .entrance(gpui_component::dialog::DialogEntrance::Fade)
            .w(px(444.).min(window.viewport_size().width - px(40.)))
            .title(
                div()
                    .text_size(px(style::TEXT_TITLE))
                    .font_weight(FontWeight::MEDIUM)
                    .child(t!("home.page.settings.title")),
            )
            .bg(paper(cx))
            .child(list)
            .child(row().child(reset))
            .footer(footer)
    });
}

impl Home {
    pub(super) fn grid(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let wide = window.viewport_size().width >= px(900.);
        let verge = &self.snapshot.verge;
        let mut shown = card_order(verge.home_cards.as_ref());
        shown.retain(|key| visible(verge, key));
        let layout = pack(&shown, wide);
        self.rows.retain(|pair, _| layout.contains(pair));
        let mut grid = column().w_full().gap(px(12.)).p(px(12.));
        for pair in layout {
            let pane = self
                .rows
                .entry(pair)
                .or_insert_with(|| super::Pane::new(cx, move |home, window, cx| home.card_row(pair, window, cx)));
            grid = grid.child(pane.measured(window));
        }
        grid
    }

    fn card_row(&self, (left, right): super::CardPair, window: &Window, cx: &Context<Self>) -> Div {
        let width = window.viewport_size().width;
        let small_header = width >= px(900.) && width < px(1090.);
        let card = |key: &str| match key {
            "profile" => Some(self.profile_card(cx)),
            "proxy" => Some(self.node_card(small_header, cx)),
            "network" => Some(self.network_card(cx)),
            "mode" => Some(self.mode_card(cx)),
            "traffic" => Some(shell(
                icon_box("SpeedOutlined", cx.theme().secondary),
                title_text(t!("home.page.cards.trafficStats")),
                None,
                self.traffic.clone(),
                cx,
            )),
            "test" => Some(self.test_card(cx)),
            "ip" => Some(self.ip_card(cx)),
            "clashinfo" => Some(self.clash_card(cx)),
            "systeminfo" => Some(self.system_card(cx)),
            _ => None,
        };
        row()
            .w_full()
            .items_stretch()
            .gap(px(12.))
            .children(card(left))
            .children(right.and_then(card))
    }

    fn profile_card(&self, cx: &Context<Self>) -> Div {
        let profiles = &self.snapshot.profiles;
        let current = profiles.current.as_ref().and_then(|uid| profiles.get_item(uid).ok());
        let t = cx.theme();
        let (muted_fg, primary) = (t.muted_foreground, t.primary);
        let Some(item) = current else {
            let hover = t.foreground.opacity(0.04);
            let mut import = t!("profiles.page.actions.import").to_string();
            // Chinese and Japanese put no space between words.
            if !import.ends_with(|c| matches!(c, '\u{3040}'..='\u{9fff}')) {
                import.push(' ');
            }
            import.push_str(&t!("profiles.page.title"));
            let empty = column()
                .gap(px(4.))
                .items_center()
                .py(px(19.))
                .rounded(px(style::RADIUS_MD))
                .cursor_pointer()
                .id("profile-empty")
                .hover(move |d| d.bg(hover))
                .child(material("CloudUploadOutlined", 60., primary).mb(px(16.)))
                .child(
                    div()
                        .text_size(px(style::TEXT_TITLE))
                        .font_weight(FontWeight::MEDIUM)
                        .child(import),
                )
                .child(muted(t!("profiles.components.card.labels.clickToImport"), cx).text_size(px(14.)))
                .on_click(|_, _, _| desktop::navigate(Page::Profiles));
            return shell(
                icon_box("CloudUploadOutlined", t.info),
                title_text(t!("profiles.page.title")),
                None,
                empty,
                cx,
            );
        };
        let name = item.name.as_deref().unwrap_or_default().to_string();
        let home_url = item.home.as_deref().map(str::to_owned);
        let title = match home_url {
            Some(url) => row()
                .id("profile-home")
                .gap(px(4.))
                .min_w_0()
                .cursor_pointer()
                .child(title_text(name))
                .child(material("LaunchOutlined", 13., muted_fg))
                .on_click(move |_, _, cx| cx.open_url(&url))
                .into_any_element(),
            None => title_text(name).into_any_element(),
        };
        let line = |symbol: &str, label: gpui::SharedString, value: String| {
            row()
                .gap(px(8.))
                .min_w_0()
                .child(material(symbol, 20., muted_fg))
                .child(
                    row()
                        .gap(px(4.))
                        .min_w_0()
                        .text_size(px(14.))
                        .text_color(muted_fg)
                        .child(div().flex_shrink_0().child(format!("{label}:")))
                        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(value)),
                )
        };
        let mut body = column().gap(px(12.));
        if let Some(url) = item.url.as_deref() {
            let host = reqwest::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_else(|| "local".into());
            body = body.child(line("DnsOutlined", t!("shared.labels.from"), host));
        } else if let Some(file) = item.file.as_deref() {
            body = body.child(line("DnsOutlined", t!("shared.labels.from"), file.to_string()));
        }
        if let Some(updated) = item.updated.and_then(|t| i64::try_from(t).ok()).filter(|&t| t > 0) {
            let updated = line(
                if self.updating_profile {
                    "HourglassEmptyRounded"
                } else {
                    "UpdateOutlined"
                },
                t!("shared.labels.updateTime"),
                format::datetime(updated),
            )
            .id("profile-update");
            body = body.child(updated.when(item.url.is_some(), |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| view.update_profile(cx)))
            }));
        }
        if item.extra.is_none() && self.info.loaded {
            body = body.child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(chip(
                        format!("{} · {}", t!("proxies.page.title.default"), self.info.entries.len()),
                        None,
                        cx,
                    ))
                    .child(chip(
                        tr_count(
                            "home.components.currentProxy.labels.ruleCount",
                            "{{count}} rules",
                            self.info.rules.len(),
                        ),
                        None,
                        cx,
                    )),
            );
        }
        if let Some(extra) = item.extra.as_ref() {
            let used = extra.upload.saturating_add(extra.download);
            let percent = used.saturating_mul(100).checked_div(extra.total).unwrap_or(0).min(100);
            body = body.child(line(
                "SpeedOutlined",
                t!("shared.labels.usedTotal"),
                format!("{} / {}", format::bytes(used), format::bytes(extra.total)),
            ));
            if extra.expire > 0 && i64::try_from(extra.expire).ok().is_some() {
                body = body.child(line(
                    "EventOutlined",
                    t!("shared.labels.expireTime"),
                    format::expiry_date(extra.expire),
                ));
            }
            body = body.child(
                column()
                    .gap(px(4.))
                    .mt(px(8.))
                    .child(muted(format!("{percent}%"), cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(8.))
                            .rounded(px(4.))
                            .bg(primary.opacity(0.12))
                            .child(
                                div()
                                    .h_full()
                                    .rounded(px(4.))
                                    .bg(primary)
                                    .w(relative(percent as f32 / 100.)),
                            ),
                    ),
            );
        }
        let action = outlined(
            "profiles",
            t!("layout.components.navigation.tabs.profiles"),
            "StorageOutlined",
            cx,
        )
        .on_click(|_, _, _| desktop::navigate(Page::Profiles))
        .into_any_element();
        shell(icon_box("CloudUploadOutlined", t.info), title, Some(action), body, cx)
    }

    fn node_card(&self, small_header: bool, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (primary, muted_fg, success) = (t.primary, t.muted_foreground, t.success);
        let (selected, entry, levels) = self.selection();
        let leaf = levels.last();
        let current = leaf.and_then(|level| level.current.clone());
        let timeout = self.timeout();
        let delay = match (leaf, current.as_ref()) {
            (Some(level), Some(member)) => self.delay_of(&level.group, member),
            _ => DelayValue::Untested,
        };
        let (symbol, tint, status) = if current.is_some() && !selected.is_empty() {
            signal(delay, cx)
        } else {
            (
                "SignalWifi0Bar",
                muted_fg,
                t!("home.components.currentProxy.status.noProxyNode"),
            )
        };
        let icon = icon_box(symbol, if current.is_some() { tint } else { muted_fg })
            .id("node-signal")
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(status.clone()).build(window, cx));
        let (direct, global) = (self.is_direct(), self.is_global());
        let can_test = !direct && leaf.is_some_and(|level| level.member_count > 0);
        let sort_icon = match self.sort {
            Sort::Default => "SortRounded",
            Sort::Delay => "AccessTimeRounded",
            Sort::Name => "SortByAlphaRounded",
        };
        let sort_tip = match self.sort {
            Sort::Default => t!("proxies.page.tooltips.sortDefault"),
            Sort::Delay => t!("proxies.page.tooltips.sortDelay"),
            Sort::Name => t!("proxies.page.tooltips.sortName"),
        };
        let proxies = t!("layout.components.navigation.tabs.proxies");
        let open_proxies = if small_header {
            tinted_icon("proxies", "ChevronRight", proxies, primary)
        } else {
            outlined("proxies", proxies, "ChevronRight", cx)
        };
        let action = row()
            .gap(px(if small_header { 2. } else { 8. }))
            .child(
                small_icon(
                    "node-test",
                    "NetworkCheckRounded",
                    t!("home.components.currentProxy.actions.refreshDelay"),
                    cx,
                )
                .disabled(!can_test)
                .on_click(cx.listener(|view, _, _, cx| view.test_group(cx))),
            )
            .child(
                small_icon("node-sort", sort_icon, sort_tip, cx).on_click(cx.listener(|view, _, _, cx| {
                    view.sort = view.sort.next();
                    super::SORT.set(&view.sort, cx);
                    cx.notify();
                })),
            )
            .child(open_proxies.on_click(|_, _, _| desktop::navigate(Page::Proxies)))
            .into_any_element();
        let title = title_text(t!("home.components.currentProxy.title"));
        let icon = div().child(icon);
        if !self.info.loaded && self.snapshot.running() {
            return shell(icon, title, Some(action), div().h(px(56.)), cx);
        }
        if current.is_none() && (direct || selected.is_empty()) {
            return shell(
                icon,
                title,
                Some(action),
                div()
                    .py(px(24.))
                    .text_center()
                    .text_color(muted_fg)
                    .child(t!("home.components.currentProxy.labels.noActiveNode")),
                cx,
            );
        }
        let mut chips = row().gap(px(4.)).flex_wrap().child(
            div()
                .mr(px(4.))
                .text_size(px(style::TEXT_SM))
                .text_color(muted_fg)
                .child(current.as_ref().map_or_else(String::new, |m| m.proxy_type.clone())),
        );
        if global {
            chips = chips.child(chip(
                t!("home.components.currentProxy.labels.globalMode"),
                Some(primary),
                cx,
            ));
        }
        if direct {
            chips = chips.child(chip(
                t!("home.components.currentProxy.labels.directMode"),
                Some(success),
                cx,
            ));
        }
        if let Some(m) = &current {
            for (on, label) in [
                (m.udp, "UDP"),
                (m.tfo, "TFO"),
                (m.xudp, "XUDP"),
                (m.mptcp, "MPTCP"),
                (m.smux, "SMUX"),
            ] {
                if on {
                    chips = chips.child(chip(label, None, cx));
                }
            }
        }
        let summary = row()
            .p(px(8.))
            .when(!direct, |d| d.mb(px(14.)))
            .rounded(px(8.))
            .bg(primary.opacity(0.05))
            .border_1()
            .border_color(primary.opacity(0.1))
            .child(
                column()
                    .gap(px(2.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(crate::ui::kit::name(current.as_ref().map_or_else(
                                || t!("home.components.currentProxy.labels.noActiveNode"),
                                |m| m.name.clone().into(),
                            ))),
                    )
                    .child(chips),
            )
            .when(current.is_some() && !direct, |d| {
                d.child(chip(delay.format_label(timeout), delay_color(delay, timeout, cx), cx).ml(px(8.)))
            });
        let inline = levels.len() == 1 && !direct && !global;
        let mut selects = if inline {
            row().w_full().gap(px(8.))
        } else {
            column().gap(px(12.))
        };
        // The entry select: which rule target to follow.
        let entry_label = if entry.as_ref().is_some_and(|e| e.rule_count > 0) {
            t!("home.components.currentProxy.labels.ruleTarget")
        } else {
            t!("home.components.currentProxy.labels.group")
        };
        let summary_of = |rule_count: usize, is_default: bool| {
            let count = tr_count(
                "home.components.currentProxy.labels.ruleCount",
                "{{count}} rules",
                rule_count,
            );
            if is_default {
                format!("{} · {count}", t!("home.components.currentProxy.labels.defaultRoute"))
            } else {
                count
            }
        };
        let display = row()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(crate::ui::kit::name(selected.clone())),
            )
            .children(
                entry
                    .as_ref()
                    .filter(|e| !inline && e.rule_count > 0)
                    .map(|e| muted(summary_of(e.rule_count, e.is_default), cx)),
            );
        let home = cx.weak_entity();
        let picked = selected;
        let entry_select = select(
            "entry-select",
            entry_label,
            display.into_any_element(),
            global || direct,
            cx,
            move |button| {
                button
                    .dropdown_menu(move |menu, window, cx| {
                        let mut menu = menu
                            .max_h(px(500.).min(window.viewport_size().height * 0.65))
                            .scrollable(true)
                            .min_w(px(220.));
                        let Some(owner) = home.upgrade() else { return menu };
                        let info = &owner.read(cx).info;
                        for entry in &info.entries {
                            let group = entry.group.clone();
                            let active = info
                                .view
                                .as_ref()
                                .and_then(|v| super::node::chain(v, &group).pop())
                                .and_then(|level| level.current)
                                .map(|member| member.name);
                            let summary =
                                (entry.rule_count > 0).then(|| summary_of(entry.rule_count, entry.is_default));
                            let home = home.clone();
                            let checked = group == picked;
                            let (name, summary_text) = (group.clone(), summary);
                            menu = menu.item(
                                PopupMenuItem::element(move |_, cx| {
                                    row()
                                        .gap(px(8.))
                                        .w_full()
                                        .child(
                                            column()
                                                .gap_0()
                                                .flex_1()
                                                .min_w_0()
                                                .child(div().truncate().child(crate::ui::kit::name(name.clone())))
                                                .children(active.clone().map(|a| {
                                                    div()
                                                        .truncate()
                                                        .text_size(px(12.))
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(crate::ui::kit::name(format!("→ {a}")))
                                                })),
                                        )
                                        .children(summary_text.clone().map(|s| {
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(12.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(s)
                                        }))
                                })
                                .checked(checked)
                                .on_click(move |_, _, cx| {
                                    let _ = home.update(cx, |view, cx| view.pick_entry(group.clone(), cx));
                                }),
                            );
                        }
                        menu
                    })
                    .into_any_element()
            },
        );
        if !direct && !global {
            selects = selects.child(if inline {
                div().flex_1().min_w_0().child(entry_select)
            } else {
                entry_select
            });
        }
        // Keep deep chains readable even inside narrow cards.
        let indices: Vec<_> = (0..levels.len()).collect();
        for row_levels in indices.chunks(2) {
            let mut line = row()
                .gap(px(8.))
                .when_else(inline, |d| d.flex_1().min_w_0(), |d| d.w_full());
            for &index in row_levels {
                let level = &levels[index];
                let is_leaf = index + 1 == levels.len();
                let label = if is_leaf {
                    t!("home.components.currentProxy.labels.proxy")
                } else {
                    t!("home.components.currentProxy.labels.group")
                };
                let now = level.current.as_ref().map_or_else(String::new, |m| m.name.clone());
                let display = div()
                    .truncate()
                    .child(crate::ui::kit::name(now.clone()))
                    .into_any_element();
                let (home, group) = (cx.weak_entity(), level.group.clone());
                let revision = self.info.revision;
                let key = format!("{revision}-{index}-{group}");
                line = line.child(div().flex_1().min_w_0().child(select(
                    ("level-select", index),
                    label,
                    display,
                    direct,
                    cx,
                    move |button| {
                        Popover::new(gpui::SharedString::from(format!("home-nodes-{key}")))
                            .trigger_style(gpui::StyleRefinement::default().w_full())
                            .trigger(button)
                            .p(px(4.))
                            .content(move |_, window, cx| {
                                let popup = cx.weak_entity();
                                window.use_keyed_state(
                                    gpui::SharedString::from(format!("node-picker-{key}")),
                                    cx,
                                    |window, cx| {
                                        let target = PickerTarget {
                                            group: group.clone(),
                                            level: index,
                                            revision,
                                        };
                                        NodePicker::new(home.clone(), target, &now, popup, window, cx)
                                    },
                                )
                            })
                            .into_any_element()
                    },
                )));
            }
            selects = selects.child(line);
        }
        shell(
            icon,
            title,
            Some(action),
            column().gap_0().child(summary).when(!direct, |d| d.child(selects)),
            cx,
        )
    }

    fn segment_button(
        &self,
        id: &'static str,
        symbol: &str,
        label: gpui::SharedString,
        active: bool,
        dot: Option<Hsla>,
        cx: &App,
    ) -> gpui::Stateful<Div> {
        let t = cx.theme();
        let primary = t.primary;
        let fg = if active { t.primary_foreground } else { t.foreground };
        row()
            .id(id)
            .relative()
            .min_w_0()
            .gap(px(8.))
            .justify_center()
            .px(px(12.))
            .py(px(8.))
            .rounded(px(9.))
            .cursor_pointer()
            .bg(if active { primary } else { segment(cx) })
            .text_color(fg)
            .when(active, |d| d.shadow_sm())
            .child(crate::ui::motion::wash(
                fg.opacity(if active { 0.14 } else { 0.09 }),
                9.,
            ))
            .child(material(symbol, 20., fg))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(label),
            )
            .children(dot.map(|color| {
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .size(px(8.))
                    .rounded_full()
                    .bg(color)
            }))
    }

    fn connector(height: f32, cx: &App) -> Div {
        div()
            .absolute()
            .bottom(px(-height))
            .left(relative(0.5))
            .ml(px(-1.))
            .w(px(2.))
            .h(px(height))
            .bg(cx.theme().primary)
    }

    fn description(text: gpui::SharedString, help: Option<gpui::SharedString>, cx: &App) -> Div {
        let t = cx.theme();
        row()
            .w(relative(0.95))
            .gap(px(4.))
            .justify_center()
            .p(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(t.primary)
            .bg(paper(cx))
            .text_size(px(12.))
            .line_height(px(20.))
            .text_color(t.muted_foreground)
            .child(div().min_w_0().text_center().child(text))
            .children(help.map(|tip| {
                div()
                    .id("network-help")
                    .child(material("HelpOutlineRounded", 14., t.muted_foreground.opacity(0.7)))
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            }))
    }

    fn network_card(&self, cx: &Context<Self>) -> Div {
        let verge = &self.snapshot.verge;
        let capable = self.snapshot.state.tun_capable;
        let tun_on = verge.enable_tun_mode.unwrap_or(false);
        let sys_on = self.info.proxy.active;
        let t = cx.theme();
        let (primary, success, fg) = (t.primary, t.success, t.foreground);
        let white = t.primary_foreground;
        let tabs = row()
            .gap(px(8.))
            .justify_center()
            .child(
                div().flex_1().min_w_0().max_w(px(200.)).child(
                    self.segment_button(
                        "tab-sysproxy",
                        "ComputerRounded",
                        t!("settings.sections.system.toggles.systemProxy"),
                        !self.tun_tab,
                        sys_on.then_some(if self.tun_tab { success } else { white }),
                        cx,
                    )
                    .when(!self.tun_tab, |d| d.child(Self::connector(9., cx)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tun_tab = false;
                        super::TUN_TAB.set(&false, cx);
                        cx.notify();
                    })),
                ),
            )
            .child(
                div().flex_1().min_w_0().max_w(px(200.)).child(
                    self.segment_button(
                        "tab-tun",
                        "TroubleshootRounded",
                        t!("settings.sections.system.toggles.tunMode"),
                        self.tun_tab,
                        (tun_on && capable).then_some(if self.tun_tab { white } else { success }),
                        cx,
                    )
                    .when(self.tun_tab, |d| d.child(Self::connector(9., cx)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tun_tab = true;
                        super::TUN_TAB.set(&true, cx);
                        cx.notify();
                    })),
                ),
            );
        let (text, tip) = if self.tun_tab {
            (
                if !capable {
                    t!("home.components.proxyTun.status.tunModeServiceRequired")
                } else if tun_on {
                    t!("home.components.proxyTun.status.tunModeEnabled")
                } else {
                    t!("home.components.proxyTun.status.tunModeDisabled")
                },
                t!("home.components.proxyTun.tooltips.tunMode"),
            )
        } else {
            (
                if sys_on {
                    t!("home.components.proxyTun.status.systemProxyEnabled")
                } else {
                    t!("home.components.proxyTun.status.systemProxyDisabled")
                },
                t!("home.components.proxyTun.tooltips.systemProxy"),
            )
        };
        let tun = self.tun_tab;
        let (active, checked) = if tun {
            (capable && tun_on, tun_on)
        } else {
            (sys_on, verge.enable_system_proxy.unwrap_or(false))
        };
        let (glyph, glyph_color) = if active {
            ("PlayCircleOutlineRounded", success)
        } else {
            ("PauseCircleOutlineRounded", fg.opacity(0.38))
        };
        let label = if tun {
            t!("settings.sections.proxyControl.fields.tunMode")
        } else {
            t!("settings.sections.proxyControl.fields.systemProxy")
        };
        let enabled = !self.mutation && self.snapshot.ready && (tun || !self.snapshot.state.op_in_flight);
        let warning = t.warning;
        let control = row()
            .gap_0()
            .h(px(44.))
            .pl(px(8.))
            .rounded(px(style::RADIUS_SM))
            .when(active, |r| r.bg(success.opacity(0.07)))
            .child(material(glyph, 24., glyph_color))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(style::TEXT_LG))
                    .font_weight(FontWeight::MEDIUM)
                    .mx(px(8.))
                    .child(label.clone()),
            )
            .child(
                small_icon("control-gear", "SettingsRounded", label, cx)
                    .on_click(move |_, _, _| desktop::open_system_settings(tun)),
            )
            .when(tun && !capable, |r| {
                r.child(
                    tinted_icon(
                        "tun-warning",
                        "WarningRounded",
                        t!("settings.sections.proxyControl.tooltips.tunUnavailable"),
                        warning,
                    )
                    .ml(px(8.))
                    .on_click(|_, _, _| desktop::open_core_settings()),
                )
            })
            .child(div().flex_1())
            .child(toggle(
                if tun { "home-tun" } else { "home-sysproxy" },
                checked,
                enabled,
                cx,
                cx.listener(move |view, value: &bool, _, cx| {
                    let requested = *value;
                    if tun && requested && !view.snapshot.state.tun_capable {
                        desktop::open_core_settings();
                    } else if tun {
                        view.write(
                            cx,
                            feat::patch_verge_config(IVerge {
                                enable_tun_mode: Some(requested),
                                ..Default::default()
                            }),
                        );
                    } else {
                        let close = !requested && view.snapshot.verge.auto_close_connection.unwrap_or(false);
                        view.write(cx, async move {
                            if close {
                                let _ = Handle::mihomo().close_all_connections().await;
                            }
                            feat::patch_verge_config(IVerge {
                                enable_system_proxy: Some(requested),
                                ..Default::default()
                            })
                            .await
                        });
                    }
                }),
            ));
        let body = column()
            .gap_0()
            .w_full()
            .child(tabs)
            .child(
                row()
                    .w_full()
                    .justify_center()
                    .my(px(8.))
                    .child(Self::description(text, Some(tip), cx)),
            )
            .child(div().p(px(8.)).rounded(px(8.)).bg(primary.opacity(0.04)).child(control));
        shell(
            icon_box("DnsOutlined", primary),
            title_text(t!("home.page.cards.networkSettings")),
            None,
            body,
            cx,
        )
    }

    fn mode_card(&self, cx: &Context<Self>) -> Div {
        let current = self.snapshot.mode.to_ascii_lowercase();
        let running = self.snapshot.running();
        let buttons = row().gap(px(8.)).justify_center().py(px(8.)).children(
            [
                (
                    "rule",
                    "MultipleStopRounded",
                    t!("home.components.clashMode.labels.rule"),
                ),
                (
                    "global",
                    "LanguageRounded",
                    t!("home.components.clashMode.labels.global"),
                ),
                (
                    "direct",
                    "DirectionsRounded",
                    t!("home.components.clashMode.labels.direct"),
                ),
            ]
            .into_iter()
            .map(|(mode, symbol, label)| {
                let active = mode == current;
                self.segment_button(mode, symbol, label, active, None, cx)
                    .py(px(10.))
                    .when(active, |d| d.child(Self::connector(16., cx)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if running && !view.snapshot.mode.eq_ignore_ascii_case(mode) {
                            view.write(cx, feat::change_clash_mode(mode.into()));
                        }
                    }))
            }),
        );
        let description = if running || !current.is_empty() {
            match current.as_str() {
                "rule" => t!("home.components.clashMode.descriptions.rule"),
                "global" => t!("home.components.clashMode.descriptions.global"),
                "direct" => t!("home.components.clashMode.descriptions.direct"),
                _ => current.into(),
            }
        } else {
            t!("home.components.clashMode.errors.communication")
        };
        let body = column().gap_0().w_full().child(buttons).child(
            row()
                .w_full()
                .justify_center()
                .my(px(8.))
                .child(Self::description(description, None, cx)),
        );
        shell(
            icon_box("RouterOutlined", cx.theme().info),
            title_text(t!("home.page.cards.proxyMode")),
            None,
            body,
            cx,
        )
    }

    fn test_card(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (primary, muted_fg) = (t.primary, t.muted_foreground);
        let action = row()
            .gap(px(8.))
            .child(
                small_icon("tests-all", "NetworkCheck", t!("tests.page.actions.testAll"), cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        for index in 0..view.sites.len() {
                            let url = view.sites[index].url.clone();
                            view.test_site(url, cx);
                        }
                    },
                )),
            )
            .child(
                small_icon("tests-add", "Add", t!("tests.modals.test.title.create"), cx)
                    .on_click(|_, _, _| desktop::open_test_list()),
            )
            .into_any_element();
        let tiles = row()
            .gap(px(8.))
            .flex_wrap()
            .items_start()
            .px(px(8.))
            .mb(px(12.))
            .children(self.sites.iter().enumerate().map(|(i, site)| {
                let icon = self.icons.get(site.icon.trim()).cloned();
                let timing = self.timings.get(&site.url).copied();
                let url = site.url.clone();
                let (text, color) = match timing {
                    Some(None) => ("…".to_owned(), primary),
                    Some(Some(ms)) => {
                        let value = DelayValue::Measured(ms).normalize(10_000);
                        (
                            value.format_label(10_000),
                            delay_color(value, 10_000, cx).unwrap_or(primary),
                        )
                    }
                    None => (t!("tests.components.item.actions.test").to_string(), primary),
                };
                column()
                    .id(("site", i))
                    .gap_0()
                    .flex_basis(px(80.))
                    .flex_grow_1()
                    .min_w(px(80.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(primary.opacity(0.05))
                    .border_1()
                    .border_color(primary.opacity(0.08))
                    .text_color(muted_fg)
                    .hover(move |d| d.bg(primary.opacity(0.1)))
                    .child(
                        row().justify_center().h(px(40.)).child(match icon {
                            Some(source) => div()
                                .rounded(px(8.))
                                .bg(rgb(0xffffff))
                                .child(img(source).h(px(36.)).max_w(px(72.)))
                                .into_any_element(),
                            None => material("LanguageRounded", 35., muted_fg).into_any_element(),
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(px(14.))
                            .child(site.name.clone()),
                    )
                    .child(div().mt(px(8.)).h(px(1.)).w_full().bg(divider(cx)))
                    .child(
                        row().justify_center().mt(px(8.)).child(
                            div()
                                .id(("site-test", i))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .text_size(px(14.))
                                .text_color(color)
                                .cursor_pointer()
                                .hover(move |d| d.bg(primary.opacity(0.15)))
                                .child(text)
                                .on_click(cx.listener(move |view, _, _, cx| view.test_site(url.clone(), cx))),
                        ),
                    )
            }));
        let body = div()
            .id("tests-scroll")
            .max_h(px(180.))
            .overflow_y_scrollbar()
            .child(tiles);
        shell(
            icon_box("NetworkCheck", primary),
            title_text(t!("home.components.tests.title")),
            Some(action),
            body,
            cx,
        )
    }

    fn ip_card(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (muted_fg, danger) = (t.muted_foreground, t.danger);
        let action = small_icon("ip-refresh", "RefreshOutlined", t!("shared.actions.refresh"), cx)
            .on_click(cx.listener(|view, _, _, cx| view.lookup_ip(cx)))
            .into_any_element();
        let title = title_text(t!("home.components.ipInfo.title"));
        let icon = icon_box("LocationOnOutlined", t.info);
        let item = |label: gpui::SharedString, value: String| {
            row()
                .gap(px(4.))
                .min_w_0()
                .text_size(px(14.))
                .child(div().flex_shrink_0().text_color(muted_fg).child(format!("{label}:")))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(if value.is_empty() { "N/A".into() } else { value }),
                )
        };
        let body = if self.ip_loading && self.ip.is_none() {
            column().gap(px(8.)).children([0.6, 0.8, 0.7, 0.5].map(|w| {
                div()
                    .h(px(20.))
                    .w(relative(w))
                    .rounded(px(4.))
                    .bg(t.foreground.opacity(0.08))
            }))
        } else if self.ip.is_none() {
            let message = self
                .ip_error
                .clone()
                .map_or_else(|| t!("home.components.ipInfo.errors.load"), gpui::SharedString::from);
            column()
                .gap(px(16.))
                .items_center()
                .justify_center()
                .flex_1()
                .child(div().text_center().text_color(danger).child(message))
                .child(
                    Button::new("ip-retry")
                        .ghost()
                        .text_color(t.primary)
                        .label(t!("shared.actions.retry").to_uppercase())
                        .on_click(cx.listener(|view, _, _, cx| view.lookup_ip(cx))),
                )
        } else {
            let ip = self.ip.as_ref();
            let get = |f: fn(&super::IpInfo) -> String| ip.map_or_else(String::new, f);
            let code = get(|i| i.country_code.clone());
            let address = if self.show_ip {
                get(|i| i.address.clone())
            } else {
                "••••••••••".into()
            };
            let left = column()
                .gap(px(8.))
                .w(relative(0.4))
                .min_w_0()
                .child(
                    row()
                        .gap(px(8.))
                        .min_w_0()
                        .when(!code.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(4.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(t.foreground.opacity(0.23))
                                    .text_size(px(style::TEXT_SM))
                                    .font_weight(FontWeight::BOLD)
                                    .child(code),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(Some(get(|i| i.country.clone())).filter(|c| !c.is_empty()).map_or_else(
                                    || t!("home.components.ipInfo.labels.unknown"),
                                    gpui::SharedString::from,
                                )),
                        ),
                )
                .child(
                    row()
                        .gap(px(4.))
                        .min_w_0()
                        .text_size(px(14.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(muted_fg)
                                .child(format!("{}:", t!("home.components.ipInfo.labels.ip"))),
                        )
                        .child(div().min_w_0().truncate().text_size(px(style::TEXT_SM)).child(address))
                        .child(
                            small_icon(
                                "ip-visibility",
                                if self.show_ip {
                                    "VisibilityOffOutlined"
                                } else {
                                    "VisibilityOutlined"
                                },
                                t!("home.components.ipInfo.labels.ip"),
                                cx,
                            )
                            .size(px(24.))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.show_ip = !view.show_ip;
                                cx.notify();
                            })),
                        ),
                )
                .child(item(t!("home.components.ipInfo.labels.asn"), get(|i| i.asn.clone())));
            let right = column()
                .gap(px(8.))
                .flex_1()
                .min_w_0()
                .child(item(t!("home.components.ipInfo.labels.isp"), get(|i| i.isp.clone())))
                .child(item(
                    t!("home.components.ipInfo.labels.org"),
                    get(|i| i.organization.clone()),
                ))
                .child(item(
                    t!("home.components.ipInfo.labels.location"),
                    get(|i| i.location.clone()),
                ))
                .child(item(
                    t!("home.components.ipInfo.labels.timezone"),
                    get(|i| i.timezone.clone()),
                ));
            let remaining = ip
                .map_or(super::IP_REFRESH, |i| {
                    super::IP_REFRESH.saturating_sub(i.checked.elapsed())
                })
                .as_secs();
            let refresh = format!(
                "{}{}",
                t!("home.components.ipInfo.labels.autoRefresh"),
                if self.auto_ip {
                    format!(": {remaining}s")
                } else {
                    String::new()
                }
            );
            column()
                .gap(px(8.))
                .child(row().gap(px(16.)).items_start().child(left).child(right))
                .child(
                    row()
                        .gap(px(8.))
                        .mt(px(4.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(divider(cx))
                        .child(toggle(
                            "ip-auto",
                            self.auto_ip,
                            true,
                            cx,
                            cx.listener(|view, value: &bool, _, cx| {
                                view.auto_ip = *value;
                                super::AUTO_IP.set(value, cx);
                                cx.notify();
                            }),
                        ))
                        .child(div().text_size(px(12.)).child(refresh)),
                )
        };
        shell(icon, title, Some(action), body, cx)
    }

    fn clash_card(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let uptime = crate::core::sysinfo::get_app_uptime().as_secs();
        let value = |v: String| if v.is_empty() { "-".to_owned() } else { v };
        let port = self.info.proxy.mixed_port;
        let rows = [
            (
                t!("home.components.clashInfo.fields.coreVersion"),
                value(self.info.version.clone()),
            ),
            (
                t!("home.components.clashInfo.fields.systemProxyAddress"),
                value(self.info.proxy.address.clone()),
            ),
            (
                t!("home.components.clashInfo.fields.mixedPort"),
                if port == 0 { "-".into() } else { port.to_string() },
            ),
            (
                t!("home.components.clashInfo.fields.uptime"),
                format!("{}:{:02}:{:02}", uptime / 3600, (uptime / 60) % 60, uptime % 60),
            ),
            (
                t!("home.components.clashInfo.fields.rulesCount"),
                self.info.rules.len().to_string(),
            ),
        ];
        let restart = t!("shared.actions.restart");
        let action = if self.restarting {
            crate::ui::kit::loading_icon_button("restart-core", restart, 30.)
                .text_color(cx.theme().secondary_foreground)
                .opacity(0.8)
        } else {
            small_icon("restart-core", "RestartAltRounded", restart, cx)
        }
        .on_click(cx.listener(|view, _, _, cx| view.restart_core(cx)))
        .into_any_element();
        shell(
            icon_box("DeveloperBoardOutlined", t.warning),
            title_text(t!("home.components.clashInfo.title")),
            Some(action),
            info_rows(
                rows.into_iter()
                    .map(|(k, v)| (k, div().child(v).into_any_element()))
                    .collect(),
                cx,
            ),
            cx,
        )
    }

    fn system_card(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (muted_fg, success, primary) = (t.muted_foreground, t.success, t.primary);
        let state = &self.snapshot.state;
        let (icons, mode_text): (Vec<&str>, gpui::SharedString) = match state.mode {
            RunningMode::NotRunning => (
                vec!["PauseCircleOutlined"],
                t!("home.components.systemInfo.badges.notRunning"),
            ),
            RunningMode::Service if state.is_admin => (
                vec!["AdminPanelSettingsOutlined", "DnsOutlined"],
                t!("home.components.systemInfo.badges.adminServiceMode"),
            ),
            RunningMode::Service => (vec!["DnsOutlined"], t!("home.components.systemInfo.badges.serviceMode")),
            RunningMode::Sidecar if state.is_admin => (
                vec!["AdminPanelSettingsOutlined"],
                t!("home.components.systemInfo.badges.adminMode"),
            ),
            RunningMode::Sidecar => (
                vec!["ExtensionOutlined"],
                t!("home.components.systemInfo.badges.sidecarMode"),
            ),
        };
        let sidecar = state.mode == RunningMode::Sidecar;
        let fg = t.foreground;
        let mode = row()
            .id("running-mode")
            .gap(px(4.))
            .children(icons.into_iter().map(|i| material(i, 18., fg)))
            .child(div().when(sidecar, |d| d.underline()).child(mode_text))
            .when(sidecar, |d| {
                d.cursor_pointer().on_click(cx.listener(|view, _, _, cx| {
                    run(
                        cx,
                        async {
                            feat::install_service(PendingAction::Install).await?;
                            feat::restart_core().await?;
                            Ok(Snapshot::read().await)
                        },
                        |view, result, cx| match result {
                            Ok(snapshot) => view.refresh(snapshot, cx),
                            Err(err) => error(format!("{err:#}")),
                        },
                    );
                    let _ = view;
                }))
            });
        let launch = self.snapshot.verge.enable_auto_launch.unwrap_or(false);
        let launch_chip = chip(
            if launch {
                t!("shared.statuses.enabled")
            } else {
                t!("shared.statuses.disabled")
            },
            launch.then_some(success),
            cx,
        )
        .id("auto-launch")
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            view.write(
                cx,
                feat::patch_verge_config(IVerge {
                    enable_auto_launch: Some(!launch),
                    ..Default::default()
                }),
            );
        }));
        let update = div()
            .id("last-check")
            .cursor_pointer()
            .text_color(primary)
            .underline()
            .child(if self.checking_update {
                "…".to_owned()
            } else {
                self.last_update_check.clone().unwrap_or_else(|| "-".into())
            })
            .on_click(cx.listener(|view, _, _, cx| view.check_update(cx)));
        let rows = vec![
            (
                t!("home.components.systemInfo.fields.osInfo"),
                div().child(self.os.clone()).into_any_element(),
            ),
            (
                t!("home.components.systemInfo.fields.autoLaunch"),
                launch_chip.into_any_element(),
            ),
            (
                t!("home.components.systemInfo.fields.runningMode"),
                mode.into_any_element(),
            ),
            (
                t!("home.components.systemInfo.fields.lastCheckUpdate"),
                update.into_any_element(),
            ),
            (
                t!("home.components.systemInfo.fields.vergeVersion"),
                div()
                    .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .into_any_element(),
            ),
        ];
        let action = small_icon(
            "system-settings",
            "SettingsOutlined",
            t!("home.components.systemInfo.actions.settings"),
            cx,
        )
        .on_click(|_, _, _| desktop::navigate(Page::Settings))
        .into_any_element();
        let _ = muted_fg;
        shell(
            icon_box("InfoOutlined", t.danger),
            title_text(t!("home.components.systemInfo.title")),
            Some(action),
            info_rows(rows, cx),
            cx,
        )
    }
}

use super::Snapshot;

fn info_rows(rows: Vec<(gpui::SharedString, AnyElement)>, cx: &App) -> Div {
    let muted_fg = cx.theme().muted_foreground;
    let count = rows.len();
    column()
        .gap(px(12.))
        .children(rows.into_iter().enumerate().flat_map(|(i, (label, value))| {
            let line = row()
                .justify_between()
                .gap(px(8.))
                .text_size(px(14.))
                .min_w_0()
                .child(div().flex_shrink_0().text_color(muted_fg).child(label))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(value))
                .into_any_element();
            let rule = (i + 1 < count).then(|| div().h(px(1.)).w_full().bg(divider(cx)).into_any_element());
            std::iter::once(line).chain(rule)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DEFAULT: [&str; 9] = [
        "profile",
        "proxy",
        "network",
        "mode",
        "traffic",
        "test",
        "ip",
        "clashinfo",
        "systeminfo",
    ];

    #[test]
    fn picker_rejects_a_replaced_group_or_member_snapshot() {
        let target = PickerTarget {
            group: "A".into(),
            level: 0,
            revision: 1,
        };
        let mut levels = [super::super::node::Level {
            group: "A".into(),
            current: None,
            member_count: 1,
        }];
        assert!(target.matches(1, &levels));
        assert!(!target.matches(2, &levels));
        levels[0].group = "B".into();
        assert!(!target.matches(1, &levels));
        assert!(!target.matches(1, &[]));
    }

    #[test]
    fn a_stored_order_wins_and_unmentioned_cards_follow() {
        assert_eq!(card_order(None), DEFAULT);
        assert_eq!(card_order(Some(&json!({"ip": false}))), DEFAULT);
        assert_eq!(card_order(Some(&json!({"order": "nonsense"}))), DEFAULT);
        assert!(is_default_order(&card_order(Some(&json!({"order": []})))));

        let stored = json!({"order": ["ip", "weather", 7, "mode", "ip"]});
        assert_eq!(
            card_order(Some(&stored)),
            [
                "ip",
                "mode",
                "profile",
                "proxy",
                "network",
                "traffic",
                "test",
                "clashinfo",
                "systeminfo"
            ]
        );
        assert_eq!(moved(vec!["a", "b", "c"], 2, 0), ["c", "a", "b"]);
        assert_eq!(moved(vec!["a", "b", "c"], 0, 3), ["a", "b", "c"]);
    }

    #[test]
    fn the_default_order_keeps_the_original_layout() {
        assert_eq!(
            pack(&DEFAULT, true),
            [
                ("profile", Some("proxy")),
                ("network", Some("mode")),
                ("traffic", None),
                ("test", Some("ip")),
                ("clashinfo", Some("systeminfo")),
            ]
        );
    }

    #[test]
    fn every_order_and_selection_fills_each_row_exactly_once() {
        // Every rotation of the cards, with every subset of them shown.
        for shift in 0..DEFAULT.len() {
            let mut order = DEFAULT;
            order.rotate_left(shift);
            for mask in 0..1_u32 << order.len() {
                let shown: Vec<_> = (0..order.len())
                    .filter(|i| mask & (1 << i) != 0)
                    .map(|i| order[i])
                    .collect();
                for wide in [false, true] {
                    let rows = pack(&shown, wide);
                    let placed: Vec<_> = rows
                        .iter()
                        .flat_map(|&(left, right)| [Some(left), right])
                        .flatten()
                        .collect();
                    assert_eq!(placed, shown);
                    for (left, right) in rows {
                        assert!(right.is_none() || (wide && left != "traffic" && right != Some("traffic")));
                    }
                }
            }
        }
    }
}
