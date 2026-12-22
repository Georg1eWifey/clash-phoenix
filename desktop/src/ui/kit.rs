use gpui::{App, Context, Div, ElementId, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_component::{ActiveTheme as _, Sizable as _, button::Button};

pub(crate) use super::locale::tr;

pub(crate) fn card(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(px(12.))
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().foreground.opacity(0.06))
}

pub(crate) fn row() -> Div {
    div().flex().items_center().gap_2()
}

pub(crate) fn column() -> Div {
    div().flex().flex_col().gap_3()
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

pub(crate) fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().label(label)
}

pub(crate) fn notice(text: impl Into<String>) {
    crate::desktop::notice(text.into(), false);
}

pub(crate) fn error(text: impl std::fmt::Display) {
    crate::desktop::notice(text.to_string(), true);
}

/// Run blocking or network work on Tokio and deliver the result only to the original entity.
pub(crate) fn run<V: 'static, T: Send + 'static>(
    cx: &Context<V>,
    work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
    done: impl FnOnce(&mut V, anyhow::Result<T>, &mut Context<V>) + 'static,
) {
    let task = tokio::spawn(work);
    cx.spawn(async move |this, cx| {
        let result = task.await.unwrap_or_else(|e| Err(e.into()));
        let _ = this.update(cx, |view, cx| {
            done(view, result, cx);
            cx.notify();
        });
    })
    .detach();
}

/// Standard native page frame. Content occupies the entire area below the header.
pub(crate) fn page(
    title: impl gpui::IntoElement,
    actions: impl gpui::IntoElement,
    body: impl gpui::IntoElement,
    cx: &App,
) -> Div {
    column()
        .gap_0()
        .size_full()
        .min_w_0()
        .bg(super::style::paper(cx))
        .child(
            row()
                .gap_2()
                .w_full()
                .h(px(58.))
                .flex_shrink_0()
                .px(px(20.))
                .border_b_1()
                .border_color(cx.theme().foreground.opacity(0.06))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(20.))
                        .line_height(px(30.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .child(actions),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_hidden()
                .bg(super::style::canvas_color(cx))
                .child(body),
        )
}

pub(crate) fn material(name: &str, size: f32, color: gpui::Hsla) -> gpui::Svg {
    gpui::svg()
        .path(format!("material/{name}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

pub(crate) fn icon_button(id: impl Into<ElementId>, name: &str, label: impl Into<SharedString>, cx: &App) -> Button {
    use gpui_component::button::ButtonVariants as _;
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .h(px(34.))
        .w(px(34.))
        .p_0()
        .rounded_full()
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(material(name, 24., cx.theme().foreground))
}

pub(crate) fn empty(cx: &App) -> Div {
    let color = cx.theme().muted_foreground.alpha(0.75);
    column()
        .gap_0()
        .size_full()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(material("InboxRounded", 64., color))
        .child(
            div()
                .text_size(px(20.))
                .line_height(px(30.))
                .child(tr("shared.statuses.empty", "Empty")),
        )
}

pub(crate) fn toggle(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    cx: &App,
    action: impl Fn(&bool, &mut gpui::Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    use gpui::{InteractiveElement as _, StatefulInteractiveElement as _, prelude::FluentBuilder as _};
    let tint = if checked { cx.theme().primary } else { cx.theme().switch };
    row()
        .id(id)
        .flex_shrink_0()
        .w(px(42.))
        .h(px(26.))
        .rounded_full()
        .p(px(2.))
        .bg(tint)
        .when(checked, |d| d.justify_end())
        .when_else(
            enabled,
            |d| {
                d.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| action(&!checked, window, cx))
            },
            |d| d.opacity(0.5),
        )
        .child(div().size(px(22.)).rounded_full().bg(cx.theme().switch_thumb))
}
