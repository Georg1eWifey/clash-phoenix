use crate::ui::locale::t;
use crate::ui::style;
use std::ops::Range;

use chrono::Local;
use gpui::{
    Anchor, App, AppContext as _, Context, CursorStyle, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, relative, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Sizable as _};

use super::actions::{UpdateMode, remote_url};
use super::dialogs;
use super::editor::EditorTarget;
use super::enhancements::{SequenceKind, SequenceTarget};
use super::format::format_next_update_at;
use super::{NextUpdateState, ProfileCardMeta, ProfilesPage};
use crate::config::PrfItem;
use crate::ui::format::profile_time;
use crate::ui::format::{ExpireState, expire_state_at};
use crate::ui::kit;

const CARD_HEIGHT: f32 = 108.0;
const GRID_GAP: f32 = 8.0;

struct DraggedProfile {
    uid: String,
    name: String,
}

pub(super) struct DragPreview(pub(super) String);

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        kit::row()
            .gap(px(6.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme.primary.opacity(0.5))
            .shadow_md()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(kit::material("DragIndicatorRounded", 18., theme.muted_foreground))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.0.clone()),
            )
    }
}

struct CardLabels {
    now_ts: i64,
    remote_type: SharedString,
    local_type: SharedString,
    select: SharedString,
    refresh: SharedString,
    more_actions: SharedString,
    from: SharedString,
    loading: SharedString,
    unknown: SharedString,
    show_last: SharedString,
    show_next: SharedString,
    update_time: SharedString,
    used_total: SharedString,
    expire_time: SharedString,
}

impl CardLabels {
    fn new() -> Self {
        Self {
            now_ts: Local::now().timestamp(),
            remote_type: t!("profiles.modals.profileForm.types.remote"),
            local_type: t!("profiles.modals.profileForm.types.local"),
            select: t!("profiles.components.menu.select"),
            refresh: t!("shared.actions.refresh"),
            more_actions: t!("shared.actions.showDetails"),
            from: t!("shared.labels.from"),
            loading: t!("shared.statuses.loading"),
            unknown: t!("profiles.components.profileItem.status.unknown"),
            show_last: t!("profiles.components.profileItem.tooltips.showLast"),
            show_next: t!("profiles.components.profileItem.tooltips.showNext"),
            update_time: t!("shared.labels.updateTime"),
            used_total: t!("shared.labels.usedTotal"),
            expire_time: t!("shared.labels.expireTime"),
        }
    }
}

fn menu_item(
    view: &WeakEntity<ProfilesPage>,
    label: impl Into<SharedString>,
    action: impl Fn(&mut ProfilesPage, &mut Window, &mut Context<ProfilesPage>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = view.update(cx, |page, cx| action(page, window, cx));
    })
}

