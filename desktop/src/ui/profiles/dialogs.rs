use crate::ui::locale::t;
use crate::ui::style;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, Window, anchored, canvas,
    deferred, div, fill, point, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{ActiveTheme as _, Disableable as _, FocusTrapElement as _};
use qrcode::{Color, QrCode};

use super::editor::render_code_editor;
use super::enhancements::render_sequence_editor;
use super::form::render_form_modal;
use super::logs::{render_delete_confirm_modal, render_log_viewer_modal};
use super::{ActiveView, ProfilesModal, ProfilesPage};
use crate::ui::{caption, kit};

pub(super) struct QrCodeModal {
    pub(super) code: Rc<QrCode>,
    pub(super) name: String,
    pub(super) url: String,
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
        .rounded(px(style::RADIUS_SM))
        .text_size(px(style::TEXT_MD))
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
        .rounded(px(style::RADIUS_MD))
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border)
        .flex_shrink_0()
}

/// Core validation messages can be long, so the text scrolls instead of pushing the editor away.
pub(super) fn error_banner(message: &str, retry: Option<Button>, cx: &App) -> Div {
    div().flex_shrink_0().child(
        div()
            .id("profile-error-text")
            .max_h(px(96.))
            .flex_shrink_0()
            .overflow_y_scroll()
            .child(kit::banner(
                kit::Tone::Error,
                None,
                message.to_owned(),
                retry.map(IntoElement::into_any_element),
                cx,
            )),
    )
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
                .child(t!("shared.labels.unsaved")),
        )
}

fn label_button(id: impl Into<ElementId>, label: gpui::SharedString, font_size: f32) -> Button {
    Button::new(id)
        .accessibility_label(label.clone())
        .min_w(px(64.))
        .h(px(34.))
        .px(px(14.))
        .rounded(px(style::RADIUS_MD))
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

pub(super) fn small_button(id: impl Into<ElementId>, label: gpui::SharedString) -> Button {
    label_button(id, label, style::TEXT_MD)
        .primary()
        .h(px(32.))
        .px(px(12.))
        .rounded(px(style::RADIUS_MD))
}

pub(super) fn primary_button(id: impl Into<ElementId>, label: gpui::SharedString) -> Button {
    label_button(id, label, 13.5).primary()
}

pub(super) fn danger_button(id: impl Into<ElementId>, label: gpui::SharedString) -> Button {
    label_button(id, label, 13.5).danger()
}

pub(super) fn outline_button(id: impl Into<ElementId>, label: gpui::SharedString, cx: &App) -> Button {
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
        .rounded(px(style::RADIUS_LG))
        .border_1()
        .border_color(cx.theme().border)
        .shadow_2xl()
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
        .text_size(px(14.))
        .overflow_hidden()
}

pub(super) fn header_with_extra(
    text: gpui::SharedString,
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
            kit::icon_button(
                "profile-dialog-close",
                kit::ButtonIcon::Compact("CloseRounded", theme.muted_foreground),
                t!("shared.actions.close"),
                cx,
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
    let actions = kit::row()
        .child(
            outline_button("profile-continue", t!("shared.actions.cancel"), cx)
                .h(px(28.))
                .px(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
        )
        .child(
            danger_button("profile-discard", t!("shared.actions.discard"))
                .h(px(28.))
                .px(px(10.))
                .on_click(cx.listener(|this, _, _, cx| this.close_editor(cx))),
        );
    kit::banner(
        kit::Tone::Warning,
        None,
        t!("shared.messages.discardChanges"),
        Some(actions.into_any_element()),
        cx,
    )
    .flex_shrink_0()
    .mx(px(16.))
    .mt(px(10.))
}

pub(super) fn editor_surface(cx: &App) -> Div {
    surface(cx).w_full().max_w(px(1440.)).h_full()
}

impl ProfilesPage {
    pub(super) fn render_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let content = match &self.modal {
            Some(ProfilesModal::Form(form)) => render_form_modal(form, self, window, cx).into_any_element(),
            Some(ProfilesModal::ConfirmDelete(confirm)) => {
                return render_delete_confirm_modal(confirm, &self.dialog_focus, window, cx);
            }
            Some(ProfilesModal::Logs(logs)) => {
                let entries = self.chain_logs.get(&logs.log_key).map_or(&[][..], Vec::as_slice);
                return render_log_viewer_modal(logs, entries, &self.dialog_focus, window, cx);
            }
            Some(ProfilesModal::AdBlock(modal)) => return self.render_ad_block(modal, window, cx),
            Some(ProfilesModal::QrCode(qr)) => return render_qr(qr, &self.dialog_focus, window, cx),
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
            .pt(padding.max(px(caption::CLEARANCE)))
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
        .into_any_element()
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

fn render_qr(
    qr_modal: &QrCodeModal,
    focus: &gpui::FocusHandle,
    window: &mut Window,
    cx: &mut Context<ProfilesPage>,
) -> gpui::AnyElement {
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
    let body = kit::column()
        .items_center()
        .gap(px(12.))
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
        );
    let footer = kit::row()
        .child(
            outline_button("qr-copy-url", t!("shared.actions.copy"), cx).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                kit::notice(t!("shared.feedback.notifications.common.copySuccess").to_string());
            }),
        )
        .child(
            primary_button("qr-close", t!("shared.actions.close"))
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
        );
    kit::modal_frame(
        kit::Modal {
            id: "profile-qr",
            focus,
            title: t!("profiles.modals.qrViewer.title"),
            width: 340.,
            busy: false,
        },
        body,
        footer,
        false,
        cx.listener(|this, _, _, cx| this.close_modal(cx)),
        window,
        cx,
    )
}
