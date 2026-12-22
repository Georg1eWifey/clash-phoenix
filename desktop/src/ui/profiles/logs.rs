use gpui::{
    ClipboardItem, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, Disableable as _};

use super::{ProfilesPage, dialogs};
use crate::ui::kit::{self, tr};

pub(super) struct LogViewerState {
    pub(super) title: String,
    pub(super) log_key: String,
}

pub(super) struct DeleteConfirmation {
    pub(super) uids: Vec<String>,
    pub(super) target_label: String,
    pub(super) deleting: bool,
}

pub(super) fn render_delete_confirm_modal(confirm: &DeleteConfirmation, cx: &Context<ProfilesPage>) -> Div {
    let deleting = confirm.deleting;
    let theme = cx.theme();
    let count = confirm.uids.len();
    let summary = if count == 1 && !confirm.target_label.is_empty() {
        confirm.target_label.clone()
    } else {
        format!("{count} {}", tr("profiles.page.batch.summary.items", "items"))
    };

    dialogs::surface(cx)
        .w(px(420.))
        .child(dialogs::header(
            tr("profiles.modals.confirmDelete.title", "Confirm deletion"),
            !deleting,
            cx,
        ))
        .child(
            kit::column()
                .gap(px(10.))
                .px(px(20.))
                .py(px(16.))
                .child(
                    kit::row()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(theme.danger.opacity(0.08))
                        .border_1()
                        .border_color(theme.danger.opacity(0.25))
                        .child(kit::material("WarningAmberRounded", 20., theme.danger))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .truncate()
                                .child(summary),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(theme.muted_foreground)
                        .child(tr(
                            "profiles.modals.confirmDelete.message",
                            "This operation is not reversible",
                        )),
                ),
        )
        .child(
            dialogs::actions(cx)
                .child(
                    dialogs::outline_button("delete-cancel", tr("shared.actions.cancel", "Cancel"), cx)
                        .disabled(deleting)
                        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
                )
                .child(
                    dialogs::danger_button("delete-confirm", tr("shared.actions.delete", "Delete"))
                        .loading(deleting)
                        .disabled(deleting)
                        .on_click(cx.listener(|this, _, _, cx| this.execute_confirmed_delete(cx))),
                ),
        )
}

pub(super) fn render_log_viewer_modal(
    logs: &LogViewerState,
    entries: &[(String, String)],
    cx: &Context<ProfilesPage>,
) -> Div {
    let theme = cx.theme();
    let error_count = entries
        .iter()
        .filter(|(level, _)| matches!(level.as_str(), "error" | "exception"))
        .count();
    let count_pill = div()
        .px(px(8.))
        .h(px(22.))
        .rounded_full()
        .flex()
        .items_center()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .bg(if error_count > 0 {
            theme.danger.opacity(0.14)
        } else {
            theme.muted
        })
        .text_color(if error_count > 0 {
            theme.danger
        } else {
            theme.muted_foreground
        })
        .child(entries.len().to_string());

    let body = if entries.is_empty() {
        kit::empty(cx)
    } else {
        let mut list = kit::column().gap(px(4.));
        for (idx, (level, msg)) in entries.iter().enumerate() {
            let color = match level.as_str() {
                "error" | "exception" => theme.danger,
                "warn" | "warning" => theme.warning,
                "info" | "log" => theme.info,
                _ => theme.muted_foreground,
            };
            let text = msg.clone();
            let copy_text = msg.clone();
            list = list.child(
                kit::row()
                    .id(("script-log", idx))
                    .items_start()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(if matches!(level.as_str(), "error" | "exception") {
                        theme.danger.opacity(0.06)
                    } else {
                        theme.muted.opacity(0.45)
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .rounded(px(5.))
                            .bg(color.opacity(0.14))
                            .px(px(7.))
                            .py(px(2.))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(level.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(theme.foreground)
                            .child(msg.clone()),
                    )
                    .child(
                        dialogs::compact_icon_button(
                            ("script-log-copy", idx),
                            "ContentCopyRounded",
                            tr("shared.actions.copy", "Copy"),
                            theme.muted_foreground,
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
                        }),
                    )
                    .context_menu(move |menu, _, _| {
                        let text = text.clone();
                        menu.item(
                            PopupMenuItem::new(tr("shared.actions.copy", "Copy")).on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            }),
                        )
                    }),
            );
        }
        list
    };

    let all_text: Option<String> = (!entries.is_empty()).then(|| {
        entries
            .iter()
            .map(|(level, msg)| format!("[{level}] {msg}"))
            .collect::<Vec<_>>()
            .join("\n")
    });

    dialogs::surface(cx)
        .w(px(520.))
        .h(px(440.))
        .child(dialogs::header_with_extra(logs.title.clone(), count_pill, true, cx))
        .child(
            div()
                .id("script-log-scroll")
                .flex_1()
                .min_h_0()
                .px(px(16.))
                .py(px(12.))
                .overflow_y_scrollbar()
                .child(body),
        )
        .child(
            dialogs::actions(cx)
                .when_some(all_text, |row, text| {
                    row.child(
                        dialogs::outline_button("copy-all-script-logs", tr("shared.actions.copy", "Copy"), cx)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
                            }),
                    )
                })
                .child(
                    dialogs::primary_button("done-script-logs", tr("shared.actions.close", "Close"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
                ),
        )
}