fn profile_menu(mut menu: PopupMenu, item: PrfItem, view: &WeakEntity<ProfilesPage>) -> PopupMenu {
    let Some(uid) = item.uid.as_ref().map(ToString::to_string) else {
        return menu;
    };
    let name = item.name.as_deref().unwrap_or("Profile").to_owned();
    let url = remote_url(&item);
    let remote = url.is_some();
    let option = item.option.as_ref();
    let merge = option
        .and_then(|opt| opt.merge.as_deref())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let script = option
        .and_then(|opt| opt.script.as_deref())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let rules = option
        .and_then(|opt| opt.rules.as_deref())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let proxies = option
        .and_then(|opt| opt.proxies.as_deref())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let groups = option
        .and_then(|opt| opt.groups.as_deref())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);

    menu = menu.min_w(px(164.)).scrollable(true);
    if remote && let Some(home) = item.home.as_deref().filter(|s| !s.is_empty()).map(str::to_owned) {
        menu = menu.item(menu_item(
            view,
            t!("profiles.components.menu.home"),
            move |this, _, cx| {
                this.open_home_url(home.clone(), cx);
            },
        ));
    }
    let select_uid = uid.clone();
    menu = menu.item(menu_item(
        view,
        t!("profiles.components.menu.select"),
        move |this, _, cx| {
            this.select_profile(select_uid.clone(), true, cx);
        },
    ));
    let nodes_uid = uid.clone();
    menu = menu.item(menu_item(view, super::add_nodes_label(), move |this, window, cx| {
        this.open_add_nodes(Some(nodes_uid.clone()), String::new(), window, cx);
    }));
    if let Some(url) = url.map(str::to_owned) {
        let share_name = name;
        menu = menu.item(menu_item(
            view,
            t!("profiles.components.menu.shareQrCode"),
            move |this, _, cx| {
                this.share_qr(&url, &share_name, cx);
            },
        ));
    }
    let file = EditorTarget::ProfileFile { uid: uid.clone() };
    let edit_item = item.clone();
    menu = menu
        .separator()
        .item(menu_item(
            view,
            t!("profiles.components.menu.editInfo"),
            move |this, window, cx| {
                this.open_edit_form(&edit_item, window, cx);
            },
        ))
        .item(menu_item(
            view,
            t!("profiles.components.menu.editFile"),
            move |this, window, cx| {
                this.open_code_editor(file.clone(), window, cx);
            },
        ));

    let open_uid = uid.clone();
    menu = menu.item(menu_item(
        view,
        t!("profiles.components.menu.openFile"),
        move |this, _, cx| {
            this.open_profile_external(open_uid.clone(), cx);
        },
    ));

    menu = menu.separator();
    for (kind, id, label) in [
        (SequenceKind::Rules, rules, t!("profiles.components.menu.editRules")),
        (
            SequenceKind::Proxies,
            proxies.clone(),
            t!("profiles.components.menu.editProxies"),
        ),
        (
            SequenceKind::Groups,
            groups.clone(),
            t!("profiles.components.menu.editGroups"),
        ),
    ] {
        let target = id.map(|companion_uid| SequenceTarget {
            kind,
            profile_uid: uid.clone(),
            companion_uid,
            groups_uid: groups.clone(),
            proxies_uid: proxies.clone(),
            merge_uid: merge.clone(),
        });
        let disabled = target.is_none();
        menu = menu.item(
            menu_item(view, label, move |this, window, cx| {
                if let Some(target) = target.clone() {
                    this.open_sequence_editor(target, window, cx);
                }
            })
            .disabled(disabled),
        );
    }
    for (target, label) in [
        (
            merge.map(|uid| EditorTarget::ProfileMerge { uid }),
            t!("profiles.components.menu.extendConfig"),
        ),
        (
            script.map(|uid| EditorTarget::ProfileScript { uid }),
            t!("profiles.components.menu.extendScript"),
        ),
    ] {
        let disabled = target.is_none();
        menu = menu.item(
            menu_item(view, label, move |this, window, cx| {
                if let Some(target) = target.clone() {
                    this.open_code_editor(target, window, cx);
                }
            })
            .disabled(disabled),
        );
    }

    let blocked_uid = uid.clone();
    menu = menu.item(menu_item(
        view,
        t!("profiles.modals.adBlock.title"),
        move |this, window, cx| {
            this.open_ad_block(blocked_uid.clone(), window, cx);
        },
    ));

    if remote {
        menu = menu.separator();
        for (mode, label) in [
            (UpdateMode::Direct, t!("profiles.components.menu.update")),
            (UpdateMode::ViaProxy, t!("profiles.components.menu.updateViaProxy")),
        ] {
            let update_uid = uid.clone();
            menu = menu.item(menu_item(view, label, move |this, _, cx| {
                this.update_profile_item(update_uid.clone(), mode, cx);
            }));
        }
    }

    menu.separator().item(
        menu_item(view, t!("shared.actions.delete"), move |this, _, cx| {
            if this.batch_mode {
                this.toggle_batch_selection(&uid, cx);
            } else {
                this.request_delete_single(uid.clone(), cx);
            }
        })
        .danger(),
    )
}

fn columns_for_width(width: f32) -> u16 {
    // Up to 4 columns until a column would pass 480px, minimum card width 260px.
    let minimum = ((width - 24.) / 4.).clamp(260., 480.);
    ((width + GRID_GAP) / (minimum + GRID_GAP)).floor().max(1.) as u16
}

