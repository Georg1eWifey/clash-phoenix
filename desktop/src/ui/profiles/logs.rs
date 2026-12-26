use crate::ui::locale::t;
use crate::ui::style;
use gpui::{
    ClipboardItem, Context, FontWeight, InteractiveElement as _, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::ActiveTheme as _;
use gpui_component::menu::{ContextMenuExt as _, PopupMenuItem};

use super::{ProfilesPage, dialogs};
use crate::ui::kit;

pub(super) struct LogViewerState {
    pub(super) title: String,
    pub(super) log_key: String,
}

pub(super) struct DeleteConfirmation {
    pub(super) uids: Vec<String>,
    pub(super) target_label: String,
    pub(super) deleting: kit::AsyncJob,
}

pub(super) fn render_delete_confirm_modal(
    confirm: &DeleteConfirmation,
    focus: &gpui::FocusHandle,
    window: &mut gpui::Window,
    cx: &mut Context<ProfilesPage>,
) -> gpui::AnyElement {
    let count = confirm.uids.len();
    let summary = if count == 1 && !confirm.target_label.is_empty() {
        confirm.target_label.clone()
    } else {
        format!("{count} {}", t!("profiles.page.batch.summary.items"))
    };

    kit::confirm_dialog(
        kit::Modal {
            id: "profile-delete",
            focus,
            title: t!("profiles.modals.confirmDelete.title"),
            width: 420.,
            busy: confirm.deleting.busy(),
        },
        kit::banner(
            kit::Tone::Error,
            Some(summary.into()),
            t!("profiles.modals.confirmDelete.message"),
            None,
            cx,
        ),
        t!("shared.actions.delete"),
        true,
        cx.listener(|page, action, _, cx| match action {
            kit::ModalAction::Cancel => page.close_modal(cx),
            kit::ModalAction::Confirm => page.execute_confirmed_delete(cx),
        }),
        window,
        cx,
    )
}

pub(super) fn render_log_viewer_modal(
    logs: &LogViewerState,
    entries: &[(String, String)],
    focus: &gpui::FocusHandle,
    window: &mut gpui::Window,
    cx: &mut Context<ProfilesPage>,
) -> gpui::AnyElement {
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
        .text_size(px(style::TEXT_SM))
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
                    .rounded(px(style::RADIUS_MD))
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
                            .text_size(px(style::TEXT_XS))
                            .line_height(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(level.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(style::TEXT_MD))
                            .line_height(px(20.))
                            .text_color(theme.foreground)
                            .child(msg.clone()),
                    )
                    .child(
                        kit::icon_button(
                            ("script-log-copy", idx),
                            kit::ButtonIcon::Compact("ContentCopyRounded", theme.muted_foreground),
                            t!("shared.actions.copy"),
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            kit::notice(t!("shared.feedback.notifications.common.copySuccess").to_string());
                        }),
                    )
                    .context_menu(move |menu, _, _| {
                        let text = text.clone();
                        menu.item(PopupMenuItem::new(t!("shared.actions.copy")).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        }))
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

    let footer = kit::row()
        .child(count_pill)
        .when_some(all_text, |row, text| {
            row.child(
                dialogs::outline_button("copy-all-script-logs", t!("shared.actions.copy"), cx).on_click(
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        kit::notice(t!("shared.feedback.notifications.common.copySuccess").to_string());
                    },
                ),
            )
        })
        .child(
            dialogs::primary_button("done-script-logs", t!("shared.actions.close"))
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
        );
    kit::modal_frame(
        kit::Modal {
            id: "profile-logs",
            focus,
            title: logs.title.clone().into(),
            width: 520.,
            busy: false,
        },
        body,
        footer,
        false,
        cx.listener(|page, _, _, cx| page.close_modal(cx)),
        window,
        cx,
    )
}
