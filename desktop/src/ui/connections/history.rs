use super::{Connections, Filter};
use crate::{
    config::{Config, IVerge},
    core::traffic_history::{self, Bytes, Group, Period, Route},
    ui::{
        kit::{button, column, empty, error, material, muted, row, run, tr},
        streams::bytes,
    },
    utils::window_manager::{WindowManager, WindowState},
};
use gpui::{
    Context, Div, IntoElement, ParentElement as _, Styled as _, Task, div, prelude::FluentBuilder as _, px, relative,
    uniform_list,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use std::{ops::Range, time::Duration};

#[derive(Default)]
pub(super) struct History {
    pub(super) enabled: bool,
    lookup_disabled: bool,
    busy: bool,
    confirm: bool,
    period: Period,
    group: Group,
    route: Route,
    rows: Vec<(String, Bytes)>,
    total: Bytes,
    ticker: Option<Task<()>>,
    generation: u64,
}

impl History {
    pub(super) fn stop(&mut self) {
        self.ticker = None;
        self.generation = self.generation.wrapping_add(1);
        self.confirm = false;
        self.rows.clear();
        self.total = Bytes::default();
    }
}

fn filtered(
    items: Vec<(Option<String>, Bytes)>,
    filter: &Filter,
    other: &str,
    unknown: &str,
) -> (Vec<(String, Bytes)>, Bytes) {
    let mut total = Bytes::default();
    let mut rows = Vec::new();
    for (name, value) in items {
        let label = match name {
            None => other.to_owned(),
            Some(name) if name.is_empty() => unknown.to_owned(),
            Some(name) => name,
        };
        if filter.matches(&label) {
            total.add(value);
            rows.push((label, value));
        }
    }
    rows.sort_unstable_by(|(a, x), (b, y)| y.total().cmp(&x.total()).then_with(|| a.cmp(b)));
    (rows, total)
}

fn picker<T: Copy + Eq + 'static, const N: usize>(
    id: &'static str,
    choices: [(T, String); N],
    selected: T,
    set: fn(&mut History, T),
    cx: &Context<Connections>,
) -> impl IntoElement + use<T, N> {
    let owner = cx.weak_entity();
    let label = choices
        .iter()
        .find(|(value, _)| *value == selected)
        .map_or_default(|(_, label)| label.clone());
    Button::new(id)
        .ghost()
        .border_1()
        .border_color(cx.theme().input)
        .h(px(30.))
        .child(
            row()
                .gap_1()
                .child(label)
                .child(material("ArrowDropDown", 18., cx.theme().muted_foreground)),
        )
        .dropdown_menu(move |mut menu, _, _| {
            for (value, title) in &choices {
                let value = *value;
                let owner = owner.clone();
                menu = menu.item(PopupMenuItem::new(title.clone()).checked(value == selected).on_click(
                    move |_, _, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            set(&mut view.history, value);
                            view.refresh_history(cx);
                            cx.notify();
                        });
                    },
                ));
            }
            menu
        })
}

fn amounts(value: Bytes, cx: &Context<Connections>) -> Div {
    row()
        .gap_2()
        .flex_shrink_0()
        .child(div().text_size(px(13.)).child(bytes(value.total())))
        .child(muted(format!("↓ {}", bytes(value.down)), cx).text_color(cx.theme().chart_1))
        .child(muted(format!("↑ {}", bytes(value.up)), cx).text_color(cx.theme().chart_2))
}