fn measure_grid_width(container: Div, columns: u16, cx: &Context<ProfilesPage>) -> Div {
    let view = cx.entity().downgrade();
    container.on_children_prepainted(move |bounds, _, cx| {
        let Some(grid) = bounds.first() else {
            return;
        };
        let next = columns_for_width(grid.size.width.into());
        if columns != next {
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| {
                    this.grid_columns = next;
                    cx.notify();
                });
            });
        }
    })
}

pub(super) fn render_empty_profiles(cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    kit::column()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .px(px(24.))
        .py(px(32.))
        .rounded(px(style::RADIUS_LG))
        .bg(theme.background)
        .border_1()
        .border_dashed()
        .border_color(theme.border)
        .child(
            div()
                .size(px(44.))
                .rounded(px(style::RADIUS_LG))
                .bg(theme.primary.opacity(0.10))
                .flex()
                .items_center()
                .justify_center()
                .child(kit::material("DnsOutlined", 24., theme.primary)),
        )
        .child(
            div()
                .text_size(px(style::TEXT_LG))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(t!("shared.statuses.empty")),
        )
        .child(
            div()
                .text_center()
                .text_size(px(style::TEXT_MD))
                .text_color(theme.muted_foreground)
                .child(t!("profiles.page.empty.hint")),
        )
        .child(
            dialogs::primary_button("empty-new-profile", t!("shared.actions.new"))
                .on_click(cx.listener(|this, _, window, cx| this.open_create_form(window, cx))),
        )
}

pub(super) fn render_profile_grid(page: &ProfilesPage, cx: &Context<ProfilesPage>) -> Div {
    let columns = page.grid_columns.max(1);
    let labels = CardLabels::new();
    let grid = div().grid().w_full().grid_cols(columns).gap(px(GRID_GAP)).children(
        page.cached_profiles
            .iter()
            .map(|meta| render_profile_card(page, meta, &labels, cx)),
    );
    measure_grid_width(div().flex_shrink_0().w_full().child(grid), columns, cx)
}

pub(super) fn render_virtual_profile_grid(page: &ProfilesPage, cx: &Context<ProfilesPage>) -> Div {
    let columns = page.grid_columns.max(1) as usize;
    let total = page.cached_profiles.len();
    let row_count = total.div_ceil(columns);

    let list = uniform_list(
        "profiles-grid-virtual",
        row_count,
        cx.processor(move |this, range: Range<usize>, _, cx| {
            let cols = this.grid_columns.max(1) as usize;
            let labels = CardLabels::new();
            range
                .map(|row_idx| {
                    let start = row_idx * cols;
                    let end = (start + cols).min(this.cached_profiles.len());
                    let mut row = div()
                        .grid()
                        .w_full()
                        .grid_cols(cols as u16)
                        .gap(px(GRID_GAP))
                        .h(px(CARD_HEIGHT + GRID_GAP))
                        .pb(px(GRID_GAP));
                    for meta in &this.cached_profiles[start..end] {
                        row = row.child(render_profile_card(this, meta, &labels, cx));
                    }
                    row
                })
                .collect::<Vec<_>>()
        }),
    )
    .size_full();

    measure_grid_width(
        div().flex_1().min_h_0().w_full().px(px(12.)).child(list),
        page.grid_columns.max(1),
        cx,
    )
}

