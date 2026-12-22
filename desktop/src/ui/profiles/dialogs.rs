use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    anchored, canvas, deferred, div, fill, point, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Disableable as _, FocusTrapElement as _, Sizable as _};
use qrcode::{Color, QrCode};

use super::editor::render_code_editor;
use super::enhancements::render_sequence_editor;
use super::form::render_form_modal;
use super::logs::{render_delete_confirm_modal, render_log_viewer_modal};
use super::{ActiveView, ProfilesModal, ProfilesPage};
use crate::ui::kit::{self, tr};

pub(super) struct QrCodeModal {
    pub(super) code: Rc<QrCode>,
    pub(super) name: String,
    pub(super) url: String,
}

pub(super) fn icon_button(id: impl Into<ElementId>, icon: &str, label: String, color: Hsla) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .size(px(32.))
        .p_0()
        .rounded(px(8.))
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(crate::ui::motion::icon(
            format!("material/{icon}.svg"),
            20.,
            32.,
            8.,
            color,
        ))
}

pub(super) fn compact_icon_button(id: impl Into<ElementId>, icon: &str, label: String, color: Hsla) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .size(px(26.))
        .p_0()
        .rounded(px(6.))
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(crate::ui::motion::icon(
            format!("material/{icon}.svg"),
            17.,
            26.,
            6.,
            color,
        ))
}

/// Puts a clickable element in the Tab order and outlines it for keyboard users.
/// `tab_stop` alone has no effect on an element that is not focusable.
pub(super) fn focus_ring(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let color = cx.theme().ring;
    element.focusable().tab_stop(true).focus_visible(move |style| {
        style.shadow(vec![gpui::BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        }])
    })
}

/// One choice in a segmented control. The caller adds its label and click action.
pub(super) fn segment(id: &'static str, active: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    focus_ring(kit::row().id(id), cx)
        .flex_1()
        .min_w_0()
        .justify_center()
        .gap(px(6.))
        .h(px(30.))
        .px(px(10.))
        .rounded(px(6.))
        .text_size(px(13.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(active, |tab| {
            tab.bg(theme.background).border_1().border_color(theme.border)
        })
}

pub(super) fn segments(cx: &App) -> Div {
    let theme = cx.theme();
    kit::row()
        .gap(px(4.))
        .p(px(3.))
        .rounded(px(8.))
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border)
        .flex_shrink_0()
}

/// Core validation messages can be long, so the text scrolls instead of pushing the editor away.
pub(super) fn error_banner(message: &str, retry: Option<Button>, cx: &App) -> Div {
    let theme = cx.theme();
    kit::row()
        .items_start()
        .flex_shrink_0()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(theme.danger.opacity(0.10))
        .border_1()
        .border_color(theme.danger.opacity(0.3))
        .child(kit::material("ErrorOutlineRounded", 18., theme.danger))
        .child(
            div()
                .id("profile-error-text")
                .flex_1()
                .min_w_0()
                .max_h(px(96.))
                .overflow_y_scroll()
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(theme.danger)
                .child(message.to_owned()),
        )
        .children(retry)
}

pub(super) fn unsaved_badge(cx: &App) -> Div {
    let color = cx.theme().warning;
    kit::row()
        .gap(px(5.))
        .flex_shrink_0()
        .px(px(7.))
        .h(px(22.))
        .rounded_full()
        .bg(color.opacity(0.14))
        .child(div().size(px(6.)).rounded_full().bg(color))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(tr("shared.labels.unsaved", "Unsaved")),
        )
}