impl Connections {
    pub(super) fn start_history(&mut self, cx: &Context<Self>) {
        if self.history.ticker.is_some() {
            return;
        }
        self.history.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if !matches!(
                    WindowManager::get_main_window_state(),
                    WindowState::VisibleFocused | WindowState::VisibleUnfocused
                ) {
                    continue;
                }
                if this.update(cx, |view, cx| view.refresh_history(cx)).is_err() {
                    break;
                }
            }
        }));
        self.refresh_history(cx);
    }

    pub(super) fn refresh_history(&mut self, cx: &Context<Self>) {
        let h = &mut self.history;
        if h.ticker.is_none() || h.busy {
            return;
        }
        h.generation = h.generation.wrapping_add(1);
        let (generation, period, group, route) = (h.generation, h.period, h.group, h.route);
        let filter = self.filter.clone();
        let other = tr("connections.usage.other", "Other");
        let unknown = match group {
            Group::Apps => tr("connections.usage.unknownApp", "Unknown app"),
            Group::Sites => "—".to_owned(),
        };
        run(
            cx,
            async move {
                let items = traffic_history::totals(period, group, route).await;
                let lookup_disabled = group == Group::Apps
                    && Config::runtime()
                        .await
                        .data_arc()
                        .config
                        .as_ref()
                        .is_some_and(phoenix_config_render::process_lookup_disabled);
                Ok((filtered(items, &filter, &other, &unknown), lookup_disabled))
            },
            move |view, result, _| {
                if generation != view.history.generation {
                    return;
                }
                match result {
                    Ok(((rows, total), lookup_disabled)) => {
                        view.history.lookup_disabled = lookup_disabled;
                        view.history.rows = rows;
                        view.history.total = total;
                    }
                    Err(err) => error(err),
                }
            },
        );
    }

    fn change_history(&mut self, enabled: Option<bool>, cx: &mut Context<Self>) {
        if self.history.busy {
            return;
        }
        self.history.busy = true;
        self.history.confirm = false;
        self.history.generation = self.history.generation.wrapping_add(1);
        run(
            cx,
            async move {
                if let Some(enabled) = enabled {
                    crate::cmd::patch_verge_config(IVerge {
                        enable_traffic_history: Some(enabled),
                        ..IVerge::default()
                    })
                    .await?;
                } else {
                    traffic_history::clear().await?;
                }
                Ok(())
            },
            move |view, result, cx| {
                view.history.busy = false;
                if let Err(err) = result {
                    error(err);
                } else if enabled.is_none() {
                    view.history.rows.clear();
                    view.history.total = Bytes::default();
                }
                view.refresh_history(cx);
            },
        );
        cx.notify();
    }

    fn history_controls(&self, cx: &Context<Self>) -> Div {
        let h = &self.history;
        let enabled = h.enabled;
        let toggle = if enabled {
            tr("connections.usage.stop", "Stop recording")
        } else {
            tr("connections.usage.start", "Start recording")
        };
        let actions = row()
            .flex_wrap()
            .gap_2()
            .when(!enabled, |d| {
                d.child(muted(tr("connections.usage.off", "Recording is off"), cx))
            })
            .child(
                button("record-traffic", toggle)
                    .when(!enabled, |b| b.primary())
                    .disabled(h.busy)
                    .on_click(cx.listener(move |view, _, _, cx| view.change_history(Some(!enabled), cx))),
            )
            .child(
                button("clear-history", tr("connections.usage.clear", "Clear history"))
                    .ghost()
                    .disabled(h.busy)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.history.confirm = true;
                        cx.notify();
                    })),
            );
        column()
            .gap_1()
            .flex_shrink_0()
            .when(!enabled, |d| {
                d.child(muted(
                    tr(
                        "connections.usage.privacy",
                        "History lists visited sites and apps and stays on this PC for 30 days.",
                    ),
                    cx,
                ))
            })
            .when_else(
                h.confirm,
                |d| {
                    d.child(
                        row()
                            .flex_wrap()
                            .child(muted(
                                tr("connections.usage.confirm", "Delete all recorded traffic history?"),
                                cx,
                            ))
                            .child(
                                button("cancel-clear", tr("shared.actions.cancel", "Cancel")).on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.history.confirm = false;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                button("confirm-clear", tr("shared.actions.confirm", "Confirm"))
                                    .danger()
                                    .on_click(cx.listener(|view, _, _, cx| view.change_history(None, cx))),
                            ),
                    )
                },
                |d| d.child(actions),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_1()
                    .child(picker(
                        "usage-period",
                        [
                            (Period::Today, tr("connections.usage.today", "Today")),
                            (Period::Week, tr("connections.usage.week", "7 days")),
                            (Period::Month, tr("connections.usage.month", "30 days")),
                        ],
                        h.period,
                        |h, period| h.period = period,
                        cx,
                    ))
                    .child(picker(
                        "usage-group",
                        [
                            (Group::Sites, tr("connections.usage.sites", "Sites")),
                            (Group::Apps, tr("connections.usage.apps", "Apps")),
                        ],
                        h.group,
                        |h, group| h.group = group,
                        cx,
                    ))
                    .child(picker(
                        "usage-route",
                        [
                            (Route::All, tr("connections.usage.all", "All")),
                            (Route::Proxied, tr("connections.usage.proxied", "Proxied only")),
                            (Route::Direct, tr("connections.usage.direct", "Direct only")),
                        ],
                        h.route,
                        |h, route| h.route = route,
                        cx,
                    )),
            )
            .when(h.group == Group::Apps && h.lookup_disabled, |d| {
                d.child(muted(
                    tr(
                        "connections.usage.lookupOff",
                        "Process lookup is turned off in the configuration.",
                    ),
                    cx,
                ))
            })
            .child(
                row()
                    .justify_between()
                    .flex_wrap()
                    .py_1()
                    .child(tr("connections.usage.total", "Total"))
                    .child(amounts(h.total, cx)),
            )
    }

    pub(super) fn history_view(&self, cx: &Context<Self>) -> Div {
        let count = self.history.rows.len();
        column()
            .px_3()
            .py_2()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(self.history_controls(cx))
            .when_else(
                count == 0,
                |d| d.child(empty(cx)),
                |d| {
                    d.child(
                        uniform_list(
                            "usage-rows",
                            count,
                            cx.processor(|view, range: Range<usize>, _, cx| {
                                let rows = &view.history.rows;
                                let largest = rows.first().map_or(1, |(_, value)| value.total().max(1));
                                range
                                    .filter_map(|index| rows.get(index))
                                    .map(|(name, value)| {
                                        let fraction = value.total() as f32 / largest as f32;
                                        column()
                                            .h(px(44.))
                                            .justify_center()
                                            .gap_1()
                                            .child(
                                                row()
                                                    .child(div().min_w_0().flex_1().truncate().child(name.clone()))
                                                    .child(amounts(*value, cx)),
                                            )
                                            .child(
                                                div().h(px(3.)).w_full().bg(cx.theme().muted).rounded_full().child(
                                                    div()
                                                        .h_full()
                                                        .rounded_full()
                                                        .bg(cx.theme().primary)
                                                        .w(relative(fraction)),
                                                ),
                                            )
                                    })
                                    .collect()
                            }),
                        )
                        .flex_1()
                        .w_full()
                        .min_h_0(),
                    )
                },
            )
            .child(
                muted(
                    tr("connections.usage.sampling", "Very short connections may be missed."),
                    cx,
                )
                .flex_shrink_0(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_includes_localized_names_and_limits_sorted_totals() {
        let filter = Filter::Plain {
            query: "app".into(),
            case_sensitive: false,
        };
        let items = vec![
            (None, Bytes { down: 90, up: 5 }),
            (Some("App".into()), Bytes { down: 12, up: 0 }),
            (Some(String::new()), Bytes { down: 2, up: 11 }),
        ];
        let (rows, total) = filtered(items, &filter, "Other", "Unknown app");
        assert_eq!(total, Bytes { down: 14, up: 11 });
        assert_eq!(rows[0].0, "Unknown app");
        assert_eq!(rows[1].0, "App");
    }
}