fn render_profile_card(
    page: &ProfilesPage,
    meta: &ProfileCardMeta,
    labels: &CardLabels,
    cx: &Context<ProfilesPage>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let uid = meta.uid.clone();
    let current = page.profiles.current.as_deref();
    let selected = page.switching_uid.as_deref().or(current) == Some(uid.as_str());
    let batch_checked = page.batch_mode && page.selected_uids.contains(&uid);
    let activating = page.switching_uid.as_deref() == Some(uid.as_str())
        || (page.reactivate_job.busy() && current == Some(uid.as_str()))
        || page.deleting_uids.contains(&uid);

    let header = render_header(page, meta, selected, batch_checked, labels, cx);
    let middle = render_meta(page, meta, labels, cx);
    let footer = render_footer(meta, labels, cx);

    let click_uid = uid.clone();
    let drop_uid = uid.clone();
    let menu_uid = uid.clone();
    let view = cx.entity().downgrade();

    let highlighted = batch_checked || (selected && !page.batch_mode);
    let border_color = if highlighted {
        theme.primary.opacity(0.72)
    } else {
        theme.border
    };

    let key_uid = uid.clone();
    dialogs::focus_ring(kit::column().id(SharedString::from(format!("profile-card-{uid}"))), cx)
        .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "delete" && !this.batch_mode && !activating {
                cx.stop_propagation();
                this.request_delete_single(key_uid.clone(), cx);
            }
        }))
        .gap(px(4.))
        .min_w_0()
        .h(px(CARD_HEIGHT))
        .relative()
        .overflow_hidden()
        .rounded(px(10.))
        .px(px(14.))
        .py(px(10.))
        .bg(theme.background)
        .border_1()
        .border_color(border_color)
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .when(!highlighted, |card| {
            card.hover(|style| style.border_color(theme.foreground.opacity(0.28)))
        })
        .when(highlighted, |card| {
            card.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(9.))
                    .bg(theme.primary.opacity(if theme.is_dark() { 0.11 } else { 0.055 })),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if activating {
                return;
            }
            if this.batch_mode {
                this.toggle_batch_selection(&click_uid, cx);
            } else {
                this.select_profile(click_uid.clone(), false, cx);
            }
        }))
        .drag_over::<DraggedProfile>(|style, _, _, cx| {
            style.bg(cx.theme().drop_target).border_color(cx.theme().primary)
        })
        .on_drop(cx.listener(move |this, dragged: &DraggedProfile, _, cx| {
            this.reorder_profiles(dragged.uid.clone(), drop_uid.clone(), cx);
        }))
        .child(header)
        .child(middle)
        .child(footer)
        .when(activating, |card| {
            card.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .rounded(px(9.))
                    .bg(theme.background.opacity(0.68))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(kit::spinner(theme.primary).size(px(18.))),
            )
        })
        .context_menu(move |menu, _, cx| {
            let item = view
                .read_with(cx, |page, _| page.get_profile_item(&menu_uid).cloned())
                .ok()
                .flatten();
            match item {
                Some(item) => profile_menu(menu, item, &view),
                None => menu,
            }
        })
        .occlude(true)
}

