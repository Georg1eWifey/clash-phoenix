use super::ProxiesPage;
use super::delay::GroupDelays;
use super::model::{
    ClashModeKind, DelayTier, DelayValue, GroupHeadState, GroupSummary, Member, ProxyEmptyReason, SortKind,
    effective_latency_timeout, is_chain_node_name, is_selectable_group_type, member_at, policy_tooltip,
    strategy_tooltip,
};
use crate::feat::latency::Target;
use crate::ui::kit::{name as label_text, tr};
use crate::ui::motion;
use gpui::{
    AnyElement, App, Context, Div, Easing, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Svg,
    TimedTransformation, Transformation, UniformListScrollHandle, div, prelude::FluentBuilder as _, px, svg,
    uniform_list,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, IconNamed as _, Selectable as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::Input,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex,
};
use phoenix_proxy_view::ProxyViewProviderState;
use std::{ops::Range, time::Duration};

/// What every card of one rendered node list shares.
struct NodeList<'a> {
    group: &'a GroupSummary,
    group_name: SharedString,
    selectable: bool,
    delays: GroupDelays<'a>,
    columns: usize,
    show_detail: bool,
    row_height: f32,
}

const COMPACT_BREAKPOINT_PX: f32 = 700.0;
const SIDEBAR_WIDTH_PX: f32 = 224.0;
const GROUP_ROW_HEIGHT_PX: f32 = 58.0;

pub(super) fn delay_color(tier: DelayTier, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tier {
        DelayTier::Good => theme.success,
        DelayTier::Primary => theme.primary,
        DelayTier::Warn => theme.warning,
        DelayTier::Bad => theme.danger,
        DelayTier::Neutral => theme.muted_foreground,
    }
}

/// Looks like `Spinner`, but turns in the painted scene. `Spinner` redraws the page on every display frame.
pub(super) fn spinner(size: f32, color: Hsla) -> Svg {
    let turn = TimedTransformation::rotation(Duration::from_millis(800), Transformation::default());
    svg()
        .path(IconName::Loader.path())
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
        .with_timed_transformation(turn.with_easing(Easing::EaseInOut))
}

/// A primary button in its loading look, around [`spinner`] instead of the redrawing one `loading` brings.
pub(super) fn batch_progress_button(id: &'static str, done: usize, total: usize, cx: &App) -> Button {
    let theme = cx.theme();
    let (fill, text) = (theme.button_primary, theme.button_primary_foreground);
    let label = SharedString::from(format!("{done}/{total}"));
    Button::new(id)
        .small()
        .custom(ButtonCustomVariant::new(cx).foreground(text).hover(fill).active(fill))
        .bg(fill)
        .opacity(0.8)
        .accessibility_label(label.clone())
        .child(spinner(14., text))
        .child(label)
}

/// The icons Clash Verge uses for these actions, in the same order on the toolbar.
pub(super) const PING: &str = "material/NetworkCheckRounded.svg";

pub(super) const fn sort_icon(sort: SortKind) -> &'static str {
    match sort {
        SortKind::Default => "material/SortRounded.svg",
        SortKind::Delay => "material/AccessTimeRounded.svg",
        SortKind::Name => "material/SortByAlphaRounded.svg",
    }
}

/// A square toolbar button. A filled one marks an option that is switched on.
pub(super) fn tool_button(id: &'static str, icon: impl Into<SharedString>, active: bool, cx: &App) -> Button {
    let theme = cx.theme();
    let (color, tint) = if active {
        (theme.primary_foreground, theme.primary_foreground.opacity(0.18))
    } else {
        (theme.foreground, theme.primary.opacity(0.24))
    };
    let button = Button::new(id)
        .small()
        .size(px(28.))
        .p_0()
        .rounded(px(7.))
        .child(motion::icon(icon, 18., 28., 7., color).tint(tint));
    if active { button.primary() } else { button.ghost() }
}

/// `uniform_list` builds row 0 twice per frame only to learn its height. These rows have a fixed height,
/// so a blank one will do. A viewport this tall always paints more than one row, never row 0 alone.
pub(super) fn only_measures(
    scroll: &UniformListScrollHandle,
    range: &Range<usize>,
    row_count: usize,
    row_height: f32,
) -> bool {
    let viewport = scroll.0.borrow().last_item_size;
    *range == (0..1) && row_count > 1 && viewport.is_some_and(|size| size.item.height > px(row_height * 2.))
}

/// Connected mode controls with a filled selection.
fn outlined_group(
    id: &'static str,
    items: Vec<(String, Option<&'static str>, bool, bool)>,
    compact: bool,
    cx: &App,
    on_click: impl Fn(&usize, &mut gpui::Window, &mut App) + 'static,
) -> Div {
    let primary = cx.theme().primary;
    let border = primary.opacity(0.5);
    let on_click = std::rc::Rc::new(on_click);
    let slots = motion::Slots::default();
    let current = items.iter().position(|(_, _, selected, _)| *selected);
    h_flex()
        .on_children_prepainted({
            let slots = std::rc::Rc::clone(&slots);
            move |bounds, _, _| *slots.borrow_mut() = bounds
        })
        .h(px(31.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .children(current.map(|index| motion::slide(id, &slots, index, primary, 0.)))
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, icon, selected, enabled))| {
                    let fg: Hsla = if selected {
                        cx.theme().primary_foreground
                    } else if enabled {
                        primary
                    } else {
                        primary.opacity(0.4)
                    };
                    let on_click = std::rc::Rc::clone(&on_click);
                    h_flex()
                        .id((id, index))
                        .h_full()
                        .gap(px(6.))
                        .px(px(10.))
                        .text_size(px(13.))
                        .text_color(fg)
                        .when(index > 0, |d| d.border_l_1().border_color(border))
                        .relative()
                        .child(motion::wash(primary.opacity(0.16), 0.).enabled(enabled && !selected))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .on_click(move |_, window, cx| on_click(&index, window, cx))
                        })
                        .children(icon.map(|name| crate::ui::kit::material(name, 18., fg)))
                        .when(icon.is_some(), |d| {
                            let caption = label.clone();
                            d.tooltip(move |window, cx| Tooltip::new(caption.clone()).build(window, cx))
                        })
                        .when(!compact || icon.is_none(), |d| d.child(label))
                }),
        )
}

