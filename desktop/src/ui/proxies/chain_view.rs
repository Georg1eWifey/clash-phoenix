use super::ProxiesPage;
use super::delay::GroupDelays;
use super::model::{
    ChainOverviewEntry, ClashModeKind, DelayValue, Member, SortKind, effective_latency_timeout, member_at, tr_count,
};
use super::views::{batch_progress_button, delay_color, micro_tag, only_measures, spinner};
use crate::feat::ChainAction;
use crate::ui::kit::tr;
use gpui::{
    AnyElement, AppContext as _, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    scroll::ScrollableElement as _,
    v_flex,
};
use std::ops::Range;

struct HopDrag {
    group: String,
    name: String,
    index: usize,
}

struct HopPreview(String);

impl Render for HopPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().p_2().rounded_md().bg(cx.theme().background).child(self.0.clone())
    }
}

const CHAIN_PANEL_WIDTH_PX: f32 = 340.0;
const CHAIN_COMPACT_BREAKPOINT_PX: f32 = 760.0;

impl ProxiesPage {
    pub(super) fn render_chain_workspace(&self, viewport_width: f32, cx: &Context<Self>) -> AnyElement {
        let Some(group_name) = self.effective_chain_group() else {
            return self
                .render_empty_state(super::model::ProxyEmptyReason::NoProxyInfo, cx)
                .into_any_element();
        };

        let stacked = viewport_width < CHAIN_COMPACT_BREAKPOINT_PX;
        let columns = if stacked {
            self.effective_columns(viewport_width, false)
        } else {
            self.effective_columns((viewport_width - CHAIN_PANEL_WIDTH_PX).max(320.0), false)
        };

        if stacked {
            v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .gap(px(8.))
                .pt(px(8.))
                .child(self.render_chain_builder_pane(&group_name, true, cx))
                .child(self.render_chain_candidates_pane(&group_name, columns, cx))
                .into_any_element()
        } else {
            h_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .items_stretch()
                .gap(px(10.))
                .pt(px(8.))
                .child(self.render_chain_candidates_pane(&group_name, columns, cx))
                .child(self.render_chain_builder_pane(&group_name, false, cx))
                .into_any_element()
        }
    }