fn render_header(
    page: &ProfilesPage,
    meta: &ProfileCardMeta,
    selected: bool,
    batch_checked: bool,
    labels: &CardLabels,
    cx: &Context<ProfilesPage>,
) -> Div {
    let theme = cx.theme();
    let uid = &meta.uid;
    let name = meta.name.clone();
    let mut row = kit::row().gap(px(4.)).h(px(26.)).flex_shrink_0();

    if page.batch_mode {
        let toggle_uid = uid.clone();
        row = row.child(
            kit::icon_button(
                SharedString::from(format!("batch-chk-{uid}")),
                kit::ButtonIcon::Compact(
                    if batch_checked {
                        "CheckBoxRounded"
                    } else {
                        "CheckBoxOutlineBlankRounded"
                    },
                    if batch_checked {
                        theme.primary
                    } else {
                        theme.muted_foreground
                    },
                ),
                labels.select.clone(),
                cx,
            )
            .ml(px(-4.))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_batch_selection(&toggle_uid, cx);
            })),
        );
    }

    let key_uid = uid.clone();
    let drag = DraggedProfile {
        uid: uid.clone(),
        name: name.clone(),
    };
    row = row.child(
        dialogs::focus_ring(div().id(SharedString::from(format!("profile-handle-{uid}"))), cx)
            .cursor(CursorStyle::OpenHand)
            .ml(px(-4.))
            .size(px(22.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .hover(|s| s.bg(theme.muted))
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| DragPreview(drag.name.clone())))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    "up" => -(this.grid_columns.max(1) as isize),
                    "down" => this.grid_columns.max(1) as isize,
                    _ => return,
                };
                cx.stop_propagation();
                this.move_profile_step(&key_uid, delta, cx);
            }))
            .child(kit::material(
                "DragIndicatorRounded",
                18.,
                theme.muted_foreground.opacity(0.75),
            )),
    );

    if selected && !page.batch_mode {
        row = row.child(div().size(px(7.)).rounded_full().flex_shrink_0().bg(theme.primary));
    }

    row = row.child(
        div()
            .id(SharedString::from(format!("profile-name-{uid}")))
            .min_w_0()
            .flex_1()
            .text_size(px(style::TEXT_LG))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(px(22.))
            .text_color(if selected { theme.primary } else { theme.foreground })
            .truncate()
            .child(crate::ui::kit::name(name.clone()))
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx)),
    );

    if !page.batch_mode {
        let mut right_actions = kit::row().gap(px(2.)).flex_shrink_0().mr(px(-4.));
        if meta.blocklists > 0 {
            let blocked_uid = uid.clone();
            right_actions = right_actions.child(
                kit::icon_button(
                    SharedString::from(format!("profile-ad-block-{uid}")),
                    kit::ButtonIcon::Compact("ShieldRounded", theme.success),
                    format!("{}: {}", t!("profiles.modals.adBlock.title"), meta.blocklists),
                    cx,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_ad_block(blocked_uid.clone(), window, cx);
                })),
            );
        }
        if meta.is_remote {
            let busy = page.updating_uids.contains(uid);
            let error = page.update_errors.get(uid);
            let update_uid = uid.clone();
            let refresh_btn = if busy {
                kit::loading_icon_button(
                    SharedString::from(format!("profile-update-{uid}")),
                    labels.refresh.clone(),
                    26.,
                )
            } else {
                let (icon, label, color) = error.map_or_else(
                    || ("RefreshRounded", labels.refresh.clone(), theme.muted_foreground),
                    |error| {
                        let retry = t!("shared.actions.retry");
                        ("WarningAmberRounded", format!("{retry}: {error}").into(), theme.danger)
                    },
                );
                kit::icon_button(
                    SharedString::from(format!("profile-update-{uid}")),
                    kit::ButtonIcon::Compact(icon, color),
                    label,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.update_profile_item(update_uid.clone(), UpdateMode::Configured, cx);
                }))
            };
            right_actions = right_actions.child(refresh_btn);
        }

        let menu_uid = uid.clone();
        let view = cx.entity().downgrade();
        let more_btn = kit::icon_button(
            SharedString::from(format!("profile-more-{uid}")),
            kit::ButtonIcon::Compact("MoreVert", theme.muted_foreground),
            labels.more_actions.clone(),
            cx,
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let item = view
                .read_with(cx, |page, _| page.get_profile_item(&menu_uid).cloned())
                .ok()
                .flatten();
            match item {
                Some(item) => profile_menu(menu, item, &view),
                None => menu,
            }
        });

        right_actions = right_actions.child(
            div()
                .id(SharedString::from(format!("profile-more-wrap-{uid}")))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(more_btn),
        );
        row = row.child(
            div()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(right_actions),
        );
    }

    row
}