pub(super) fn micro_tag(label: impl Into<SharedString>, color: Hsla, bg: Hsla, border: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(10.))
        .line_height(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(label_text(label))
}

impl ProxiesPage {
    /// Page title, with the chain-mode warning the original shows beside it.
    pub(super) fn render_title(&self, cx: &Context<Self>) -> AnyElement {
        if !self.chain_mode {
            return tr("proxies.page.title.default", "Proxy Groups").into_any_element();
        }
        let warning = cx.theme().warning;
        let tip = tr("proxies.page.chain.warning", "");
        h_flex()
            .gap(px(6.))
            .child(tr("proxies.page.title.chainMode", "Proxy Chain Mode"))
            .child(
                div()
                    .id("chain-warning")
                    .child(crate::ui::kit::material("WarningRounded", 20., warning))
                    .when(!tip.is_empty(), |d| {
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    }),
            )
            .into_any_element()
    }

    /// Header actions: providers, the outlined mode group and the chain proxy toggle.
    pub(super) fn render_top_bar(&self, width: f32, cx: &Context<Self>) -> Div {
        let active_mode = self.effective_mode();
        let providers = self.proxy_view.as_ref().map_or(&[][..], |v| v.providers.as_slice());
        let provider_unavailable = self
            .proxy_view
            .as_ref()
            .is_some_and(|v| v.provider_state == ProxyViewProviderState::Unavailable);
        let show_providers = !providers.is_empty() || provider_unavailable;
        let compact = width < if show_providers { 790. } else { 570. };
        let chain_entries = self.chain_overview_entries();
        let active_chain_count = chain_entries.iter().filter(|e| e.active).count();

        h_flex()
            .gap(px(8.))
            .when(show_providers, |this| {
                let label = tr("proxies.page.provider.title", "Proxy Provider");
                this.child(outlined_group(
                    "providers",
                    vec![(label.to_uppercase(), Some("DnsOutlined"), false, !provider_unavailable)],
                    compact,
                    cx,
                    cx.listener(|this, _: &usize, _, cx| {
                        this.providers_open = true;
                        cx.notify();
                    }),
                ))
            })
            .child(outlined_group(
                "clash-mode",
                ClashModeKind::ALL
                    .iter()
                    .map(|mode| {
                        (
                            tr(&format!("proxies.page.modes.{}", mode.as_str()), &mode.label()),
                            None,
                            active_mode == Some(*mode),
                            true,
                        )
                    })
                    .collect(),
                compact,
                cx,
                cx.listener(|this, index: &usize, _, cx| {
                    if let Some(&mode) = ClashModeKind::ALL.get(*index) {
                        this.change_mode(mode, cx);
                    }
                }),
            ))
            .child(self.render_chain_header_controls(active_chain_count, !chain_entries.is_empty(), compact, cx))
    }