    fn render_chain_candidates_pane(&self, group_name: &str, columns: usize, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let editor_mode = self.effective_chain_editor_mode();
        let available_groups = self.chain_editable_group_names();
        let head = self.head_state_for(group_name);
        let batch_progress = self.active_batches.get(group_name).map(|b| (b.completed, b.total));
        let row_count = self.rows.len().div_ceil(columns.max(1));
        let row_height = if columns <= 1 { 46.0 } else { 58.0 };
        let g_delay = group_name.to_owned();
        let g_sort = group_name.to_owned();
        let next_sort = head.sort.next();
        let sort_icon = match head.sort {
            SortKind::Default => IconName::ChevronsUpDown,
            SortKind::Delay => IconName::SortAscending,
            SortKind::Name => IconName::ALargeSmall,
        };
        let invalid_regex = !self.filter_valid && head.use_regex && !head.filter_text.trim().is_empty();

        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.30))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(tr("proxies.page.rules.title", "Proxy Group")),
                                    )
                                    .child(micro_tag(
                                        group_name.to_owned(),
                                        theme.primary,
                                        theme.primary.opacity(0.10),
                                        theme.primary.opacity(0.35),
                                    )),
                            )
                            .child(micro_tag(
                                tr_count("proxies.page.labels.nodeCount", "{{count}} nodes", self.rows.len()),
                                theme.muted_foreground,
                                theme.muted,
                                theme.border,
                            )),
                    )
                    .when(
                        editor_mode == ClashModeKind::Rule && available_groups.len() > 1,
                        |this| {
                            this.child(
                                h_flex()
                                    .id("chain-group-selector-strip")
                                    .w_full()
                                    .gap(px(4.))
                                    .overflow_x_scroll()
                                    .children(available_groups.into_iter().enumerate().map(|(ix, name)| {
                                        let selected = name == group_name;
                                        let mut btn = Button::new(("chain-group-tab", ix))
                                            .xsmall()
                                            .label(name.clone())
                                            .selected(selected);
                                        btn = if selected { btn.primary() } else { btn.ghost() };
                                        btn.on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_chain_group(name.clone(), window, cx);
                                        }))
                                    })),
                            )
                        },
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .px(px(10.))
                    .py(px(7.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(6.))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&self.search_input).small().cleanable(true).prefix(
                                        Icon::new(IconName::Search).xsmall().text_color(theme.muted_foreground),
                                    ),
                                ),
                            )
                            .child(self.render_search_flag_buttons(group_name, &head, cx))
                            .child({
                                let btn = if let Some((done, total)) = batch_progress {
                                    batch_progress_button("chain-delay-check", done, total, cx)
                                } else {
                                    Button::new("chain-delay-check")
                                        .small()
                                        .ghost()
                                        .icon(Icon::new(IconName::Network))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.check_group_delays(g_delay.clone(), cx);
                                        }))
                                };
                                btn.tooltip(tr("proxies.page.tooltips.delayCheck", "Delay check"))
                            })
                            .child({
                                let mut btn = Button::new("chain-sort")
                                    .small()
                                    .icon(Icon::new(sort_icon))
                                    .tooltip(head.sort.tooltip())
                                    .selected(head.sort != SortKind::Default);
                                btn = if head.sort != SortKind::Default {
                                    btn.primary()
                                } else {
                                    btn.ghost()
                                };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_head_state(&g_sort, |s| s.sort = next_sort, cx);
                                }))
                            }),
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
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(8.))
                    .pt(px(6.))
                    .when(self.rows.is_empty(), |this| {
                        this.child(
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
                                ),
                        )
                    })
                    .when(!self.rows.is_empty(), |this| {
                        let g_name = SharedString::from(group_name);
                        this.child(
                            uniform_list(
                                "chain-candidates-list",
                                row_count,
                                cx.processor(move |this, range: Range<usize>, _window, cx| {
                                    let this = &*this;
                                    if only_measures(&this.chain_node_scroll, &range, row_count, row_height) {
                                        return vec![div().h(px(row_height))];
                                    }
                                    let Some((view, group)) = this.group_view(&g_name) else {
                                        return Vec::new();
                                    };
                                    let draft_nodes = this.chain_draft_nodes(&g_name);
                                    let timeout_ms = effective_latency_timeout(this.verge.as_deref().map(Box::as_ref));
                                    let delays = this.delays.group(&g_name, timeout_ms);
                                    let rows = this.rows.chunks(columns.max(1)).skip(range.start).take(range.len());
                                    rows.map(|row| {
                                        let members = row.iter().filter_map(|index| member_at(view, group, *index));
                                        let cards: Vec<_> = members
                                            .map(|member| {
                                                Self::render_chain_candidate_card(
                                                    &g_name,
                                                    member,
                                                    &delays,
                                                    &draft_nodes,
                                                    cx,
                                                )
                                            })
                                            .collect();
                                        let blanks = columns.saturating_sub(cards.len());
                                        h_flex()
                                            .w_full()
                                            .h(px(row_height))
                                            .pb(px(6.))
                                            .gap(px(8.))
                                            .items_stretch()
                                            .children(cards)
                                            .children((0..blanks).map(|_| div().flex_1().min_w_0()))
                                    })
                                    .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.chain_node_scroll)
                            .size_full(),
                        )
                        .vertical_scrollbar(&self.chain_node_scroll)
                    }),
            )
    }

    fn render_chain_candidate_card(
        group_name: &SharedString,
        member: Member<'_>,
        delays: &GroupDelays<'_>,
        draft_nodes: &[String],
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let timeout_ms = delays.timeout_ms;
        let delay = delays.of(member);
        let hop_position = draft_nodes.iter().position(|n| n == member.name.as_str());
        let in_chain = hop_position.is_some();

        let card_bg = if in_chain {
            theme.primary.opacity(if theme.is_dark() { 0.18 } else { 0.10 })
        } else {
            theme.background
        };
        let border = if in_chain { theme.primary } else { theme.border };
        let name = SharedString::from(member.name.as_str());
        let g_add = group_name.clone();
        let node_name_add = name.clone();
        let g_delay = group_name.clone();
        let node_name_delay = name.clone();
        let index = member.index;

        h_flex()
            // GPUI only repaints for a hover style on elements with an id.
            .id(ElementId::named_usize(name.clone(), index))
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(card_bg)
            .overflow_hidden()
            .hover(|s| if in_chain { s } else { s.bg(theme.list_hover) })
            .child(
                div()
                    .id("add")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(10.))
                    .py(px(5.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chain_append_node(&g_add, node_name_add.to_string(), cx);
                    }))
                    .child(
                        v_flex()
                            .size_full()
                            .justify_center()
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .when_some(hop_position, |row, pos| {
                                        row.child(micro_tag(
                                            format!("#{}", pos + 1),
                                            theme.primary_foreground,
                                            theme.primary,
                                            theme.primary,
                                        ))
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if in_chain { theme.primary } else { theme.foreground })
                                            .child(name),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(SharedString::from(member.proxy_type())),
                            ),
                    ),
            )
            .child(div().flex_shrink_0().pr(px(8.)).child(if delay == DelayValue::Testing {
                spinner(12., theme.foreground).mx(px(4.)).into_any_element()
            } else {
                let is_untested = delay == DelayValue::Untested;
                let text = if is_untested {
                    tr("shared.actions.check", "Check")
                } else {
                    delay.format_label(timeout_ms)
                };
                let color = if is_untested {
                    theme.muted_foreground
                } else {
                    delay_color(delay.tier(timeout_ms), cx)
                };
                div()
                    .id("delay")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(if is_untested {
                        theme.muted.opacity(0.45)
                    } else {
                        color.opacity(0.10)
                    })
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.primary.opacity(0.16)).text_color(theme.primary))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.check_member_delay(&g_delay, index, &node_name_delay, cx);
                    }))
                    .child(text)
                    .into_any_element()
            }))
    }

    fn render_chain_builder_pane(&self, group_name: &str, stacked: bool, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let nodes = self.chain_draft_nodes(group_name);
        let saved = self.saved_chain_for(group_name);
        let active_nodes = self.active_chain_nodes(group_name);
        let connected = active_nodes.is_some();
        let changed = self.chain_draft_changed(group_name, &nodes);
        let unavailable = self.chain_is_unavailable(group_name, &nodes, connected && !changed);
        let can_connect = nodes.len() >= 2 && !unavailable;
        let g_delete = group_name.to_owned();
        let g_save = group_name.to_owned();
        let g_primary = group_name.to_owned();
        let nodes_save = nodes.clone();
        let nodes_connect = nodes.clone();

        let alert_color = if unavailable {
            theme.danger
        } else if nodes.len() == 1 {
            theme.warning
        } else {
            theme.info
        };
        let alert_text = if unavailable {
            tr(
                "proxies.page.chain.unavailable",
                "Chain unavailable. Replace the missing nodes.",
            )
        } else if nodes.len() == 1 {
            tr(
                "proxies.page.chain.minimumNodesHint",
                "Chain proxy requires at least 2 nodes. Please add one more node.",
            )
        } else {
            tr(
                "proxies.page.chain.instruction",
                "Click nodes in order to add them. Select a name in the chain to replace it.",
            )
        };

        let mut pane = v_flex()
            .flex_shrink_0()
            .min_h_0()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden();

        pane = if stacked {
            pane.w_full().max_h(px(270.))
        } else {
            pane.w(px(CHAIN_PANEL_WIDTH_PX)).h_full()
        };

        pane.child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(12.))
                .py(px(8.))
                .justify_between()
                .gap(px(6.))
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.muted.opacity(0.30))
                .child(
                    h_flex()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(tr("proxies.page.chain.header", "Chain Proxy Config")),
                        )
                        .child(Icon::new(IconName::TriangleAlert).xsmall().text_color(theme.warning)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(4.))
                        .when(saved.is_some() || !nodes.is_empty(), |row| {
                            row.child(
                                Button::new("chain-delete-btn")
                                    .xsmall()
                                    .danger()
                                    .ghost()
                                    .icon(Icon::new(IconName::Delete))
                                    .tooltip(tr("proxies.page.actions.clearChainConfig", "Delete Chain Config"))
                                    .disabled(self.chain_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_chain_action(vec![g_delete.clone()], ChainAction::Delete, cx);
                                    })),
                            )
                        })
                        .when(connected && changed, |row| {
                            row.child(
                                Button::new("chain-save-btn")
                                    .xsmall()
                                    .ghost()
                                    .label(tr("shared.actions.save", "Save"))
                                    .disabled(self.chain_pending || !can_connect)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let payload = nodes_save.iter().map(|n| n.as_str().into()).collect();
                                        this.apply_chain_action(
                                            vec![g_save.clone()],
                                            ChainAction::Connect(payload),
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child({
                            let label = if self.chain_pending {
                                tr("proxies.page.actions.connecting", "Connecting...")
                            } else if connected {
                                tr("proxies.page.actions.disconnect", "Disconnect")
                            } else {
                                tr("proxies.page.actions.connect", "Connect")
                            };
                            let mut btn = Button::new("chain-connect-btn")
                                .xsmall()
                                .label(label)
                                .loading(self.chain_pending)
                                .disabled(self.chain_pending || (!connected && !can_connect));
                            btn = if connected { btn.danger() } else { btn.primary() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                let action = if connected {
                                    ChainAction::Disconnect
                                } else {
                                    ChainAction::Connect(nodes_connect.iter().map(|n| n.as_str().into()).collect())
                                };
                                this.apply_chain_action(vec![g_primary.clone()], action, cx);
                            }))
                        }),
                ),
        )
        .when_some(active_nodes.filter(|_| changed), |this, active_list| {
            this.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(12.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(theme.success.opacity(0.08))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(theme.success)
                    .child(format!(
                        "{} · {}",
                        tr("shared.statuses.enabled", "Enabled"),
                        active_list.join(" -> ")
                    )),
            )
        })
        .child(
            div()
                .mx(px(10.))
                .mt(px(8.))
                .p(px(8.))
                .rounded(px(7.))
                .border_1()
                .border_color(alert_color.opacity(0.35))
                .bg(alert_color.opacity(0.08))
                .text_size(px(12.))
                .text_color(alert_color)
                .child(alert_text),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(px(10.))
                .overflow_y_scrollbar()
                .child(if nodes.is_empty() {
                    v_flex()
                        .w_full()
                        .py(px(24.))
                        .px(px(12.))
                        .gap(px(12.))
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .text_center()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(tr(
                                    "proxies.page.chain.empty",
                                    "Chain proxy will significantly reduce network speed. If you do not have a clear business need, or do not understand this configuration, keep it disabled.",
                                )),
                        )
                        .child(
                            Button::new("chain-exit-empty")
                                .small()
                                .ghost()
                                .label(tr("shared.actions.close", "Close"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_chain_mode(false, window, cx);
                                })),
                        )
                } else {
                    v_flex()
                        .w_full()
                        .gap(px(4.))
                        .children(nodes.iter().enumerate().map(|(index, hop_name)| {
                            self.render_chain_hop_card(group_name, index, nodes.len(), hop_name, cx)
                        }))
                }),
        )
    }

    fn render_chain_hop_card(
        &self,
        group_name: &str,
        index: usize,
        total: usize,
        hop_name: &str,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let is_first = index == 0;
        let is_last = index + 1 == total && total > 1;
        let candidate = self.chain_candidate(group_name, hop_name);
        let missing = candidate.is_none();
        let timeout_ms = effective_latency_timeout(self.verge.as_deref().map(Box::as_ref));
        let delay = candidate.map_or(DelayValue::Untested, |m| {
            self.delays.group(group_name, timeout_ms).of(m)
        });
        let replacing = self.chain_replacing_index == Some(index);

        let (role_label, role_color) = if is_first {
            (tr("proxies.page.chain.entryNode", "Entry"), theme.success)
        } else if is_last {
            (tr("proxies.page.chain.exitNode", "Exit"), theme.warning)
        } else {
            (format!("#{}", index + 1), theme.primary)
        };
        let border_color = if missing {
            theme.danger
        } else if is_first || is_last {
            role_color.opacity(0.65)
        } else {
            theme.border
        };

        let g_up = group_name.to_owned();
        let g_down = group_name.to_owned();
        let g_remove = group_name.to_owned();
        let target = group_name.to_owned();

        v_flex()
            .w_full()
            .gap(px(4.))
            .child(
                v_flex()
                    .id(("chain-hop", index))
                    .w_full()
                    .p(px(8.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border_color)
                    .when(!self.chain_pending && !replacing, |card| {
                        card.on_drag(
                            HopDrag {
                                group: group_name.to_owned(),
                                index,
                                name: hop_name.to_owned(),
                            },
                            |hop, _, _, cx| cx.new(|_| HopPreview(hop.name.clone())),
                        )
                        .drag_over::<HopDrag>(|style, _, _, cx| style.border_color(cx.theme().primary))
                        .on_drop(cx.listener(move |view, hop: &HopDrag, _, cx| {
                            if hop.group == target && view.chain_draft_nodes(&target).get(hop.index) == Some(&hop.name)
                            {
                                view.chain_move_hop(&target, hop.index, index, cx);
                            }
                        }))
                    })
                    .bg(if missing {
                        theme.danger.opacity(0.06)
                    } else {
                        theme.muted.opacity(0.35)
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(6.))
                            .child(micro_tag(
                                role_label,
                                if is_first || is_last {
                                    theme.primary_foreground
                                } else {
                                    theme.primary
                                },
                                if is_first || is_last {
                                    role_color
                                } else {
                                    role_color.opacity(0.14)
                                },
                                role_color,
                            ))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if missing { theme.danger } else { theme.foreground })
                                            .child(hop_name.to_owned()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if missing { theme.danger } else { theme.muted_foreground })
                                            .child(candidate.map_or("missing", Member::proxy_type).to_owned()),
                                    ),
                            )
                            .when(delay != DelayValue::Untested, |row| {
                                let color = delay_color(delay.tier(timeout_ms), cx);
                                row.child(micro_tag(
                                    delay.format_label(timeout_ms),
                                    color,
                                    color.opacity(0.10),
                                    color.opacity(0.30),
                                ))
                            }),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(2.))
                            .child(
                                Button::new(("chain-hop-up", index))
                                    .xsmall()
                                    .compact()
                                    .ghost()
                                    .icon(Icon::new(IconName::ArrowUp))
                                    .disabled(self.chain_pending || index == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.chain_move_hop(&g_up, index, index.saturating_sub(1), cx);
                                    })),
                            )
                            .child(
                                Button::new(("chain-hop-down", index))
                                    .xsmall()
                                    .compact()
                                    .ghost()
                                    .icon(Icon::new(IconName::ArrowDown))
                                    .disabled(self.chain_pending || index + 1 >= total)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.chain_move_hop(&g_down, index, index + 1, cx);
                                    })),
                            )
                            .child({
                                let mut btn = Button::new(("chain-hop-replace", index))
                                    .xsmall()
                                    .compact()
                                    .icon(Icon::new(IconName::Replace))
                                    .tooltip("Replace node")
                                    .disabled(self.chain_pending)
                                    .selected(replacing);
                                btn = if replacing { btn.primary() } else { btn.ghost() };
                                btn.on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_chain_replace(index, window, cx);
                                }))
                            })
                            .child(
                                Button::new(("chain-hop-remove", index))
                                    .xsmall()
                                    .compact()
                                    .danger()
                                    .ghost()
                                    .icon(Icon::new(IconName::Delete))
                                    .tooltip(tr("shared.actions.delete", "Delete"))
                                    .disabled(self.chain_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.chain_remove_hop(&g_remove, index, cx);
                                    })),
                            ),
                    )
                    .when(replacing, |card| {
                        card.child(self.render_chain_replace_picker(group_name, index, cx))
                    }),
            )
            .when(index + 1 < total, |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .justify_center()
                        .child(Icon::new(IconName::ArrowDown).xsmall().text_color(theme.primary)),
                )
            })
    }

    fn render_chain_replace_picker(&self, group_name: &str, index: usize, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let group = group_name.to_owned();
        let rows = self.chain_replace_options.as_ref().map_or(0, Vec::len);

        v_flex()
            .w_full()
            .gap(px(4.))
            .pt(px(4.))
            .border_t_1()
            .border_color(theme.border)
            .child(
                Input::new(&self.chain_replace_input)
                    .xsmall()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).xsmall().text_color(theme.muted_foreground)),
            )
            .when_else(
                rows == 0,
                |pane| {
                    pane.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(tr("proxies.page.empty.noProxies", "No proxies")),
                    )
                },
                |pane| {
                    pane.child(
                        uniform_list(
                            ("chain-replace", index),
                            rows,
                            cx.processor(move |view, range: Range<usize>, _, cx| {
                                range
                                    .filter_map(|row| {
                                        let source = *view.chain_replace_options.as_ref()?.get(row)?;
                                        let (proxies, chain_group) = view.group_view(&group)?;
                                        let name = member_at(proxies, chain_group, source)?.name.as_str().to_owned();
                                        let replacement = name.clone();
                                        let group = group.clone();
                                        Some(
                                            div()
                                                .id(("chain-replace-option", source))
                                                .w_full()
                                                .h(px(28.))
                                                .px(px(6.))
                                                .py(px(4.))
                                                .rounded(px(5.))
                                                .cursor_pointer()
                                                .text_size(px(12.))
                                                .truncate()
                                                .hover(|style| style.bg(cx.theme().list_hover))
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    view.chain_replace_hop(&group, index, replacement.clone(), cx);
                                                }))
                                                .child(name),
                                        )
                                    })
                                    .collect()
                            }),
                        )
                        .w_full()
                        .h(px(28. * rows.min(5) as f32)),
                    )
                },
            )
    }

    pub(super) fn render_chain_confirm_modal(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("chain-confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(theme.foreground.opacity(0.35))
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.chain_confirm_enable_open = false;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("chain-confirm-dialog")
                    .w_full()
                    .max_w(px(440.))
                    .p(px(18.))
                    .gap(px(12.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(Icon::new(IconName::TriangleAlert).text_color(theme.warning))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.popover_foreground)
                                    .child(tr("proxies.page.actions.toggleChain", "Chain Proxy")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(tr(
                                "proxies.page.chain.warning",
                                "Chain proxy will significantly reduce network speed. If you do not have a clear business need, or do not understand this configuration, keep it disabled.",
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                Button::new("chain-confirm-keep-disabled")
                                    .small()
                                    .primary()
                                    .label(tr("proxies.page.chain.keepDisabled", "Keep disabled"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.chain_confirm_enable_open = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("chain-confirm-enable")
                                    .small()
                                    .ghost()
                                    .label(tr("proxies.page.chain.confirmEnable", "I understand, enable"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.chain_confirm_enable_open = false;
                                        this.set_chain_mode(true, window, cx);
                                    })),
                            ),
                    ),
            )
    }

    pub(super) fn render_chain_overview_modal(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let entries = self.chain_overview_entries();
        let enabled: Vec<ChainOverviewEntry> = entries.iter().filter(|e| e.active).cloned().collect();
        let saved: Vec<ChainOverviewEntry> = entries.iter().filter(|e| !e.active).cloned().collect();
        let enabled_groups: Vec<String> = enabled.iter().map(|e| e.group_name.clone()).collect();
        let saved_groups: Vec<String> = saved.iter().map(|e| e.group_name.clone()).collect();
        let pending_clear = self.chain_clear_unused_confirm.clone();

        div()
            .id("chain-overview-backdrop")
            .absolute()
            .inset_0()
            .bg(theme.foreground.opacity(0.35))
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.chain_overview_open = false;
                this.chain_clear_unused_confirm = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("chain-overview-dialog")
                    .w_full()
                    .max_w(px(500.))
                    .max_h(px(480.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(16.))
                            .py(px(10.))
                            .justify_between()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.popover_foreground)
                                    .child(tr("proxies.page.chain.overview", "Proxy chains")),
                            )
                            .child(
                                Button::new("chain-overview-close")
                                    .small()
                                    .ghost()
                                    .icon(Icon::new(IconName::Close))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.chain_overview_open = false;
                                        this.chain_clear_unused_confirm = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h_0().w_full().p(px(12.)).overflow_y_scrollbar().child(
                            v_flex()
                                .w_full()
                                .gap(px(12.))
                                .when(!enabled.is_empty(), |this| {
                                    this.child(self.render_chain_overview_section(
                                        tr("shared.statuses.enabled", "Enabled"),
                                        &enabled,
                                        true,
                                        cx,
                                    ))
                                })
                                .when(!saved.is_empty(), |this| {
                                    this.child(self.render_chain_overview_section(
                                        tr("proxies.page.chain.saved", "Saved"),
                                        &saved,
                                        false,
                                        cx,
                                    ))
                                })
                                .when(enabled.is_empty() && saved.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .py(px(16.))
                                            .text_center()
                                            .text_size(px(13.))
                                            .text_color(theme.muted_foreground)
                                            .child(tr("shared.statuses.empty", "Empty")),
                                    )
                                }),
                        ),
                    )
                    .when_some(pending_clear, |this, groups_to_clear| {
                        let count = groups_to_clear.len();
                        this.child(
                            v_flex()
                                .w_full()
                                .flex_shrink_0()
                                .p(px(12.))
                                .gap(px(8.))
                                .border_t_1()
                                .border_color(theme.warning.opacity(0.45))
                                .bg(theme.warning.opacity(0.08))
                                .child(
                                    div().text_size(px(12.)).text_color(theme.foreground).child(tr_count(
                                        "proxies.page.chain.confirmClear",
                                        "Delete inactive chains from this profile ({{count}})? Enabled chains will be kept.",
                                        count,
                                    )),
                                )
                                .child(
                                    h_flex()
                                        .justify_end()
                                        .gap(px(6.))
                                        .child(
                                            Button::new("chain-clear-cancel")
                                                .xsmall()
                                                .ghost()
                                                .label(tr("shared.actions.cancel", "Cancel"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.chain_clear_unused_confirm = None;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("chain-clear-confirm")
                                                .xsmall()
                                                .danger()
                                                .label(tr("shared.actions.delete", "Delete"))
                                                .disabled(self.chain_pending)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.chain_clear_unused_confirm = None;
                                                    this.apply_chain_action(
                                                        groups_to_clear.clone(),
                                                        ChainAction::ClearUnused,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(14.))
                            .py(px(10.))
                            .justify_end()
                            .gap(px(8.))
                            .border_t_1()
                            .border_color(theme.border)
                            .when(!enabled_groups.is_empty(), |row| {
                                row.child(
                                    Button::new("chain-disconnect-all")
                                        .small()
                                        .ghost()
                                        .label(tr("proxies.page.chain.disconnectAll", "Disconnect all"))
                                        .disabled(self.chain_pending)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.apply_chain_action(
                                                enabled_groups.clone(),
                                                ChainAction::Disconnect,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .when(!saved_groups.is_empty(), |row| {
                                row.child(
                                    Button::new("chain-clear-unused")
                                        .small()
                                        .danger()
                                        .ghost()
                                        .label(tr("proxies.page.chain.clearUnused", "Clear unused"))
                                        .disabled(self.chain_pending)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.chain_clear_unused_confirm = Some(saved_groups.clone());
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
    }

    fn render_chain_overview_section(
        &self,
        title: String,
        entries: &[ChainOverviewEntry],
        highlight: bool,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if highlight {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    })
                    .child(format!("{title} ({})", entries.len())),
            )
            .children(entries.iter().enumerate().map(|(ix, entry)| {
                let path = entry.nodes.join(" -> ");
                let g_open = entry.group_name.clone();
                let g_toggle = entry.group_name.clone();
                let g_delete = entry.group_name.clone();
                let nodes_connect = entry.nodes.clone();
                let active = entry.active;
                let editable = entry.editable;

                h_flex()
                    .w_full()
                    .p(px(8.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "chain-ov-open-{highlight}-{ix}-{}",
                                entry.group_name
                            )))
                            .flex_1()
                            .min_w_0()
                            .when(editable && !self.chain_pending, |this| {
                                this.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_chain_group(g_open.clone(), window, cx);
                                }))
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(entry.group_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(theme.muted_foreground)
                                            .child(path),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("chain-ov-toggle-{highlight}-{ix}")))
                            .xsmall()
                            .ghost()
                            .label(if active {
                                tr("proxies.page.actions.disconnect", "Disconnect")
                            } else {
                                tr("proxies.page.actions.connect", "Connect")
                            })
                            .disabled(self.chain_pending || !editable)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let action = if active {
                                    ChainAction::Disconnect
                                } else {
                                    ChainAction::Connect(nodes_connect.iter().map(|n| n.as_str().into()).collect())
                                };
                                this.apply_chain_action(vec![g_toggle.clone()], action, cx);
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("chain-ov-del-{highlight}-{ix}")))
                            .xsmall()
                            .danger()
                            .ghost()
                            .icon(Icon::new(IconName::Delete))
                            .tooltip(tr("shared.actions.delete", "Delete"))
                            .disabled(self.chain_pending)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_chain_action(vec![g_delete.clone()], ChainAction::Delete, cx);
                            })),
                    )
            }))
    }
}
