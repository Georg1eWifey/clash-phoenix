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

/// Holds a scrolling element and its scrollbar. The bar must stay outside that element, or it
/// scrolls away with the content.
#[track_caller]
pub(crate) fn scroll_frame(area: impl gpui::IntoElement, handle: &gpui::ScrollHandle) -> Div {
    use gpui_component::scroll::ScrollableElement as _;
    div().relative().child(area).vertical_scrollbar(handle)
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(name(text))
}

pub(crate) fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().muted_foreground)
        .child(name(text))
}

/// Text that may contain country flags, such as a node or group name.
#[derive(gpui::IntoElement)]
pub(crate) struct Name(SharedString);

pub(crate) fn name(text: impl Into<SharedString>) -> Name {
    Name(text.into())
}

impl gpui::RenderOnce for Name {
    #[cfg(windows)]
    fn render(self, window: &mut gpui::Window, _: &mut App) -> impl gpui::IntoElement {
        use gpui::IntoElement as _;
        let flags = flags(&self.0);
        if flags.is_empty() {
            return self.0.into_any_element();
        }
        let style = window.text_style();
        let mut runs = Vec::with_capacity(flags.len() * 2 + 1);
        let mut end = 0;
        for flag in flags {
            if flag.start > end {
                runs.push(style.to_run(flag.start - end));
            }
            let mut run = style.to_run(flag.len());
            run.font.family = super::style::FLAG_FONT.into();
            run.font.weight = gpui::FontWeight::NORMAL;
            end = flag.end;
            runs.push(run);
        }
        if self.0.len() > end {
            runs.push(style.to_run(self.0.len() - end));
        }
        gpui::StyledText::new(self.0).with_runs(runs).into_any_element()
    }

    #[cfg(not(windows))]
    fn render(self, _: &mut gpui::Window, _: &mut App) -> impl gpui::IntoElement {
        self.0
    }
}

/// Byte ranges of country flags, which are pairs of regional indicators.
#[cfg(any(windows, test))]
fn flags(text: &str) -> Vec<std::ops::Range<usize>> {
    const REGION: std::ops::RangeInclusive<char> = '\u{1F1E6}'..='\u{1F1FF}';
    let mut found = Vec::new();
    // Every indicator starts with this byte, which most names do not contain.
    if !text.as_bytes().contains(&0xF0) {
        return found;
    }
    let mut chars = text.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        if REGION.contains(&first)
            && let Some((second, letter)) = chars.next_if(|(_, next)| REGION.contains(next))
        {
            found.push(start..second + letter.len_utf8());
        }
    }
    found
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
                .pr(px(if cfg!(windows) { super::caption::WIDTH + 6. } else { 20. }))
                .border_b_1()
                .border_color(cx.theme().foreground.opacity(0.06))
                .child(
                    super::caption::drag(row())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .pl(px(20.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(20.))
                                .line_height(px(30.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(title),
                        ),
                )
                .child(actions),
        )
        .children(super::problem::strip(cx))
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
        .child(super::motion::icon(
            format!("material/{name}.svg"),
            24.,
            34.,
            17.,
            cx.theme().foreground,
        ))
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
    _: &App,
    action: impl Fn(&bool, &mut gpui::Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    use gpui::{InteractiveElement as _, StatefulInteractiveElement as _, prelude::FluentBuilder as _};
    row()
        .id(id)
        .relative()
        .flex_shrink_0()
        .w(px(42.))
        .h(px(26.))
        .rounded_full()
        .when(enabled, |d| {
            d.focusable()
                .tab_stop(true)
                .cursor_pointer()
                .on_click(move |_, window, cx| action(&!checked, window, cx))
        })
        .child(super::motion::Knob { on: checked, enabled })
}

#[cfg(test)]
mod tests {
    use super::flags;

    #[test]
    fn flags_are_pairs_of_regional_letters() {
        let found = |text: &str| {
            flags(text)
                .into_iter()
                .map(|at| text[at].to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(found("🇹🇼 GCP Taiwan"), ["🇹🇼"]);
        assert_eq!(found("A 🇯🇵🇺🇸 → B"), ["🇯🇵", "🇺🇸"]);
        assert!(found("🚀 Proxy 🇹").is_empty());
        assert!(found("plain").is_empty());
    }
}
