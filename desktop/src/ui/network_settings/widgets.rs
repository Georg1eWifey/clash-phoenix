use std::{fmt::Display, rc::Rc};

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, ElementId, FontWeight, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};

use super::NetworkSettings;
use crate::ui::{
    kit::{self, Tone},
    locale::t,
    preferences::interaction::mark,
    style::{RADIUS_MD, RADIUS_SM, TEXT_MD, TEXT_SM, TEXT_XS},
};

pub(super) fn status_pill(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match tone {
        Tone::Neutral => theme.muted_foreground,
        Tone::Primary => theme.primary,
        Tone::Warning => theme.warning,
        Tone::Error => theme.danger,
        Tone::Success => theme.success,
    };
    div()
        .px_2()
        .py(px(2.))
        .rounded_full()
        .border_1()
        .border_color(color.alpha(0.35))
        .bg(color.alpha(0.12))
        .text_size(px(TEXT_XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .whitespace_nowrap()
        .child(text.into())
}

/// Whether a feature is on.
pub(super) fn active_pill(active: bool, cx: &App) -> Div {
    if active {
        status_pill(t!("shared.statuses.enabled"), Tone::Success, cx)
    } else {
        status_pill(t!("shared.statuses.disabled"), Tone::Neutral, cx)
    }
}

pub(super) fn card_title(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    right: Option<AnyElement>,
    cx: &App,
) -> Div {
    kit::row()
        .flex_wrap()
        .justify_between()
        .gap_x_3()
        .child(
            kit::column()
                .gap(px(2.))
                .flex_1()
                .min_w(px(160.))
                .child(
                    div()
                        .text_size(px(TEXT_MD))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.into()),
                )
                .children(subtitle.map(|text| kit::muted(text, cx))),
        )
        .children(right.map(|right| kit::row().flex_shrink_0().max_w_full().ml_auto().child(right)))
}

/// A labelled control, spaced for a card that already separates its children.
pub(super) fn setting(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    kit::setting_row(label, hint, false, |_| control, cx).py(px(2.))
}

/// A label with a full-width control below it.
pub(super) fn field_block(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label = label.into();
    let block = kit::column()
        .gap_1()
        .w_full()
        .child(div().text_size(px(TEXT_MD)).child(label.clone()))
        .children(hint.map(|text| kit::muted(text, cx)))
        .child(control);
    mark(block, &label, cx)
}

pub(super) fn divider(cx: &App) -> Div {
    div().w_full().h(px(1.)).bg(cx.theme().border.alpha(0.65))
}

pub(super) fn mono_badge(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_2()
        .py(px(3.))
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .text_size(px(TEXT_SM))
        .font_family(cx.theme().mono_font_family.clone())
        .child(text.into())
}

pub(super) fn chip_wrap(items: Vec<String>, cx: &App) -> Div {
    kit::row()
        .flex_wrap()
        .gap_1()
        .children(items.into_iter().map(|item| mono_badge(item, cx)))
}

pub(super) fn reset_button(id: &'static str) -> Button {
    kit::button(id, t!("shared.actions.resetToDefault")).ghost()
}

pub(super) fn delete_button(id: impl Into<ElementId>) -> Button {
    kit::button(id, t!("shared.actions.delete")).ghost()
}

pub(super) fn copy_button(id: &'static str, text: String, notice: SharedString) -> Button {
    kit::button(id, t!("shared.actions.copy"))
        .ghost()
        .disabled(text.is_empty())
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            kit::notice(notice.clone());
        })
}

/// Buttons to pick one value with. Each option has its name and whether it is active and disabled.
pub(super) fn segments<V: 'static>(
    id: &(impl Display + ?Sized),
    options: impl IntoIterator<Item = (V, SharedString, bool, bool)>,
    pick: impl Fn(&mut NetworkSettings, &V, &mut Context<NetworkSettings>) + 'static,
    cx: &Context<NetworkSettings>,
) -> Div {
    let pick = Rc::new(pick);
    let buttons = options
        .into_iter()
        .enumerate()
        .map(|(index, (value, name, active, disabled))| {
            let pick = Rc::clone(&pick);
            Button::new(SharedString::from(format!("{id}-{index}")))
                .xsmall()
                .label(name)
                .disabled(disabled)
                .selected(active)
                .map(|button| if active { button.primary() } else { button.ghost() })
                .on_click(cx.listener(move |view, _, _, cx| {
                    pick(view, &value, cx);
                    cx.notify();
                }))
        });
    kit::row()
        .flex_wrap()
        .gap_1()
        .p(px(2.))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted.alpha(0.5))
        .children(buttons)
}