fn label_button(id: impl Into<ElementId>, label: String, font_size: f32) -> Button {
    Button::new(id)
        .accessibility_label(label.clone())
        .min_w(px(64.))
        .h(px(34.))
        .px(px(14.))
        .rounded(px(8.))
        .shadow_none()
        .cursor_pointer()
        .child(
            div()
                .text_size(px(font_size))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
}

pub(super) fn small_button(id: impl Into<ElementId>, label: String) -> Button {
    label_button(id, label, 13.)
        .primary()
        .h(px(32.))
        .px(px(12.))
        .rounded(px(8.))
}

pub(super) fn primary_button(id: impl Into<ElementId>, label: String) -> Button {
    label_button(id, label, 13.5).primary()
}

pub(super) fn danger_button(id: impl Into<ElementId>, label: String) -> Button {
    label_button(id, label, 13.5).danger()
}

pub(super) fn outline_button(id: impl Into<ElementId>, label: String, cx: &App) -> Button {
    label_button(id, label, 13.5)
        .outline()
        .text_color(cx.theme().foreground)
        .border_color(cx.theme().border)
}

pub(super) fn surface(cx: &App) -> Div {
    kit::column()
        .gap_0()
        .max_w_full()
        .max_h_full()
        .rounded(px(12.))
        .border_1()
        .border_color(cx.theme().border)
        .shadow_2xl()
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
        .text_size(px(14.))
        .overflow_hidden()
}

pub(super) fn header(text: String, can_close: bool, cx: &Context<ProfilesPage>) -> Div {
    header_with_extra(text, div(), can_close, cx)
}

pub(super) fn header_with_extra(
    text: String,
    extra: impl IntoElement,
    can_close: bool,
    cx: &Context<ProfilesPage>,
) -> Div {
    let theme = cx.theme();
    kit::row()
        .min_h(px(52.))
        .flex_shrink_0()
        .px(px(18.))
        .py(px(8.))
        .gap(px(10.))
        .border_b_1()
        .border_color(theme.border)
        .child(
            kit::row()
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(16.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(text),
                )
                .child(extra),
        )
        .child(
            compact_icon_button(
                "profile-dialog-close",
                "CloseRounded",
                tr("shared.actions.close", "Close"),
                theme.muted_foreground,
            )
            .disabled(!can_close)
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
        )
}

pub(super) fn actions(cx: &App) -> Div {
    // Long translations wrap here instead of leaving the window.
    kit::row()
        .flex_shrink_0()
        .flex_wrap()
        .justify_end()
        .gap(px(8.))
        .px(px(16.))
        .py(px(10.))
        .min_h(px(54.))
        .border_t_1()
        .border_color(cx.theme().border)
}

pub(super) fn confirm_discard(cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    kit::row()
        .flex_shrink_0()
        .mx(px(16.))
        .mt(px(10.))
        .px(px(12.))
        .py(px(8.))
        .gap(px(10.))
        .rounded(px(8.))
        .bg(theme.warning.opacity(0.12))
        .border_1()
        .border_color(theme.warning.opacity(0.35))
        .text_size(px(13.))
        .child(kit::material("WarningAmberRounded", 18., theme.warning))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(tr("shared.messages.discardChanges", "Discard unsaved changes?")),
        )
        .child(
            outline_button("profile-continue", tr("shared.actions.cancel", "Cancel"), cx)
                .h(px(28.))
                .px(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_discard_active(cx))),
        )
        .child(
            danger_button("profile-discard", tr("shared.actions.discard", "Discard"))
                .h(px(28.))
                .px(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.force_discard_active(cx))),
        )
}

pub(super) fn editor_surface(cx: &App) -> Div {
    surface(cx).w_full().max_w(px(1440.)).h_full()
}

impl ProfilesPage {
    pub(super) fn cancel_discard_active(&mut self, cx: &mut Context<Self>) {
        if let Some(ProfilesModal::Form(form)) = self.modal.as_mut() {
            form.confirm_discard = false;
            cx.notify();
            return;
        }
        match &mut self.active_view {
            ActiveView::CodeEditor(ed) => ed.confirm_discard = false,
            ActiveView::SequenceEditor(seq) => seq.confirm_discard = false,
            ActiveView::List => {}
        }
        cx.notify();
    }