fn render_meta(page: &ProfilesPage, meta: &ProfileCardMeta, labels: &CardLabels, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let uid = &meta.uid;
    let (badge_icon, badge_label, badge_color) = if meta.is_remote {
        ("LanguageRounded", &labels.remote_type, theme.info)
    } else {
        ("TextSnippetOutlined", &labels.local_type, theme.secondary)
    };

    let type_pill = kit::row()
        .gap(px(4.))
        .flex_shrink_0()
        .px(px(6.))
        .h(px(20.))
        .rounded(px(5.))
        .bg(badge_color.opacity(0.13))
        .child(kit::material(badge_icon, 12., badge_color))
        .child(
            div()
                .text_size(px(style::TEXT_XS))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(badge_color)
                .child(badge_label.clone()),
        );

    let (subtitle, hint) = match (&meta.desc, meta.is_remote) {
        (Some(desc), true) if !meta.host.is_empty() => (desc.clone(), format!("{desc}\n{} {}", labels.from, meta.host)),
        (Some(desc), _) => (desc.clone(), desc.clone()),
        (None, true) if !meta.host.is_empty() => (meta.host.clone(), format!("{} {}", labels.from, meta.host)),
        _ => (String::new(), String::new()),
    };

    let mut row = kit::row()
        .gap(px(6.))
        .h(px(24.))
        .flex_shrink_0()
        .child(type_pill)
        .child(
            div()
                .id(SharedString::from(format!("profile-meta-{uid}")))
                .min_w_0()
                .flex_1()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .truncate()
                .child(subtitle)
                .when(!hint.is_empty(), |el| {
                    el.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                }),
        );

    if meta.is_remote {
        let showing_next = page.show_next_update.contains(uid);
        let time_label = if showing_next {
            match page.next_update_times.get(uid) {
                Some(NextUpdateState::Loading) => labels.loading.to_string(),
                Some(NextUpdateState::Failed) => labels.unknown.to_string(),
                Some(NextUpdateState::Loaded(next)) => {
                    format_next_update_at(*next, meta.update_interval, meta.allow_auto_update, labels.now_ts)
                }
                None => format_next_update_at(None, meta.update_interval, meta.allow_auto_update, labels.now_ts),
            }
        } else {
            profile_time(meta.updated, labels.now_ts)
        };

        if !time_label.is_empty() {
            let tooltip = if showing_next {
                labels.show_last.to_string()
            } else {
                format!(
                    "{}: {}\n{}",
                    labels.update_time, meta.updated_datetime, labels.show_next
                )
            };
            let toggle_uid = uid.clone();
            row = row.child(
                dialogs::focus_ring(div().id(SharedString::from(format!("profile-time-{uid}"))), cx)
                    .flex_shrink_0()
                    .max_w(px(120.))
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .cursor_pointer()
                    .border_b_1()
                    .border_dashed()
                    .border_color(gpui::transparent_black())
                    .hover(|style| style.text_color(theme.primary).border_color(theme.primary))
                    .child(time_label)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_next_update(toggle_uid.clone(), cx);
                    })),
            );
        }
    }

    row
}

fn render_footer(meta: &ProfileCardMeta, labels: &CardLabels, cx: &App) -> Div {
    let theme = cx.theme();
    if let Some(extra) = meta.extra {
        let pct = meta.extra_percent;
        let bar_color = if pct >= 95.0 {
            theme.danger
        } else if pct >= 80.0 {
            theme.warning
        } else {
            theme.primary
        };
        let expire_color = match expire_state_at(extra.expire, labels.now_ts) {
            ExpireState::Expired => theme.danger,
            ExpireState::Soon => theme.warning,
            ExpireState::Normal | ExpireState::None => theme.muted_foreground,
        };
        let used_tip = labels.used_total.clone();
        let expire_tip = labels.expire_time.clone();

        let mut footer = kit::column().gap(px(5.)).mt_auto().child(
            kit::row()
                .justify_between()
                .gap(px(8.))
                .h(px(18.))
                .text_size(px(style::TEXT_SM))
                .child(
                    div()
                        .id(SharedString::from(format!("profile-used-{}", meta.uid)))
                        .min_w_0()
                        .truncate()
                        .text_color(theme.foreground.opacity(0.86))
                        .child(meta.extra_usage_label.clone())
                        .tooltip(move |window, cx| Tooltip::new(used_tip.clone()).build(window, cx)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("profile-exp-{}", meta.uid)))
                        .flex_shrink_0()
                        .text_color(expire_color)
                        .child(meta.extra_expire_label.clone())
                        .tooltip(move |window, cx| Tooltip::new(expire_tip.clone()).build(window, cx)),
                ),
        );

        if extra.total > 0 {
            footer = footer.child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(theme.muted)
                    .child(div().h_full().rounded_full().w(relative(pct / 100.0)).bg(bar_color)),
            );
        }
        return footer;
    }

    let left_info = if let Some(interval) = &meta.auto_update_summary {
        kit::row()
            .gap(px(4.))
            .text_size(px(11.5))
            .text_color(theme.muted_foreground)
            .child(kit::material("UpdateOutlined", 13., theme.muted_foreground))
            .child(interval.clone())
    } else {
        div()
    };

    let right_date = if !meta.updated_date.is_empty() {
        let tip = format!("{}: {}", labels.update_time, meta.updated_datetime);
        div()
            .id(SharedString::from(format!("profile-updated-{}", meta.uid)))
            .text_size(px(11.5))
            .text_color(theme.muted_foreground)
            .child(meta.updated_date.clone())
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .into_any_element()
    } else {
        div().into_any_element()
    };

    kit::row()
        .mt_auto()
        .h(px(20.))
        .justify_between()
        .gap(px(8.))
        .child(left_info)
        .child(right_date)
}