    fn render_chain_header_controls(
        &self,
        active_chain_count: usize,
        has_saved_chains: bool,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let mut label = tr("proxies.page.actions.toggleChain", "Chain Proxy");
        if active_chain_count > 0 {
            label = format!("{label} ({active_chain_count})");
        }
        let chain_mode = self.chain_mode;
        let main_btn = outlined_group(
            "chain",
            vec![(
                label.to_uppercase(),
                Some(if chain_mode { "LanRounded" } else { "LanOutlined" }),
                chain_mode,
                true,
            )],
            compact,
            cx,
            cx.listener(move |this, _: &usize, window, cx| {
                if this.chain_mode || active_chain_count > 0 {
                    let next = !this.chain_mode;
                    this.set_chain_mode(next, window, cx);
                } else {
                    this.chain_confirm_enable_open = true;
                    cx.notify();
                }
            }),
        );
        h_flex().gap(px(2.)).child(main_btn).when(has_saved_chains, |this| {
            this.child(
                Button::new("open-chain-overview")
                    .small()
                    .compact()
                    .ghost()
                    .icon(Icon::new(IconName::ChevronDown))
                    .tooltip(tr("proxies.page.chain.overview", "Proxy chains"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chain_overview_open = true;
                        this.chain_clear_unused_confirm = None;
                        cx.notify();
                    })),
            )
        })
    }

    pub(super) fn render_normal_workspace(&self, viewport_width: f32, cx: &Context<Self>) -> AnyElement {
        let compact = viewport_width < COMPACT_BREAKPOINT_PX;
        let columns = self.effective_columns(viewport_width, !compact);

        if compact {
            v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .gap(px(8.))
                .pt(px(8.))
                .child(self.render_compact_group_strip(cx))
                .child(self.render_active_group_pane(columns, cx))
                .into_any_element()
        } else {
            h_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .items_stretch()
                .gap(px(10.))
                .pt(px(8.))
                .child(self.render_group_rail(cx))
                .child(self.render_active_group_pane(columns, cx))
                .into_any_element()
        }
    }

    fn render_group_rail(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let group_count = self.visible_groups.len();
        let hidden_count = self.hidden_groups_count;

        v_flex()
            .w(px(SIDEBAR_WIDTH_PX))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .overflow_hidden()
            .child(
                h_flex()
                    .px(px(10.))
                    .py(px(7.))
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(tr("proxies.page.rules.title", "Proxy Group")),
                    )
                    .child(micro_tag(
                        group_count.to_string(),
                        theme.muted_foreground,
                        theme.muted,
                        theme.border,
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        uniform_list(
                            "proxy-group-rail",
                            group_count,
                            cx.processor(move |this, range: Range<usize>, _window, cx| {
                                if only_measures(&this.group_scroll, &range, group_count, GROUP_ROW_HEIGHT_PX) {
                                    return vec![div().h(px(GROUP_ROW_HEIGHT_PX))];
                                }
                                range
                                    .filter_map(|ix| {
                                        let group = this.visible_groups.get(ix)?;
                                        Some(this.render_group_rail_item(ix, group, cx))
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.group_scroll)
                        .on_scroll(self.group_wheel.listener(&self.group_scroll.0.borrow().base_handle, cx))
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.group_scroll),
            )
            .when(hidden_count > 0, |this| {
                let label = if self.show_hidden_groups {
                    format!("Hide hidden ({hidden_count})")
                } else {
                    format!("Show hidden ({hidden_count})")
                };
                this.child(
                    div().p(px(6.)).border_t_1().border_color(theme.border).child(
                        Button::new("toggle-hidden-groups")
                            .xsmall()
                            .ghost()
                            .w_full()
                            .icon(Icon::new(if self.show_hidden_groups {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            }))
                            .label(label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_hidden_groups = !this.show_hidden_groups;
                                this.rebuild_derived();
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    fn render_group_rail_item(&self, index: usize, group: &GroupSummary, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let selected = self.active_group.as_deref() == Some(group.name.as_str());
        let timeout_ms = effective_latency_timeout(self.verge.as_deref().map(Box::as_ref));
        let current_delay = group.now.as_deref().map_or(DelayValue::Untested, |now| {
            self.delays
                .group(&group.name, timeout_ms)
                .node(now, group.now_provider.as_deref(), group.now_history_delay)
        });
        let batch_running = self.active_batches.contains_key(&group.name);
        let name = SharedString::from(group.name.as_str());
        let hover_name = name.clone();
        let click_name = name.clone();
        let active_subtitle = group
            .chain_active_path
            .as_deref()
            .or(group.now.as_deref())
            .unwrap_or("-");

        let bg = if selected {
            theme.primary.opacity(if theme.is_dark() { 0.18 } else { 0.10 })
        } else {
            theme.transparent
        };
        let border = if selected {
            theme.primary.opacity(0.55)
        } else {
            theme.transparent
        };

        div().w_full().h(px(GROUP_ROW_HEIGHT_PX)).px(px(6.)).py(px(3.)).child(
            v_flex()
                .id(("group-rail-item", index))
                .size_full()
                .justify_between()
                .px(px(8.))
                .py(px(5.))
                .rounded(px(7.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .cursor_pointer()
                .relative()
                .child(motion::wash(theme.primary.opacity(0.12), 7.).enabled(!selected))
                .on_hover(cx.listener(move |this, entering: &bool, window, cx| {
                    // Moving down the rail, the row entered is reported before the row left.
                    if !*entering && this.group_hover.as_ref().is_some_and(|(row, _)| *row != index) {
                        return;
                    }
                    this.group_hover = None;
                    let Some(verge) = this.verge.as_ref() else {
                        return;
                    };
                    if *entering && !selected && verge.enable_hover_jump_navigator.unwrap_or(true) {
                        let delay = verge.hover_jump_navigator_delay.unwrap_or(280);
                        let name = hover_name.clone();
                        let jump = cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(delay))
                                .await;
                            let _ = this.update_in(cx, |view, window, cx| {
                                if view.active && !view.chain_mode && view.visible_groups.iter().any(|g| name == g.name)
                                {
                                    view.select_active_group(name.to_string(), window, cx);
                                }
                            });
                        });
                        this.group_hover = Some((index, jump));
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.group_hover = None;
                    this.select_active_group(click_name.to_string(), window, cx);
                }))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected { theme.primary } else { theme.foreground })
                                .child(label_text(name)),
                        )
                        .when(group.chain_active_path.is_some(), |this| {
                            this.child(Icon::new(IconName::Network).xsmall().text_color(theme.primary))
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(group.member_count.to_string()),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(label_text(SharedString::from(active_subtitle))),
                        )
                        .when(batch_running, |this| this.child(spinner(12., theme.foreground)))
                        .when(!batch_running && current_delay != DelayValue::Untested, |this| {
                            let tier = current_delay.tier(timeout_ms);
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(delay_color(tier, cx))
                                    .child(current_delay.format_label(timeout_ms)),
                            )
                        }),
                ),
        )
    }

    fn render_compact_group_strip(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        div()
            .w_full()
            .flex_shrink_0()
            .pb(px(4.))
            .child(
                h_flex()
                    .id("compact-group-strip")
                    .w_full()
                    .gap(px(6.))
                    .overflow_x_scroll()
                    .children(self.visible_groups.iter().enumerate().map(|(ix, group)| {
                        let selected = self.active_group.as_deref() == Some(group.name.as_str());
                        let name = group.name.clone();
                        let label = format!("{} ({})", group.name, group.member_count);
                        let mut btn = Button::new(("compact-group", ix))
                            .small()
                            .accessibility_label(label.clone())
                            .child(label_text(label))
                            .selected(selected);
                        btn = if selected { btn.primary() } else { btn.ghost() };
                        btn.on_click(cx.listener(move |this, _, window, cx| {
                            this.select_active_group(name.clone(), window, cx);
                        }))
                    })),
            )
            .border_b_1()
            .border_color(theme.border)
    }

    fn render_active_group_pane(&self, columns: usize, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let Some(group) = self.active_group_summary() else {
            return v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(div().text_size(px(13.)).text_color(theme.muted_foreground).child(tr(
                    "proxies.page.empty.noAvailableGroups",
                    "No proxy groups are available",
                )));
        };

        let head = self.head_state_for(&group.name);
        let row_count = self.rows.len().div_ceil(columns.max(1));
        let row_height = if columns == 1 {
            46.0
        } else if head.show_detail {
            66.0
        } else {
            46.0
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .child(self.render_group_header(group, group.member_count, self.rows.len(), cx))
            .child(self.render_group_toolbar(group, &head, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(8.))
                    .pt(px(6.))
                    .when(self.rows.is_empty(), |this| this.child(self.render_empty_members(cx)))
                    .when(!self.rows.is_empty(), |this| {
                        this.child(
                            uniform_list(
                                ("proxy-nodes", self.node_list_id),
                                row_count,
                                cx.processor(move |this, range: Range<usize>, _window, cx| {
                                    let this = &*this;
                                    if only_measures(&this.node_scroll, &range, row_count, row_height) {
                                        return vec![div().h(px(row_height))];
                                    }
                                    let Some(group) = this.active_group_summary() else {
                                        return Vec::new();
                                    };
                                    let Some((view, raw_group)) = this.group_view(&group.name) else {
                                        return Vec::new();
                                    };
                                    let timeout_ms = effective_latency_timeout(this.verge.as_deref().map(Box::as_ref));
                                    let list = NodeList {
                                        group,
                                        group_name: SharedString::from(group.name.as_str()),
                                        selectable: is_selectable_group_type(&group.proxy_type),
                                        delays: this.delays.group(&group.name, timeout_ms),
                                        columns,
                                        show_detail: this.head_state_for(&group.name).show_detail,
                                        row_height,
                                    };
                                    let rows = this.rows.chunks(columns.max(1)).skip(range.start).take(range.len());
                                    rows.map(|row| {
                                        let members = row.iter().filter_map(|index| member_at(view, raw_group, *index));
                                        this.render_node_row(&list, members, cx)
                                    })
                                    .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.node_scroll)
                            .on_scroll(self.node_wheel.listener(&self.node_scroll.0.borrow().base_handle, cx))
                            .size_full(),
                        )
                        .vertical_scrollbar(&self.node_scroll)
                    }),
            )
    }

    fn render_group_header(
        &self,
        group: &GroupSummary,
        total_count: usize,
        visible_count: usize,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let timeout_ms = effective_latency_timeout(self.verge.as_deref().map(Box::as_ref));
        let active_label = group
            .chain_active_path
            .as_deref()
            .or(group.now.as_deref())
            .unwrap_or("-");
        let active_delay = group.now.as_deref().map_or(DelayValue::Untested, |now| {
            self.delays
                .group(&group.name, timeout_ms)
                .node(now, group.now_provider.as_deref(), group.now_history_delay)
        });
        let strategy_hint = strategy_tooltip(&group.proxy_type);
        let fixed_name = group.fixed.clone();
        let group_name_for_unfix = group.name.clone();
        let count_text = if visible_count == total_count {
            format!("{total_count}")
        } else {
            format!("{visible_count} / {total_count}")
        };
        let auto_delay_on = self
            .verge
            .as_ref()
            .and_then(|v| v.enable_auto_delay_detection)
            .unwrap_or(false);

        h_flex()
            .w_full()
            .flex_shrink_0()
            .px(px(12.))
            .py(px(8.))
            .justify_between()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.30))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(200.))
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(label_text(group.name.clone())),
                    )
                    .child(
                        div()
                            .id("group-strategy-badge")
                            .flex_shrink_0()
                            .when_some(strategy_hint, |this, hint| {
                                this.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                            })
                            .child(micro_tag(
                                group.proxy_type.clone(),
                                theme.primary,
                                theme.primary.opacity(0.10),
                                theme.primary.opacity(0.35),
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(label_text(active_label.to_owned())),
                    )
                    .when(active_delay != DelayValue::Untested, |this| {
                        let tier = active_delay.tier(timeout_ms);
                        let color = delay_color(tier, cx);
                        this.child(micro_tag(
                            active_delay.format_label(timeout_ms),
                            color,
                            color.opacity(0.10),
                            color.opacity(0.30),
                        ))
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .when_some(fixed_name, |this, fixed| {
                        let label = tr("proxies.page.labels.pinnedTo", "Pinned: {{name}}").replace("{{name}}", &fixed);
                        let tip = tr(
                            "proxies.page.tooltips.unpin",
                            "You pinned this group to one node. Click to let it choose by itself again.",
                        );
                        let unfix_group = group_name_for_unfix.clone();
                        this.child(
                            Button::new("unfix-active-group")
                                .xsmall()
                                .warning()
                                .outline()
                                .child(div().max_w(px(180.)).truncate().child(label_text(label)))
                                .tooltip(tip)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.switch_node(unfix_group.clone(), fixed.clone(), true, cx);
                                })),
                        )
                    })
                    .when(auto_delay_on, |this| {
                        this.child(micro_tag(
                            "Auto",
                            theme.info,
                            theme.info.opacity(0.10),
                            theme.info.opacity(0.30),
                        ))
                    })
                    .child(micro_tag(count_text, theme.muted_foreground, theme.muted, theme.border)),
            )
    }

    fn render_group_toolbar(&self, group: &GroupSummary, head: &GroupHeadState, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let group_name = group.name.clone();
        let batch_progress = self.active_batches.get(&group.name).map(|b| (b.completed, b.total));
        let invalid_regex = !self.filter_valid && head.use_regex && !head.filter_text.trim().is_empty();
        let has_custom_url = !head.test_url.trim().is_empty();

        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .px(px(10.))
            .py(px(7.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(180.))
                            .gap(px(4.))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.search_input).small().cleanable(true).prefix(
                                        Icon::new(IconName::Search).xsmall().text_color(theme.muted_foreground),
                                    ),
                                ),
                            )
                            .child(self.render_search_flag_buttons(&group_name, head, cx)),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap(px(4.))
                            .child({
                                let g = group_name.clone();
                                tool_button("group-locate", "material/MyLocationRounded.svg", false, cx)
                                    .tooltip(tr("proxies.page.tooltips.locate", "Locate"))
                                    .disabled(group.now.is_none())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.locate_current_node(&g, cx);
                                    }))
                            })
                            .child({
                                let g = group_name.clone();
                                let btn = if let Some((done, total)) = batch_progress {
                                    batch_progress_button("group-delay-check", done, total, cx)
                                } else {
                                    tool_button("group-delay-check", PING, false, cx).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.check_group_delays(g.clone(), cx);
                                        },
                                    ))
                                };
                                btn.tooltip(self.check_tooltip(&group_name))
                            })
                            .child({
                                let g = group_name.clone();
                                let next_sort = head.sort.next();
                                tool_button("group-sort", sort_icon(head.sort), false, cx)
                                    .selected(head.sort != SortKind::Default)
                                    .tooltip(head.sort.tooltip())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_head_state(&g, |state| state.sort = next_sort, cx);
                                    }))
                            })
                            .child({
                                let g = group_name.clone();
                                let icon = if head.show_url_bar {
                                    "material/WifiTetheringOffRounded.svg"
                                } else {
                                    "material/WifiTetheringRounded.svg"
                                };
                                tool_button("group-url-toggle", icon, false, cx)
                                    .tooltip(tr("proxies.page.tooltips.delayCheckUrl", "Delay check URL"))
                                    .selected(has_custom_url)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.toggle_url_bar(&g, window, cx);
                                    }))
                            })
                            .child({
                                let g = group_name.clone();
                                let show_detail = head.show_detail;
                                let tip = if show_detail {
                                    tr("proxies.page.tooltips.showBasic", "Proxy basic")
                                } else {
                                    tr("proxies.page.tooltips.showDetail", "Proxy detail")
                                };
                                let icon = if show_detail {
                                    "material/VisibilityRounded.svg"
                                } else {
                                    "material/VisibilityOffRounded.svg"
                                };
                                tool_button("group-detail-toggle", icon, false, cx)
                                    .tooltip(tip)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_head_state(&g, |state| state.show_detail = !state.show_detail, cx);
                                    }))
                            }),
                    ),
            )
            .when(invalid_regex, |this| {
                this.child(
                    h_flex()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(theme.danger)
                        .child(Icon::new(IconName::CircleAlert).xsmall().text_color(theme.danger))
                        .child(tr("shared.validation.invalidRegex", "Invalid regular expression")),
                )
            })
            .when(head.show_url_bar, |this| {
                let g_reset = group_name.clone();
                let g_run = group_name.clone();
                this.child(
                    h_flex()
                        .w_full()
                        .gap(px(6.))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.url_input)
                                    .small()
                                    .cleanable(true)
                                    .prefix(Icon::new(IconName::Globe).xsmall().text_color(theme.muted_foreground)),
                            ),
                        )
                        .when(has_custom_url, |row| {
                            row.child(
                                Button::new("clear-custom-url")
                                    .small()
                                    .ghost()
                                    .label(tr("shared.actions.clear", "Clear"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.clear_custom_test_url(&g_reset, window, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("run-custom-url-check")
                                .small()
                                .primary()
                                .label(tr("shared.actions.check", "Check"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.check_group_delays(g_run.clone(), cx);
                                })),
                        ),
                )
            })
    }

    pub(super) fn render_search_flag_buttons(
        &self,
        group_name: &str,
        head: &GroupHeadState,
        cx: &Context<Self>,
    ) -> Div {
        let g1 = group_name.to_owned();
        let g2 = group_name.to_owned();
        let g3 = group_name.to_owned();

        let flag_btn = |id: &'static str, icon: IconName, active: bool, tip: String| {
            tool_button(id, icon.path(), active, cx).tooltip(tip).selected(active)
        };

        h_flex()
            .flex_shrink_0()
            .gap(px(2.))
            .child(
                flag_btn(
                    "filter-match-case",
                    IconName::CaseSensitive,
                    head.match_case,
                    tr("shared.placeholders.matchCase", "Match Case"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_head_state(&g1, |s| s.match_case = !s.match_case, cx);
                })),
            )
            .child(
                flag_btn(
                    "filter-whole-word",
                    IconName::WholeWord,
                    head.match_whole_word,
                    tr("shared.placeholders.matchWholeWord", "Match Whole Word"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_head_state(&g2, |s| s.match_whole_word = !s.match_whole_word, cx);
                })),
            )
            .child(
                flag_btn(
                    "filter-use-regex",
                    IconName::Asterisk,
                    head.use_regex,
                    tr("shared.placeholders.useRegex", "Use Regular Expression"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_head_state(&g3, |s| s.use_regex = !s.use_regex, cx);
                })),
            )
    }

    fn render_node_row<'a>(
        &self,
        list: &NodeList<'_>,
        members: impl Iterator<Item = Member<'a>>,
        cx: &Context<Self>,
    ) -> Div {
        let cards: Vec<_> = members.map(|member| self.render_node_card(list, member, cx)).collect();
        // Placeholders keep a short last row aligned with the columns above.
        let blanks = list.columns.saturating_sub(cards.len());

        h_flex()
            .w_full()
            .h(px(list.row_height))
            .pb(px(6.))
            .gap(px(8.))
            .items_stretch()
            .children(cards)
            .children((0..blanks).map(|_| div().flex_1().min_w_0()))
    }

    fn render_node_card(&self, list: &NodeList<'_>, member: Member<'_>, cx: &Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let group = list.group;
        let unresolved = member.is_unresolved();
        let selectable = !unresolved && list.selectable;
        let selected = !unresolved && group.now.as_deref() == Some(member.name.as_str());
        let fixed = !unresolved && group.fixed.as_deref() == Some(member.name.as_str());
        let located = self.located_member.as_deref() == Some(member.name.as_str());

        let card_bg = if selected {
            theme.primary.opacity(if theme.is_dark() { 0.20 } else { 0.10 })
        } else if located {
            theme.warning.opacity(if theme.is_dark() { 0.18 } else { 0.12 })
        } else if unresolved {
            theme.muted.opacity(0.40)
        } else {
            theme.background
        };
        let border_color = if located {
            theme.warning
        } else if selected {
            theme.primary
        } else {
            theme.border
        };

        let name = SharedString::from(member.name.as_str());
        let group_name = list.group_name.clone();
        let click_name = name.clone();
        let member_is_group = member.is_group();

        let main_area = Self::render_node_card_labels(list, member, name.clone(), selected, fixed, cx)
            .id("select")
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(10.))
            .py(px(6.))
            .when(selectable, |this| {
                this.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                    this.on_member_clicked(
                        group_name.to_string(),
                        click_name.to_string(),
                        fixed,
                        member_is_group,
                        window,
                        cx,
                    );
                }))
            })
            .when_some(policy_tooltip(member.name), |this, tip| {
                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            });

        h_flex()
            // GPUI only repaints for a hover style on elements with an id.
            .id(ElementId::named_usize(name.clone(), member.index))
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(8.))
            .border_1()
            .border_color(border_color)
            .bg(card_bg)
            .overflow_hidden()
            .when(unresolved, |this| this.opacity(0.60))
            .when(selectable, |this| {
                this.relative()
                    .when(!selected, |this| {
                        this.hover(|s| s.border_color(theme.primary.opacity(0.55)))
                    })
                    .child(motion::wash(theme.primary.opacity(0.12), 7.).enabled(!selected))
            })
            .child(main_area)
            .map(|card| self.render_node_card_status(card, list, member, name, selected, cx))
    }

    /// The clickable part of a card, holding the name and, in detail view, the node's tags.
    fn render_node_card_labels(
        list: &NodeList<'_>,
        member: Member<'_>,
        name: SharedString,
        selected: bool,
        fixed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let single = list.columns <= 1;
        let chain_node = is_chain_node_name(member.name);
        let now = member.group_now().filter(|now| list.show_detail && !now.is_empty());
        let label = div()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .font_weight(match (selected, single) {
                (true, _) => FontWeight::SEMIBOLD,
                (false, true) => FontWeight::NORMAL,
                (false, false) => FontWeight::MEDIUM,
            })
            .text_color(if selected { theme.primary } else { theme.foreground });
        let chain_icon = || Icon::new(IconName::Network).xsmall().text_color(theme.primary);
        let fixed_tag = || {
            micro_tag(
                tr("proxies.page.labels.pinned", "Pinned"),
                theme.warning,
                theme.warning.opacity(0.12),
                theme.warning.opacity(0.35),
            )
        };

        if single {
            return h_flex()
                .gap(px(6.))
                .when(chain_node, |this| this.child(chain_icon()))
                .child(label.flex_1().child(label_text(match now {
                    Some(now) => format!("{name} - {now}").into(),
                    None => name,
                })))
                .when(fixed, |this| this.child(fixed_tag()))
                .when(list.show_detail, |this| {
                    this.child(Self::render_member_tags(member, cx))
                });
        }
        v_flex()
            .justify_center()
            .gap(px(3.))
            .child(if chain_node || fixed {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.))
                    .when(chain_node, |this| this.child(chain_icon()))
                    .child(label.flex_1().child(label_text(name)))
                    .when(fixed, |this| this.child(fixed_tag()))
            } else {
                label.w_full().child(label_text(name))
            })
            .when(list.show_detail, |this| {
                let tags = Self::render_member_tags(member, cx);
                this.child(match now {
                    Some(now) => h_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(4.))
                        .overflow_hidden()
                        .child(
                            div()
                                .max_w(px(100.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(theme.muted_foreground)
                                .child(label_text(SharedString::from(now))),
                        )
                        .child(tags),
                    None => tags.w_full().overflow_hidden(),
                })
            })
    }

    fn render_member_tags(member: Member<'_>, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let (color, bg, border) = if member.is_unresolved() {
            (theme.danger, theme.danger.opacity(0.10), theme.danger.opacity(0.35))
        } else {
            (theme.muted_foreground, theme.muted.opacity(0.75), theme.border)
        };
        let type_label = member.proxy_type();
        let capabilities = member.capabilities().map_or([(false, ""); 5], |has| {
            [
                (has.udp, "UDP"),
                (has.xudp, "XUDP"),
                (has.tfo, "TFO"),
                (has.mptcp, "MPTCP"),
                (has.smux, "SMUX"),
            ]
        });

        h_flex()
            .flex_shrink_0()
            .gap(px(3.))
            .when(!type_label.is_empty(), |this| {
                this.child(micro_tag(SharedString::from(type_label), color, bg, border))
            })
            .children(
                capabilities
                    .into_iter()
                    .filter(|(enabled, _)| *enabled)
                    .map(|(_, label)| micro_tag(label, theme.muted_foreground, theme.transparent, theme.border)),
            )
    }

    /// Adds the delay at the end of a card, or the selection mark for members without one.
    fn render_node_card_status(
        &self,
        card: Stateful<Div>,
        list: &NodeList<'_>,
        member: Member<'_>,
        name: SharedString,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        if !member.supports_delay_check() {
            return card.child(if selected {
                let mark = Icon::new(IconName::CircleCheck).small().text_color(theme.primary);
                div().flex_shrink_0().mr(px(8.)).child(mark)
            } else {
                div().flex_shrink_0().w(px(8.))
            });
        }
        let card = card.children(self.render_speed(member, list.columns, cx));
        let timeout_ms = list.delays.timeout_ms;
        let delay = list.delays.of(member);
        let (text, color, pill_bg) = match delay {
            DelayValue::Testing => {
                let running = self.render_running_check(&list.group_name, member, cx);
                return card.child(running.mr(px(8.)));
            }
            DelayValue::Untested => (
                tr("shared.actions.check", "Check"),
                theme.muted_foreground,
                theme.muted.opacity(0.45),
            ),
            _ => {
                let color = delay_color(delay.tier(timeout_ms), cx);
                (delay.format_label(timeout_ms), color, color.opacity(0.10))
            }
        };
        let group_name = list.group_name.clone();
        let index = member.index;

        card.child(
            div()
                .id("delay")
                .flex_shrink_0()
                // Padding on the card itself would widen it past the placeholders of a short row.
                .mr(px(8.))
                .px(px(7.))
                .py(px(3.))
                .rounded(px(5.))
                .bg(pill_bg)
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .cursor_pointer()
                .relative()
                .hover(|s| s.text_color(theme.primary))
                .child(motion::wash(theme.primary.opacity(0.26), 5.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.check_member_delay(&group_name, index, &name, cx);
                }))
                .child(text),
        )
    }

    /// A node that only waits for its turn in a check of the whole group can be clicked to go first.
    pub(super) fn render_running_check(
        &self,
        group_name: &SharedString,
        member: Member<'_>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let alone = Target::of(member).is_some_and(|node| self.is_checked_alone(group_name, &node));
        let waits = !alone && self.active_batches.contains_key(group_name.as_ref());
        let color = if alone { theme.primary } else { theme.muted_foreground };
        let index = member.index;
        let (group_name, name) = (group_name.clone(), SharedString::from(member.name.as_str()));
        div()
            .id("delay")
            .flex_shrink_0()
            .px(px(7.))
            .py(px(5.))
            .rounded(px(5.))
            .child(spinner(12., color))
            .when(waits, |this| {
                this.cursor_pointer()
                    .hover(|style| style.bg(theme.primary.opacity(0.16)))
                    .tooltip(|window, cx| {
                        let tip = tr("proxies.page.tooltips.checkNow", "Check this node now");
                        Tooltip::new(tip).build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.check_member_delay(&group_name, index, &name, cx);
                    }))
            })
    }

    pub(super) fn check_tooltip(&self, group_name: &str) -> String {
        if self.checks_only_shown(group_name) {
            tr(
                "proxies.page.tooltips.delayCheckShown",
                "Delay check (only the nodes shown)",
            )
        } else {
            tr("proxies.page.tooltips.delayCheck", "Delay check")
        }
    }

    fn render_empty_members(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .child(Icon::new(IconName::Inbox).large().text_color(theme.muted_foreground))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.muted_foreground)
                    .child(tr("proxies.page.empty.noProxies", "No proxies")),
            )
    }

    pub(super) fn render_direct_mode(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .max_w(px(420.))
                    .p(px(20.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(Icon::new(IconName::Globe).large().text_color(theme.primary))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(tr("proxies.page.messages.directMode", "Direct Mode")),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(tr(
                                "proxies.components.enums.policies.DIRECT",
                                "Data goes directly outbound (DIRECT)",
                            )),
                    )
                    .child(
                        h_flex()
                            .pt(px(4.))
                            .gap(px(8.))
                            .child(
                                Button::new("direct-to-rule")
                                    .small()
                                    .primary()
                                    .label(ClashModeKind::Rule.label())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.change_mode(ClashModeKind::Rule, cx);
                                    })),
                            )
                            .child(
                                Button::new("direct-to-global")
                                    .small()
                                    .ghost()
                                    .label(ClashModeKind::Global.label())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.change_mode(ClashModeKind::Global, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn render_loading(&self, cx: &App) -> Div {
        let theme = cx.theme();
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .child(Spinner::new())
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.muted_foreground)
                    .child(tr("shared.statuses.loading", "Loading...")),
            )
    }

    pub(super) fn render_empty_state(&self, reason: ProxyEmptyReason, cx: &Context<Self>) -> Div {
        // One explanation with one way to start the core is enough.
        if matches!(reason, ProxyEmptyReason::CoreUnavailable) && crate::ui::problem::core_stopped(cx) {
            return crate::ui::kit::empty(cx);
        }
        let theme = cx.theme();
        let (title, description, show_core_actions) = match reason {
            ProxyEmptyReason::NoSubscriptions => (
                tr("proxies.page.empty.noSubscriptions.title", "No subscription imported"),
                tr(
                    "proxies.page.empty.noSubscriptions.description",
                    "There is nothing to display on the Proxies page. Go to Profiles to import and activate a subscription.",
                ),
                false,
            ),
            ProxyEmptyReason::InactiveSubscription => (
                tr(
                    "proxies.page.empty.inactiveSubscription.title",
                    "No active subscription",
                ),
                tr(
                    "proxies.page.empty.inactiveSubscription.description",
                    "Subscriptions were found, but none is currently active. Go to Profiles and select one to activate.",
                ),
                false,
            ),
            ProxyEmptyReason::CoreUnavailable => (
                tr(
                    "proxies.page.empty.coreUnavailable.title",
                    "Core temporarily unavailable",
                ),
                tr(
                    "proxies.page.empty.coreUnavailable.description",
                    "Proxy information could not be retrieved from the core. Try restarting the core. If the problem persists, open the logs folder and check the core logs.",
                ),
                true,
            ),
            ProxyEmptyReason::NoProxyInfo => (
                tr("proxies.page.empty.noProxyInfo.title", "No proxy information available"),
                tr(
                    "proxies.page.empty.noProxyInfo.description",
                    "There are no proxy groups or nodes to display. Check that the active subscription contains valid proxy groups and nodes, or restart the core and review the logs.",
                ),
                true,
            ),
        };
        let diagnostic = self.proxy_view_error.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .p(px(16.))
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(540.))
                    .p(px(18.))
                    .gap(px(10.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.warning.opacity(0.45))
                    .bg(theme.background)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(Icon::new(IconName::TriangleAlert).text_color(theme.warning))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(description),
                    )
                    .when_some(diagnostic, |this, err| {
                        this.child(
                            div()
                                .p(px(8.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme.danger.opacity(0.35))
                                .bg(theme.danger.opacity(0.08))
                                .text_size(px(12.))
                                .text_color(theme.danger)
                                .child(err),
                        )
                    })
                    .child(
                        h_flex()
                            .pt(px(4.))
                            .gap(px(8.))
                            .flex_wrap()
                            .when(show_core_actions, |row| {
                                row.child(
                                    Button::new("empty-restart-core")
                                        .small()
                                        .primary()
                                        .icon(Icon::new(IconName::RotateCw))
                                        .label(tr("proxies.page.empty.actions.restartCore", "Restart Core"))
                                        .loading(self.restarting_core)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.restart_core(cx);
                                        })),
                                )
                                .child(
                                    Button::new("empty-open-logs")
                                        .small()
                                        .ghost()
                                        .icon(Icon::new(IconName::FolderOpen))
                                        .label(tr("proxies.page.empty.actions.openLogs", "Open Logs Folder"))
                                        .disabled(self.restarting_core)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_logs_dir(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("empty-retry-refresh")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label(tr("shared.actions.retry", "Retry"))
                                    .loading(self.refreshing)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh(cx);
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::only_measures;
    use gpui::{ItemSize, UniformListScrollHandle, px, size};

    #[test]
    fn blank_rows_only_stand_in_while_more_than_one_row_is_painted() {
        let scroll = UniformListScrollHandle::new();
        assert!(!only_measures(&scroll, &(0..1), 9, 46.), "nothing is laid out yet");

        let viewport = |height: f32| {
            scroll.0.borrow_mut().last_item_size = Some(ItemSize {
                item: size(px(300.), px(height)),
                contents: size(px(300.), px(414.)),
            });
        };
        viewport(400.);
        assert!(only_measures(&scroll, &(0..1), 9, 46.));
        assert!(!only_measures(&scroll, &(0..9), 9, 46.));
        assert!(!only_measures(&scroll, &(0..1), 1, 46.), "the only row must be painted");
        viewport(46.);
        assert!(!only_measures(&scroll, &(0..1), 9, 46.), "row 0 fills the viewport");
    }
}