    pub(super) fn force_discard_active(&mut self, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(ProfilesModal::Form(_))) {
            self.close_modal(cx);
            return;
        }
        self.force_close_editor(cx);
    }

    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) {
        match &mut self.modal {
            Some(ProfilesModal::Form(form)) => {
                if form.saving || form.picking_file {
                    return;
                }
                if form.confirm_discard {
                    form.confirm_discard = false;
                    cx.notify();
                    return;
                }
                if form.is_dirty(cx) {
                    form.confirm_discard = true;
                    cx.notify();
                    return;
                }
                self.close_modal(cx);
            }
            Some(ProfilesModal::ConfirmDelete(confirm)) if confirm.deleting => {}
            Some(_) => self.close_modal(cx),
            None => match &mut self.active_view {
                ActiveView::CodeEditor(ed) => {
                    if ed.saving {
                        return;
                    }
                    if ed.confirm_discard {
                        ed.confirm_discard = false;
                        cx.notify();
                        return;
                    }
                    self.request_close_code_editor(cx);
                }
                ActiveView::SequenceEditor(seq) => {
                    if seq.saving {
                        return;
                    }
                    if seq.confirm_discard {
                        seq.confirm_discard = false;
                        cx.notify();
                        return;
                    }
                    self.request_close_sequence_editor(cx);
                }
                ActiveView::List => {}
            },
        }
    }

    fn save_active_dialog(&mut self, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(ProfilesModal::Form(_))) {
            self.submit_profile_form(cx);
            return;
        }
        match &self.active_view {
            ActiveView::CodeEditor(_) => self.save_code_editor(cx),
            ActiveView::SequenceEditor(_) => self.save_sequence_editor(cx),
            ActiveView::List => {}
        }
    }

    pub(super) fn render_dialog(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let content = match &self.modal {
            Some(ProfilesModal::Form(form)) => render_form_modal(form, self, window, cx).into_any_element(),
            Some(ProfilesModal::ConfirmDelete(confirm)) => render_delete_confirm_modal(confirm, cx).into_any_element(),
            Some(ProfilesModal::Logs(logs)) => {
                let entries = self.chain_logs.get(&logs.log_key).map_or(&[][..], Vec::as_slice);
                render_log_viewer_modal(logs, entries, cx).into_any_element()
            }
            Some(ProfilesModal::QrCode(qr)) => render_qr(qr, window, cx).into_any_element(),
            None => match &self.active_view {
                ActiveView::List => div().into_any_element(),
                ActiveView::CodeEditor(ed) => render_code_editor(ed, window, cx).into_any_element(),
                ActiveView::SequenceEditor(seq) => render_sequence_editor(seq, window, cx).into_any_element(),
            },
        };
        let viewport = window.viewport_size();
        let compact = viewport.width < px(640.) || viewport.height < px(600.);
        let padding = if compact { px(12.) } else { px(28.) };
        // The trap keeps Tab inside the dialog and names the element for its click handler.
        let backdrop = div()
            .w(viewport.width)
            .h(viewport.height)
            .p(padding)
            // On a compact Windows frame the caption controls sit above the form's close button.
            .when(
                cfg!(windows) && viewport.width < px(700.) && matches!(self.modal, Some(ProfilesModal::Form(_))),
                |backdrop| backdrop.pt(px(56.)),
            )
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().overlay)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    this.dismiss_dialog(cx);
                } else if key.modifiers.secondary(cx)
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                    && key.key.eq_ignore_ascii_case("s")
                {
                    cx.stop_propagation();
                    this.save_active_dialog(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("profile-dialog")
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .when(self.modal.is_none(), |dialog| dialog.size_full().max_w(px(1440.)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(content),
            )
            .focus_trap("profile-dialog-backdrop", &self.dialog_focus)
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                // The backdrop holds focus while no control does. Enter must not close the dialog then.
                if !matches!(event, ClickEvent::Keyboard(_)) {
                    this.dismiss_dialog(cx);
                }
            }));
        // The source dialogs cover the navigation and title bar as well as the page.
        deferred(
            anchored()
                .position(point(px(0.), px(0.)))
                .snap_to_window()
                .child(backdrop),
        )
    }

    pub(super) fn share_qr(&mut self, url: &str, name: &str, cx: &mut Context<Self>) {
        let separator = if url.contains('?') { '&' } else { '?' };
        let encoded_name: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
        let value = format!("{url}{separator}name={}", encoded_name.replace('+', "%20"));
        match QrCode::with_error_correction_level(&value, qrcode::EcLevel::M) {
            Ok(code) => {
                self.modal = Some(ProfilesModal::QrCode(QrCodeModal {
                    code: Rc::new(code),
                    name: name.to_owned(),
                    url: value,
                }));
                cx.notify();
            }
            Err(error) => kit::error(error),
        }
    }
}

fn render_qr(qr_modal: &QrCodeModal, window: &Window, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    // Keep high-contrast dark modules on a light quiet zone using theme palette tokens.
    let (quiet_zone, module_color) = if theme.is_dark() {
        (theme.foreground, theme.background)
    } else {
        (theme.background, theme.foreground)
    };
    let compact = window.viewport_size().height < px(560.);
    let qr_size = if compact { 196. } else { 232. };
    let code = Rc::clone(&qr_modal.code);
    let qr = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = code.width();
            let step = bounds.size.width / width as f32;
            for y in 0..width {
                let mut x = 0;
                while x < width {
                    if code[(x, y)] == Color::Light {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < width && code[(x, y)] == Color::Dark {
                        x += 1;
                    }
                    let origin = bounds.origin + point((step * start as f32).round(), (step * y as f32).round());
                    let end = bounds.origin + point((step * x as f32).round(), (step * (y + 1) as f32).round());
                    window.paint_quad(fill(
                        Bounds::new(origin, size(end.x - origin.x, end.y - origin.y)),
                        module_color,
                    ));
                }
            }
        },
    )
    .size(px(qr_size));

    let copy_url = qr_modal.url.clone();
    surface(cx)
        .w(px(340.))
        .child(header(
            tr("profiles.modals.qrViewer.title", "Subscription QR Code"),
            true,
            cx,
        ))
        .child(
            kit::column()
                .items_center()
                .gap(px(12.))
                .px(px(20.))
                .py(px(16.))
                .when(!qr_modal.name.is_empty(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(qr_modal.name.clone()),
                    )
                })
                .child(
                    div()
                        .p(px(14.))
                        .bg(quiet_zone)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(10.))
                        .child(qr),
                ),
        )
        .child(
            actions(cx)
                .child(
                    outline_button("qr-copy-url", tr("shared.actions.copy", "Copy"), cx).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                        kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
                    }),
                )
                .child(
                    primary_button("qr-close", tr("shared.actions.close", "Close"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
                ),
        )
}
