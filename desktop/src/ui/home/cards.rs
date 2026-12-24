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
    scroll::ScrollableElement as _,
};

use serde_json::Value;

use super::{Home, PRESET, Sort, visible};
use crate::{
    cmd,
    config::IVerge,
    core::{handle::Handle, manager::RunningMode},
    desktop,
    ui::{
        Page,
        kit::{column, error, material, muted, row, run, toggle, tr},
        proxies::model::{DelayTier, DelayValue, MemberEntry, tr_count},
        streams::bytes,
    },
};

/// `(home_cards key, settings label key, fallback)` in the default order.
pub(super) const CARD_SETTINGS: [(&str, &str, &str); 9] = [
    ("profile", "profile", "Profile Card"),
    ("proxy", "currentProxy", "Current Proxy Card"),
    ("network", "network", "Network Settings Card"),
    ("mode", "proxyMode", "Proxy Mode Card"),
    ("traffic", "traffic", "Traffic Stats Card"),
    ("test", "tests", "Website Tests Card"),
    ("ip", "ip", "IP Information Card"),
    ("clashinfo", "clashInfo", "Clash Info Cards"),
    ("systeminfo", "systemInfo", "System Info Cards"),
];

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
        CardMove::Up => ("card-up", IconName::ArrowUp, tr("home.page.settings.moveUp", "Move up")),
        _ => (
            "card-down",
            IconName::ArrowDown,
            tr("home.page.settings.moveDown", "Move down"),
        ),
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
            let (_, label, fallback) = CARD_SETTINGS.into_iter().find(|(card, ..)| *card == key)?;
            let label = tr(&format!("home.page.settings.cards.{label}"), fallback);
            let dragged = DraggedCard {
                key,
                label: label.clone().into(),
            };
            let (toggle_home, drop_home) = (home.clone(), home.clone());
            let checkbox = Checkbox::new(key)
                .checked(draft.get(key).and_then(Value::as_bool).unwrap_or(false))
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

fn outlined(id: &'static str, label: String, symbol: &str, cx: &App) -> Button {
    let primary = cx.theme().primary;
    Button::new(id)
        .ghost()
        .small()
        .h(px(30.))
        .px(px(10.))
        .rounded(px(8.))
        .bg(primary.opacity(0.06))
        .child(
            row()
                .gap(px(6.))
                .text_size(px(13.))
                .text_color(primary)
                .child(label)
                .child(material(symbol, 18., primary)),
        )
}

fn small_icon(id: impl Into<gpui::ElementId>, symbol: &str, label: String, cx: &App) -> Button {
    tinted_icon(id, symbol, label, cx.theme().foreground)
}

