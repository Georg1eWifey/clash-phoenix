use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants},
};

use crate::ui::{kit, preferences::interaction::mark};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Neutral,
    Primary,
    Success,
    Warning,
    Danger,
}

impl Tone {
    fn colors(self, cx: &App) -> (Hsla, Hsla, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Neutral => (theme.muted, theme.border, theme.muted_foreground),
            Self::Primary => (theme.primary.alpha(0.12), theme.primary.alpha(0.35), theme.primary),
            Self::Success => (theme.success.alpha(0.12), theme.success.alpha(0.35), theme.success),
            Self::Warning => (theme.warning.alpha(0.14), theme.warning.alpha(0.4), theme.warning),
            Self::Danger => (theme.danger.alpha(0.12), theme.danger.alpha(0.38), theme.danger),
        }
    }
}

pub(super) fn status_pill(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let (bg, border, fg) = tone.colors(cx);
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(999.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .child(text.into())
}

pub(super) fn banner(
    tone: Tone,
    title: Option<SharedString>,
    message: impl Into<SharedString>,
    actions: Option<AnyElement>,
    cx: &App,
) -> Div {
    let (bg, border, fg) = tone.colors(cx);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(10.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .when_some(title, |this, title| {
            this.child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(title),
            )
        })
        .child(
            div()
                .text_size(px(12.))
                .text_color(cx.theme().foreground)
                .child(message.into()),
        )
        .when_some(actions, |this, actions| {
            this.child(kit::row().flex_wrap().child(actions))
        })
}

pub(super) fn card_title(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    right: Option<AnyElement>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_3()
        .gap_y_2()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w(px(160.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground)
                        .child(title.into()),
                )
                .when_some(subtitle, |this, text| this.child(kit::muted(text, cx))),
        )
        .when_some(right, |this, right| {
            this.child(kit::row().flex_shrink_0().max_w_full().ml_auto().child(right))
        })
}

/// A label with its control on the right, or below it once the label would be squeezed.
pub(super) fn setting_row(
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label = label.into();
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_3()
        .gap_y_1()
        .py(px(2.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w(px(140.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(cx.theme().foreground)
                        .child(label.clone()),
                )
                .when_some(description, |this, desc| this.child(kit::muted(desc, cx))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .max_w_full()
                .ml_auto()
                .child(control),
        );
    mark(row, &label, cx)
}

pub(super) fn field_block(
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label = label.into();
    let block = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w_full()
        .child(
            div()
                .text_size(px(13.))
                .text_color(cx.theme().foreground)
                .child(label.clone()),
        )
        .when_some(description, |this, desc| this.child(kit::muted(desc, cx)))
        .child(control);
    mark(block, &label, cx)
}

pub(super) fn divider(cx: &App) -> Div {
    div().w_full().h(px(1.)).bg(cx.theme().border.alpha(0.65))
}

pub(super) fn chip_wrap(items: &[String], cx: &App) -> Div {
    div().flex().flex_wrap().gap_1().children(items.iter().map(|item| {
        div()
            .px_2()
            .py(px(2.))
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .text_size(px(11.))
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(cx.theme().foreground)
            .child(item.clone())
    }))
}

pub(super) fn mono_badge(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_2()
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .text_size(px(12.))
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(cx.theme().foreground)
        .child(text.into())
}

pub(super) fn segmented_frame(cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .p(px(2.))
        .rounded(px(8.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted.alpha(0.5))
}

pub(super) fn segmented_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
) -> Button {
    Button::new(id)
        .xsmall()
        .label(label)
        .disabled(disabled)
        .selected(active)
        .when(active, ButtonVariants::primary)
        .when(!active, ButtonVariants::ghost)
}

pub(super) fn ghost_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().ghost().label(label)
}

pub(super) fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().primary().label(label)
}