pub(super) fn render_global_enhancements(page: &ProfilesPage, window: &Window, cx: &Context<ProfilesPage>) -> Div {
    let cols = if window.viewport_size().width >= px(620.) { 2 } else { 1 };
    let script_logs = page.chain_logs.get("Script");
    let script_error_count = script_logs.map_or(0, |logs| {
        logs.iter()
            .filter(|(level, _)| matches!(level.as_str(), "error" | "exception"))
            .count()
    });
    div()
        .grid()
        .w_full()
        .grid_cols(cols)
        .gap(px(GRID_GAP))
        .flex_shrink_0()
        .child(render_global_card(page, EditorTarget::GlobalMerge, 0, cx))
        .child(render_global_card(
            page,
            EditorTarget::GlobalScript,
            script_error_count,
            cx,
        ))
}

fn render_global_card(
    page: &ProfilesPage,
    target: EditorTarget,
    error_count: usize,
    cx: &Context<ProfilesPage>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let title = target.title();
    let script = target == EditorTarget::GlobalScript;
    let has_error = error_count > 0;
    let (id, uid, chip, accent, icon) = if script {
        (
            "global-script-card",
            "Script",
            t!("profiles.components.more.chips.script"),
            theme.secondary,
            "CodeRounded",
        )
    } else {
        (
            "global-merge-card",
            "Merge",
            t!("profiles.components.more.chips.merge"),
            theme.primary,
            "ExtensionOutlined",
        )
    };

    let pending = page.switching_extension;
    let on = match pending {
        Some((switching, on)) if switching == uid => on,
        _ => page.verge.applies_extension(uid),
    };
    // Stopping the click here keeps it from counting towards opening the card.
    let switch = kit::row()
        .id(SharedString::from(format!("{id}-switch-area")))
        .gap(px(6.))
        .flex_shrink_0()
        .on_click(|_, _, cx| cx.stop_propagation())
        .when(pending.is_some_and(|(switching, _)| switching == uid), |d| {
            d.child(kit::spinner(theme.foreground).size_3())
        })
        .child(kit::toggle(
            SharedString::from(format!("{id}-switch")),
            on,
            pending.is_none(),
            cx,
            cx.listener(move |this, on: &bool, _, cx| this.toggle_global_extension(uid, *on, cx)),
        ));
    let (chip, chip_color) = if on {
        (chip, accent)
    } else {
        (t!("profiles.components.more.global.off"), theme.muted_foreground)
    };
    let edit_label = t!("shared.actions.edit");
    let open_label = t!("profiles.components.menu.openFile");
    let edit_target = target.clone();
    let dbl_target = target.clone();
    let menu_target = target;
    let view = cx.entity().downgrade();

    let left_slot = if script {
        let log_title = t!("profiles.modals.logViewer.title").to_string();
        let log_color = if has_error {
            theme.danger
        } else {
            theme.muted_foreground
        };
        Button::new("script-console")
            .ghost()
            .xsmall()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(style::RADIUS_SM))
            .min_w_0()
            .flex_shrink(1.)
            .when(has_error, |btn| btn.bg(theme.danger.opacity(0.10)))
            .tooltip(log_title.clone())
            .child(
                kit::row()
                    .min_w_0()
                    .gap(px(5.))
                    .child(kit::material("FeaturedPlayListRounded", 15., log_color))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(style::TEXT_SM))
                            .font_weight(if has_error {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(log_color)
                            .child(if has_error {
                                format!("{log_title} ({error_count})")
                            } else {
                                log_title.clone()
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_log_viewer(log_title.clone(), "Script".to_owned(), cx);
            }))
            .into_any_element()
    } else {
        div()
            .text_size(px(style::TEXT_SM))
            .text_color(theme.muted_foreground)
            .child("YAML")
            .into_any_element()
    };

    let right_actions = kit::row()
        .gap(px(4.))
        .flex_shrink_0()
        .child(
            Button::new(SharedString::from(format!("{id}-edit")))
                .ghost()
                .xsmall()
                .h(px(26.))
                .px(px(8.))
                .rounded(px(style::RADIUS_SM))
                .bg(theme.muted.opacity(0.65))
                .tooltip(t!("profiles.components.menu.editFile"))
                .child(
                    kit::row()
                        .gap(px(5.))
                        .child(kit::material("EditRounded", 14., theme.foreground))
                        .child(
                            div()
                                .text_size(px(style::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(edit_label),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_code_editor(edit_target.clone(), window, cx);
                })),
        )
        .child(
            kit::icon_button(
                SharedString::from(format!("{id}-open")),
                kit::ButtonIcon::Compact("OpenInNewRounded", theme.muted_foreground),
                open_label,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_profile_external(uid.to_owned(), cx);
            })),
        );

    kit::column()
        .id(id)
        .gap(px(10.))
        .min_w_0()
        .rounded(px(10.))
        .px(px(14.))
        .py(px(10.))
        .bg(theme.background)
        .border_1()
        .border_color(if has_error {
            theme.danger.opacity(0.45)
        } else {
            theme.border
        })
        .hover(|s| s.border_color(theme.primary.opacity(0.45)))
        .cursor_pointer()
        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
            if event.click_count() == 2 {
                this.open_code_editor(dbl_target.clone(), window, cx);
            }
        }))
        .child(
            kit::row()
                .gap(px(8.))
                .justify_between()
                .child(
                    kit::row()
                        .gap(px(8.))
                        .flex_1()
                        .min_w_0()
                        .when(!on, |d| d.opacity(0.55))
                        .child(
                            div()
                                .size(px(26.))
                                .rounded(px(7.))
                                .bg(accent.opacity(0.13))
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .child(kit::material(icon, 16., accent)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-title")))
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.5))
                                .line_height(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .truncate()
                                .child(title.clone())
                                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(7.))
                        .h(px(20.))
                        .rounded(px(5.))
                        .bg(chip_color.opacity(0.13))
                        .flex()
                        .items_center()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(chip_color)
                        .child(chip),
                )
                .child(switch),
        )
        .child(
            kit::row()
                .justify_between()
                .gap(px(8.))
                .h(px(26.))
                .when(!on, |d| d.opacity(0.55))
                .child(left_slot)
                .child(right_actions),
        )
        .context_menu(move |menu, _, _| {
            let target = menu_target.clone();
            menu.min_w(px(140.))
                .item(menu_item(
                    &view,
                    t!("profiles.components.menu.editFile"),
                    move |this, window, cx| {
                        this.open_code_editor(target.clone(), window, cx);
                    },
                ))
                .item(menu_item(
                    &view,
                    t!("profiles.components.menu.openFile"),
                    move |this, _, cx| {
                        this.open_profile_external(uid.to_owned(), cx);
                    },
                ))
        })
        .occlude(true)
}

#[cfg(test)]
mod tests {
    use super::columns_for_width;

    #[test]
    fn profile_grid_uses_available_content_width() {
        for (width, columns) in [
            (250., 1),
            (527., 1),
            (528., 2),
            (891., 3),
            (1064., 4),
            (2431., 4),
            (2432., 5),
        ] {
            assert_eq!(columns_for_width(width), columns);
        }
    }
}