fn tinted_icon(id: impl Into<gpui::ElementId>, symbol: &str, label: String, color: Hsla) -> Button {
    let label: gpui::SharedString = label.into();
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

fn signal(value: DelayValue, cx: &App) -> (&'static str, Hsla, String) {
    let t = cx.theme();
    let key = |k: &str, f: &str| tr(&format!("home.components.currentProxy.status.{k}"), f);
    match value {
        DelayValue::Testing => ("SignalWifi0Bar", t.muted_foreground, key("testing", "Testing")),
        DelayValue::Untested => ("SignalWifi0Bar", t.muted_foreground, key("untested", "Not tested")),
        DelayValue::Error => ("WifiOff", t.danger, key("error", "Error")),
        DelayValue::Timeout => ("WifiOff", t.danger, key("timeout", "Timeout")),
        DelayValue::Measured(ms) if ms >= 500 => ("SignalWifi1Bar", t.danger, key("latencyHigh", "High latency")),
        DelayValue::Measured(ms) if ms >= 300 => {
            ("SignalWifi2Bar", t.warning, key("latencyMedium", "Moderate latency"))
        }
        DelayValue::Measured(ms) if ms >= 200 => ("SignalWifi3Bar", t.info, key("latencyGood", "Good latency")),
        DelayValue::Measured(_) => (
            "SignalWifi4Bar",
            t.success,
            key("latencyExcellent", "Excellent latency"),
        ),
    }
}

/// An outlined select with a floating label, opening a dropdown menu.
fn select(
    id: impl Into<gpui::ElementId>,
    label: String,
    display: AnyElement,
    disabled: bool,
    cx: &App,
    menu: impl Fn(gpui_component::menu::PopupMenu, &App) -> gpui_component::menu::PopupMenu + 'static,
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
        )
        .dropdown_menu(move |popup, window, cx| {
            menu(
                popup
                    .max_h(px(500.).min(window.viewport_size().height * 0.65))
                    .scrollable(true)
                    .min_w(px(220.)),
                cx,
            )
        });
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

pub(super) fn header(cx: &Context<Home>) -> Div {
    row()
        .gap(px(4.))
        .child(
            small_icon(
                "lightweight",
                "HistoryEduOutlined",
                tr("home.page.tooltips.lightweightMode", "LightWeight Mode"),
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                run(
                    cx,
                    async { Ok(cmd::entry_lightweight_mode().await?) },
                    |_, result, _| {
                        if let Err(err) = result {
                            error(err);
                        }
                    },
                )
            })),
        )
        .child(
            small_icon(
                "manual",
                "HelpOutlineRounded",
                tr("home.page.tooltips.manual", "Manual"),
                cx,
            )
            .on_click(|_, _, cx| cx.open_url("https://github.com/Georg1eWifey/clash-phoenix#readme")),
        )
        .child(
            small_icon(
                "home-settings",
                "SettingsOutlined",
                tr("home.page.tooltips.settings", "Home Settings"),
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
            .label(tr("shared.actions.resetToDefault", "Reset to Default"))
            .disabled(default_order)
            .on_click(move |_, _, cx| {
                let _ = reset_home.update(cx, |view, cx| view.reorder_cards(None, cx));
            });
        let (cancel_home, save_home) = (home.clone(), home.clone());
        let footer = row()
            .w_full()
            .justify_end()
            .gap(px(8.))
            .child(
                Button::new("cards-cancel")
                    .ghost()
                    .label(tr("shared.actions.cancel", "Cancel").to_uppercase())
                    .on_click(move |_, window, cx| {
                        let _ = cancel_home.update(cx, |view, _| view.cards_draft = None);
                        window.close_dialog(cx);
                    }),
            )
            .child(
                Button::new("cards-save")
                    .ghost()
                    .label(tr("shared.actions.save", "Save").to_uppercase())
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
                    .text_size(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("home.page.settings.title", "Home Settings")),
            )
            .bg(paper(cx))
            .child(list)
            .child(row().child(reset))
            .footer(footer)
    });
}

impl Home {
    pub(super) fn grid(&self, width: f32, cx: &Context<Self>) -> Div {
        let wide = width >= 900.;
        let small_header = wide && width < 1090.;
        let verge = std::sync::Arc::clone(&self.snapshot.verge);
        let mut shown = card_order(verge.home_cards.as_ref());
        shown.retain(|key| visible(&verge, key));
        let card = |key: &str| match key {
            "profile" => Some(self.profile_card(cx)),
            "proxy" => Some(self.node_card(small_header, cx)),
            "network" => Some(self.network_card(cx)),
            "mode" => Some(self.mode_card(cx)),
            "traffic" => Some(shell(
                icon_box("SpeedOutlined", cx.theme().secondary),
                title_text(tr("home.page.cards.trafficStats", "Traffic Stats")),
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
        let mut grid = column().w_full().gap(px(12.)).p(px(12.));
        for (left, right) in pack(&shown, wide) {
            grid = grid.child(
                row()
                    .items_stretch()
                    .gap(px(12.))
                    .children(card(left))
                    .children(right.and_then(card)),
            );
        }
        grid
    }

    fn profile_card(&self, cx: &Context<Self>) -> Div {
        let profiles = &self.snapshot.profiles;
        let current = profiles.current.as_ref().and_then(|uid| profiles.get_item(uid).ok());
        let t = cx.theme();
        let (muted_fg, primary) = (t.muted_foreground, t.primary);
        let Some(item) = current else {
            let hover = t.foreground.opacity(0.04);
            let mut import = tr("profiles.page.actions.import", "Import");
            // Chinese and Japanese put no space between words.
            if !import.ends_with(|c| matches!(c, '\u{3040}'..='\u{9fff}')) {
                import.push(' ');
            }
            import.push_str(&tr("profiles.page.title", "Profiles"));
            let empty = column()
                .gap(px(4.))
                .items_center()
                .py(px(19.))
                .rounded(px(8.))
                .cursor_pointer()
                .id("profile-empty")
                .hover(move |d| d.bg(hover))
                .child(material("CloudUploadOutlined", 60., primary).mb(px(16.)))
                .child(div().text_size(px(20.)).font_weight(FontWeight::MEDIUM).child(import))
                .child(
                    muted(
                        tr(
                            "profiles.components.card.labels.clickToImport",
                            "Click to import subscription",
                        ),
                        cx,
                    )
                    .text_size(px(14.)),
                )
                .on_click(|_, _, _| desktop::navigate(Page::Profiles));
            return shell(
                icon_box("CloudUploadOutlined", t.info),
                title_text(tr("profiles.page.title", "Profiles")),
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
        let line = |symbol: &str, label: String, value: String| {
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
            body = body.child(line("DnsOutlined", tr("shared.labels.from", "From"), host));
        } else if let Some(file) = item.file.as_deref() {
            body = body.child(line("DnsOutlined", tr("shared.labels.from", "From"), file.to_string()));
        }
        if let Some(updated) = item
            .updated
            .and_then(|t| i64::try_from(t).ok())
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        {
            let stamp = updated
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string();
            let updated = line(
                if self.updating_profile {
                    "HourglassEmptyRounded"
                } else {
                    "UpdateOutlined"
                },
                tr("shared.labels.updateTime", "Update Time"),
                stamp,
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
                        format!(
                            "{} · {}",
                            tr("proxies.page.title.default", "Proxy Groups"),
                            self.info.entries.len()
                        ),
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
                tr("shared.labels.usedTotal", "Used / Total"),
                format!("{} / {}", bytes(used), bytes(extra.total)),
            ));
            if extra.expire > 0
                && let Some(date) = i64::try_from(extra.expire)
                    .ok()
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            {
                body = body.child(line(
                    "EventOutlined",
                    tr("shared.labels.expireTime", "Expire Time"),
                    date.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string(),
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
            tr("layout.components.navigation.tabs.profiles", "Profiles"),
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
                tr("home.components.currentProxy.status.noProxyNode", "No proxy node"),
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
            Sort::Default => tr("proxies.page.tooltips.sortDefault", "Sort by default"),
            Sort::Delay => tr("proxies.page.tooltips.sortDelay", "Sort by delay"),
            Sort::Name => tr("proxies.page.tooltips.sortName", "Sort by name"),
        };
        let proxies = tr("layout.components.navigation.tabs.proxies", "Proxies");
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
                    tr("home.components.currentProxy.actions.refreshDelay", "Delay check"),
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
        let title = title_text(tr("home.components.currentProxy.title", "Current Node"));
        let icon = div().child(icon);
        if !self.info.loaded && self.snapshot.running() {
            return shell(icon, title, Some(action), div().h(px(56.)), cx);
        }
        if current.is_none() && (direct || selected.is_empty()) {
            return shell(
                icon,
                title,
                Some(action),
                div().py(px(24.)).text_center().text_color(muted_fg).child(tr(
                    "home.components.currentProxy.labels.noActiveNode",
                    "No active proxy node",
                )),
                cx,
            );
        }
        let mut chips = row().gap(px(4.)).flex_wrap().child(
            div()
                .mr(px(4.))
                .text_size(px(12.))
                .text_color(muted_fg)
                .child(current.as_ref().map_or_else(String::new, |m| m.proxy_type.clone())),
        );
        if global {
            chips = chips.child(chip(
                tr("home.components.currentProxy.labels.globalMode", "Global Mode"),
                Some(primary),
                cx,
            ));
        }
        if direct {
            chips = chips.child(chip(
                tr("home.components.currentProxy.labels.directMode", "Direct Mode"),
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
                                || {
                                    tr(
                                        "home.components.currentProxy.labels.noActiveNode",
                                        "No active proxy node",
                                    )
                                },
                                |m| m.name.clone(),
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
        let entry_label = tr(
            if entry.as_ref().is_some_and(|e| e.rule_count > 0) {
                "home.components.currentProxy.labels.ruleTarget"
            } else {
                "home.components.currentProxy.labels.group"
            },
            "Group",
        );
        let summary_of = |rule_count: usize, is_default: bool| {
            let count = tr_count(
                "home.components.currentProxy.labels.ruleCount",
                "{{count}} rules",
                rule_count,
            );
            if is_default {
                format!(
                    "{} · {count}",
                    tr("home.components.currentProxy.labels.defaultRoute", "Default")
                )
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
            move |mut menu, cx| {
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
                    let summary = (entry.rule_count > 0).then(|| summary_of(entry.rule_count, entry.is_default));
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
                    tr("home.components.currentProxy.labels.proxy", "Proxy")
                } else {
                    tr("home.components.currentProxy.labels.group", "Group")
                };
                let now = level.current.as_ref().map_or_else(String::new, |m| m.name.clone());
                let display = div()
                    .truncate()
                    .child(crate::ui::kit::name(now.clone()))
                    .into_any_element();
                let (home, group) = (cx.weak_entity(), level.group.clone());
                line = line.child(div().flex_1().min_w_0().child(select(
                    ("level-select", index),
                    label,
                    display,
                    direct,
                    cx,
                    move |mut menu, cx| {
                        let Some(owner) = home.upgrade() else { return menu };
                        let view = owner.read(cx);
                        let mut members: Vec<(MemberEntry, DelayValue)> = view
                            .members(&group)
                            .into_iter()
                            .map(|member| {
                                let delay = view.delay_of(&group, &member);
                                (member, delay)
                            })
                            .collect();
                        match view.sort {
                            Sort::Default => {}
                            Sort::Delay => {
                                members.sort_by(|a, b| a.1.compare(b.1, timeout).then_with(|| a.0.name.cmp(&b.0.name)))
                            }
                            Sort::Name => members.sort_by(|a, b| a.0.name.cmp(&b.0.name)),
                        }
                        for (member, delay) in members {
                            let color = delay_color(delay, timeout, cx);
                            let (home, group) = (home.clone(), group.clone());
                            let checked = member.name == now;
                            let selectable = !member.is_unresolved();
                            let (name, kind) = (member.name.clone(), member.proxy_type.clone());
                            let label = if PRESET.contains(&name.as_str()) {
                                String::new()
                            } else {
                                delay.format_label(timeout)
                            };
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
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(kind.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(12.))
                                                .text_color(color.unwrap_or(cx.theme().muted_foreground))
                                                .child(label.clone()),
                                        )
                                })
                                .checked(checked)
                                .disabled(!selectable)
                                .on_click(move |_, _, cx| {
                                    let _ = home.update(cx, |view, cx| {
                                        view.select_member(group.clone(), member.name.clone(), cx)
                                    });
                                }),
                            );
                        }
                        menu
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
        label: String,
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

    fn description(text: String, help: Option<String>, cx: &App) -> Div {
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
                        tr("settings.sections.system.toggles.systemProxy", "System Proxy"),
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
                        tr("settings.sections.system.toggles.tunMode", "Tun Mode"),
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
        let key = |k: &str, f: &str| tr(&format!("home.components.proxyTun.status.{k}"), f);
        let (text, tip) = if self.tun_tab {
            (
                if !capable {
                    key("tunModeServiceRequired", "TUN Mode Service Required")
                } else if tun_on {
                    key("tunModeEnabled", "TUN Mode Enabled")
                } else {
                    key("tunModeDisabled", "TUN Mode Disabled")
                },
                tr("home.components.proxyTun.tooltips.tunMode", "TUN Mode Intercept Info"),
            )
        } else {
            (
                if sys_on {
                    key("systemProxyEnabled", "System Proxy Enabled")
                } else {
                    key("systemProxyDisabled", "System Proxy Disabled")
                },
                tr("home.components.proxyTun.tooltips.systemProxy", "System Proxy Info"),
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
            tr("settings.sections.proxyControl.fields.tunMode", "Tun Mode")
        } else {
            tr("settings.sections.proxyControl.fields.systemProxy", "System Proxy")
        };
        let enabled = !self.mutation && self.snapshot.ready && (tun || !self.snapshot.state.op_in_flight);
        let warning = t.warning;
        let control = row()
            .gap_0()
            .h(px(44.))
            .pl(px(8.))
            .rounded(px(6.))
            .when(active, |r| r.bg(success.opacity(0.07)))
            .child(material(glyph, 24., glyph_color))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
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
                        tr(
                            "settings.sections.proxyControl.tooltips.tunUnavailable",
                            "TUN requires Service Mode or Admin Mode",
                        ),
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
                            cmd::patch_verge_config(IVerge {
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
                            cmd::patch_verge_config(IVerge {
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
            title_text(tr("home.page.cards.networkSettings", "Network Settings")),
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
                ("rule", "MultipleStopRounded", "Rule"),
                ("global", "LanguageRounded", "Global"),
                ("direct", "DirectionsRounded", "Direct"),
            ]
            .into_iter()
            .map(|(mode, symbol, fallback)| {
                let active = mode == current;
                self.segment_button(
                    mode,
                    symbol,
                    tr(&format!("home.components.clashMode.labels.{mode}"), fallback),
                    active,
                    None,
                    cx,
                )
                .py(px(10.))
                .when(active, |d| d.child(Self::connector(16., cx)))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if running && !view.snapshot.mode.eq_ignore_ascii_case(mode) {
                        view.write(cx, cmd::patch_clash_mode(mode.to_string()));
                    }
                }))
            }),
        );
        let description = if running || !current.is_empty() {
            tr(&format!("home.components.clashMode.descriptions.{current}"), &current)
        } else {
            tr(
                "home.components.clashMode.errors.communication",
                "Core communication error",
            )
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
            title_text(tr("home.page.cards.proxyMode", "Proxy Mode")),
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
                small_icon(
                    "tests-all",
                    "NetworkCheck",
                    tr("tests.page.actions.testAll", "Test All"),
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    for index in 0..view.sites.len() {
                        let url = view.sites[index].url.clone();
                        view.test_site(url, cx);
                    }
                })),
            )
            .child(
                small_icon(
                    "tests-add",
                    "Add",
                    tr("tests.modals.test.title.create", "Create Test"),
                    cx,
                )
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
                    None => (tr("tests.components.item.actions.test", "Test"), primary),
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
            title_text(tr("home.components.tests.title", "Website Tests")),
            Some(action),
            body,
            cx,
        )
    }

    fn ip_card(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (muted_fg, danger) = (t.muted_foreground, t.danger);
        let action = small_icon(
            "ip-refresh",
            "RefreshOutlined",
            tr("shared.actions.refresh", "Refresh"),
            cx,
        )
        .on_click(cx.listener(|view, _, _, cx| view.lookup_ip(cx)))
        .into_any_element();
        let title = title_text(tr("home.components.ipInfo.title", "IP Information"));
        let icon = icon_box("LocationOnOutlined", t.info);
        let item = |label: String, value: String| {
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
                .unwrap_or_else(|| tr("home.components.ipInfo.errors.load", "Failed to get IP info"));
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
                        .label(tr("shared.actions.retry", "Retry").to_uppercase())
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
                                    .text_size(px(12.))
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
                                .child(
                                    Some(get(|i| i.country.clone()))
                                        .filter(|c| !c.is_empty())
                                        .unwrap_or_else(|| tr("home.components.ipInfo.labels.unknown", "Unknown")),
                                ),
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
                                .child(format!("{}:", tr("home.components.ipInfo.labels.ip", "IP"))),
                        )
                        .child(div().min_w_0().truncate().text_size(px(12.)).child(address))
                        .child(
                            small_icon(
                                "ip-visibility",
                                if self.show_ip {
                                    "VisibilityOffOutlined"
                                } else {
                                    "VisibilityOutlined"
                                },
                                tr("home.components.ipInfo.labels.ip", "IP"),
                                cx,
                            )
                            .size(px(24.))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.show_ip = !view.show_ip;
                                cx.notify();
                            })),
                        ),
                )
                .child(item(
                    tr("home.components.ipInfo.labels.asn", "ASN"),
                    get(|i| i.asn.clone()),
                ));
            let right = column()
                .gap(px(8.))
                .flex_1()
                .min_w_0()
                .child(item(
                    tr("home.components.ipInfo.labels.isp", "ISP"),
                    get(|i| i.isp.clone()),
                ))
                .child(item(
                    tr("home.components.ipInfo.labels.org", "ORG"),
                    get(|i| i.organization.clone()),
                ))
                .child(item(
                    tr("home.components.ipInfo.labels.location", "Location"),
                    get(|i| i.location.clone()),
                ))
                .child(item(
                    tr("home.components.ipInfo.labels.timezone", "Timezone"),
                    get(|i| i.timezone.clone()),
                ));
            let remaining = ip
                .map_or(super::IP_REFRESH, |i| {
                    super::IP_REFRESH.saturating_sub(i.checked.elapsed())
                })
                .as_secs();
            let refresh = format!(
                "{}{}",
                tr("home.components.ipInfo.labels.autoRefresh", "Auto refresh"),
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
        let uptime = phoenix_sysinfo::get_app_uptime().as_secs();
        let value = |v: String| if v.is_empty() { "-".to_owned() } else { v };
        let port = self.info.proxy.mixed_port;
        let rows = [
            (
                tr("home.components.clashInfo.fields.coreVersion", "Core Version"),
                value(self.info.version.clone()),
            ),
            (
                tr(
                    "home.components.clashInfo.fields.systemProxyAddress",
                    "System Proxy Address",
                ),
                value(self.info.proxy.address.clone()),
            ),
            (
                tr("home.components.clashInfo.fields.mixedPort", "Mixed Port"),
                if port == 0 { "-".into() } else { port.to_string() },
            ),
            (
                tr("home.components.clashInfo.fields.uptime", "Uptime"),
                format!("{}:{:02}:{:02}", uptime / 3600, (uptime / 60) % 60, uptime % 60),
            ),
            (
                tr("home.components.clashInfo.fields.rulesCount", "Rules Count"),
                self.info.rules.len().to_string(),
            ),
        ];
        let action = small_icon(
            "restart-core",
            "RestartAltRounded",
            tr("shared.actions.restart", "Restart"),
            cx,
        )
        .loading(self.restarting)
        .on_click(cx.listener(|view, _, _, cx| view.restart_core(cx)))
        .into_any_element();
        shell(
            icon_box("DeveloperBoardOutlined", t.warning),
            title_text(tr("home.components.clashInfo.title", "Clash Info")),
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
        let badge = |k: &str, f: &str| tr(&format!("home.components.systemInfo.badges.{k}"), f);
        let (icons, mode_text): (Vec<&str>, String) = match state.mode {
            RunningMode::NotRunning => (vec!["PauseCircleOutlined"], badge("notRunning", "Core Not Running")),
            RunningMode::Service if state.is_admin => (
                vec!["AdminPanelSettingsOutlined", "DnsOutlined"],
                badge("adminServiceMode", "Admin + Service Mode"),
            ),
            RunningMode::Service => (vec!["DnsOutlined"], badge("serviceMode", "Service Mode")),
            RunningMode::Sidecar if state.is_admin => (
                vec!["AdminPanelSettingsOutlined"],
                badge("adminMode", "Administrator Mode"),
            ),
            RunningMode::Sidecar => (vec!["ExtensionOutlined"], badge("sidecarMode", "User Mode")),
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
                            cmd::install_service().await?;
                            cmd::restart_core().await?;
                            Ok(Snapshot::read().await)
                        },
                        |view, result, cx| match result {
                            Ok(snapshot) => view.refresh(snapshot, cx),
                            Err(err) => error(err),
                        },
                    );
                    let _ = view;
                }))
            });
        let launch = self.snapshot.verge.enable_auto_launch.unwrap_or(false);
        let launch_chip = chip(
            if launch {
                tr("shared.statuses.enabled", "Enabled")
            } else {
                tr("shared.statuses.disabled", "Disabled")
            },
            launch.then_some(success),
            cx,
        )
        .id("auto-launch")
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            view.write(
                cx,
                cmd::patch_verge_config(IVerge {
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
                tr("home.components.systemInfo.fields.osInfo", "OS Info"),
                div().child(self.os.clone()).into_any_element(),
            ),
            (
                tr("home.components.systemInfo.fields.autoLaunch", "Auto Launch"),
                launch_chip.into_any_element(),
            ),
            (
                tr("home.components.systemInfo.fields.runningMode", "Running Mode"),
                mode.into_any_element(),
            ),
            (
                tr("home.components.systemInfo.fields.lastCheckUpdate", "Last Check Update"),
                update.into_any_element(),
            ),
            (
                tr("home.components.systemInfo.fields.vergeVersion", "Phoenix Version"),
                div()
                    .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .into_any_element(),
            ),
        ];
        let action = small_icon(
            "system-settings",
            "SettingsOutlined",
            tr("home.components.systemInfo.actions.settings", "Settings"),
            cx,
        )
        .on_click(|_, _, _| desktop::navigate(Page::Settings))
        .into_any_element();
        let _ = muted_fg;
        shell(
            icon_box("InfoOutlined", t.danger),
            title_text(tr("home.components.systemInfo.title", "System Info")),
            Some(action),
            info_rows(rows, cx),
            cx,
        )
    }
}

use super::Snapshot;

fn info_rows(rows: Vec<(String, AnyElement)>, cx: &App) -> Div {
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
