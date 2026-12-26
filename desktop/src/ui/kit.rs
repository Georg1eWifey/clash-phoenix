use super::{locale::t, style};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, FocusTrapElement as _, IconName, IconNamed as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use std::{cell::Cell, rc::Rc};

pub(crate) fn card(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(px(style::RADIUS_LG))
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
        .text_size(px(style::TEXT_LG))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(name(text))
}

pub(crate) fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(style::TEXT_SM))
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

/// GPUI advances the rotation in the painted scene and uses its first pose for reduced motion.
pub(super) fn spinner(color: gpui::Hsla) -> gpui::Svg {
    let turn =
        gpui::TimedTransformation::rotation(std::time::Duration::from_millis(800), gpui::Transformation::default());
    gpui::svg()
        .path(IconName::Loader.path())
        .size_4()
        .flex_shrink_0()
        .text_color(color)
        .with_timed_transformation(turn.with_easing(gpui::Easing::EaseInOut))
}

#[derive(gpui::IntoElement)]
struct ButtonIndicator;

impl gpui::RenderOnce for ButtonIndicator {
    fn render(self, window: &mut gpui::Window, _: &mut App) -> impl gpui::IntoElement {
        // Use the actual button foreground, including custom variants and disabled styles.
        let style = window.text_style();
        spinner(style.color).size(style.font_size.to_pixels(window.rem_size()))
    }
}

pub(super) fn loading_button(button: Button) -> Button {
    button.disabled(true).child(ButtonIndicator)
}

// Actions that stay visually enabled while waiting keep the button's usual palette.
pub(super) fn loading_primary_button(button: Button, cx: &App) -> Button {
    let theme = cx.theme();
    loading_button(button)
        .bg(theme.button_primary)
        .border_color(theme.primary)
        .text_color(theme.button_primary_foreground)
        .opacity(0.8)
}

pub(super) fn loading_ghost_button(button: Button, cx: &App) -> Button {
    loading_button(button)
        .text_color(cx.theme().secondary_foreground)
        .opacity(0.8)
}

pub(super) fn loading_icon_button(id: impl Into<ElementId>, label: impl Into<SharedString>, size: f32) -> Button {
    let label = label.into();
    loading_button(
        Button::new(id)
            .small()
            .ghost()
            .size(px(size))
            .p_0()
            .rounded(px(style::RADIUS_PILL))
            .accessibility_label(label.clone())
            .tooltip(label),
    )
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

/// One slot per independent operation. A weak ticket cannot publish into a replaced slot.
#[derive(Default)]
pub(super) struct AsyncJob {
    state: Rc<JobState>,
}

#[derive(Default)]
struct JobState {
    generation: Cell<u64>,
    busy: Cell<bool>,
}

impl AsyncJob {
    pub(super) fn busy(&self) -> bool {
        self.state.busy.get()
    }

    /// Invalidate delivery without interrupting an in-progress backend mutation.
    pub(super) fn cancel(&self) {
        self.state.busy.set(false);
    }

    fn begin(&self) -> impl FnOnce() -> bool + use<> {
        let generation = self.state.generation.get() + 1;
        self.state.generation.set(generation);
        self.state.busy.set(true);
        let weak = Rc::downgrade(&self.state);
        move || {
            weak.upgrade()
                .is_some_and(|state| state.generation.get() == generation && state.busy.replace(false))
        }
    }

    /// Deliver the current result once, including errors, for inline handling or rollback.
    pub(super) fn start<V: 'static, T: Send + 'static>(
        &self,
        cx: &mut Context<V>,
        work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut V, anyhow::Result<T>, &mut Context<V>) + 'static,
    ) {
        let accept = self.begin();
        cx.notify();
        run(cx, work, move |view, result, cx| {
            if accept() {
                done(view, result, cx);
            }
        });
    }

    /// Use the standard notice when no page-specific error handling is needed.
    pub(super) fn run<V: 'static, T: Send + 'static>(
        &self,
        cx: &mut Context<V>,
        work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
    ) {
        self.start(cx, work, move |view, result, cx| match result {
            Ok(value) => done(view, value, cx),
            Err(err) => error(err),
        });
    }
}

/// Standard native page frame. Content occupies the entire area below the header.
pub(crate) fn page(
    title: impl gpui::IntoElement,
    actions: impl gpui::IntoElement,
    body: impl gpui::IntoElement,
    cx: &App,
) -> Div {
    page_with_header(page_header(title, actions, cx), body, cx)
}

pub(super) const HEADER_HEIGHT: f32 = 58.;

pub(super) fn page_header(title: impl gpui::IntoElement, actions: impl gpui::IntoElement, cx: &App) -> Div {
    row()
        .gap_2()
        .w_full()
        .h(px(HEADER_HEIGHT))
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
                        .text_size(px(style::TEXT_TITLE))
                        .line_height(px(30.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                ),
        )
        .child(actions)
}

pub(super) fn page_with_header(header: impl gpui::IntoElement, body: impl gpui::IntoElement, cx: &App) -> Div {
    column()
        .gap_0()
        .size_full()
        .min_w_0()
        .bg(super::style::paper(cx))
        .child(header)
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

pub(super) enum ButtonIcon<'a> {
    Material(&'a str),
    Regular(&'a str, Hsla),
    Compact(&'a str, Hsla),
    Named(IconName),
}

impl<'a> From<&'a str> for ButtonIcon<'a> {
    fn from(name: &'a str) -> Self {
        Self::Material(name)
    }
}

impl From<IconName> for ButtonIcon<'_> {
    fn from(icon: IconName) -> Self {
        Self::Named(icon)
    }
}

pub(super) fn icon_button<'a>(
    id: impl Into<ElementId>,
    icon: impl Into<ButtonIcon<'a>>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let material_path = |name: &str| SharedString::from(format!("material/{name}.svg"));
    let (path, size, target, radius, color) = match icon.into() {
        ButtonIcon::Material(name) => (material_path(name), 24., 34., 17., cx.theme().foreground),
        ButtonIcon::Regular(name, color) => (material_path(name), 20., 32., style::RADIUS_MD, color),
        ButtonIcon::Compact(name, color) => (material_path(name), 17., 26., style::RADIUS_SM, color),
        ButtonIcon::Named(icon) => (icon.path(), 16., 26., style::RADIUS_SM, cx.theme().foreground),
    };
    let label = label.into();
    Button::new(id)
        .ghost()
        .small()
        .when(target == 26., |button| button.xsmall())
        .size(px(target))
        .p_0()
        .rounded(px(radius))
        .accessibility_label(label.clone())
        .tooltip(label)
        .child(super::motion::icon(path, size, target, radius, color))
}

/// Build the trailing control with the same disabled state as its label.
pub(super) fn setting_row<E: IntoElement>(
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    disabled: bool,
    control: impl FnOnce(bool) -> E,
    cx: &App,
) -> Div {
    let title = title.into();
    let labels = column()
        .gap(px(2.))
        .flex_1()
        .min_w(px(140.))
        .when(disabled, |d| d.opacity(0.5))
        .child(div().text_size(px(style::TEXT_MD)).child(title.clone()))
        .when_some(description, |d, text| d.child(muted(text, cx)));
    let line = row()
        .flex_wrap()
        .justify_between()
        .gap_x_3()
        .gap_y_1()
        .py_2()
        .child(labels)
        .child(row().flex_shrink_0().max_w_full().ml_auto().child(control(disabled)));
    super::preferences::interaction::mark(line, &title, cx)
}

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Neutral,
    Primary,
    Warning,
    Error,
    Success,
}

pub(super) fn banner(
    tone: Tone,
    title: Option<SharedString>,
    message: impl Into<SharedString>,
    actions: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let color = match tone {
        Tone::Neutral => theme.muted_foreground,
        Tone::Primary => theme.primary,
        Tone::Warning => theme.warning,
        Tone::Error => theme.danger,
        Tone::Success => theme.success,
    };
    column()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(color.opacity(0.35))
        .bg(color.opacity(0.08))
        .when_some(title, |d, title| {
            d.child(
                div()
                    .text_size(px(style::TEXT_MD))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(title),
            )
        })
        .child(
            div()
                .text_size(px(style::TEXT_SM))
                .text_color(theme.foreground)
                .child(message.into()),
        )
        .when_some(actions, |d, actions| d.child(row().flex_wrap().child(actions)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModalAction {
    Cancel,
    Confirm,
}

pub(super) struct Modal<'a> {
    pub(super) id: &'static str,
    pub(super) focus: &'a FocusHandle,
    pub(super) title: SharedString,
    pub(super) width: f32,
    pub(super) busy: bool,
}

fn modal_key(key: &str, focused: bool, enter: bool) -> Option<ModalAction> {
    match key {
        "escape" => Some(ModalAction::Cancel),
        "enter" if focused && enter => Some(ModalAction::Confirm),
        _ => None,
    }
}

/// Keep a stable focus handle on the owner. Enter belongs to focused controls first.
pub(super) fn modal_frame(
    modal: Modal<'_>,
    body: impl IntoElement,
    footer: impl IntoElement,
    enter: bool,
    action: impl Fn(&ModalAction, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Modal {
        id,
        focus,
        title,
        width,
        busy,
    } = modal;
    if !focus.is_rendered(window) {
        focus.focus(window, cx);
    }
    let viewport = window.viewport_size();
    let theme = cx.theme();
    let action = Rc::new(action);
    let keys = Rc::clone(&action);
    let handle = focus.clone();
    let surface = column()
        .id("modal-surface")
        .w(px(width))
        .max_w_full()
        .max_h_full()
        .p_5()
        .rounded(px(style::RADIUS_LG))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(heading(title).flex_shrink_0())
        .child(div().id("modal-body").min_h_0().overflow_y_scroll().child(body))
        .child(row().flex_shrink_0().flex_wrap().justify_end().child(footer));
    let backdrop = div()
        .w(viewport.width)
        .h(viewport.height)
        .p_4()
        .pt(px(super::caption::CLEARANCE.max(16.)))
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.overlay)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_key_down(move |event, window, cx| {
            if !event.keystroke.modifiers.modified()
                && let Some(command) = modal_key(&event.keystroke.key, handle.is_focused(window), enter)
            {
                cx.stop_propagation();
                if !busy && !event.is_held {
                    keys(&command, window, cx);
                }
            }
        })
        .child(surface)
        .focus_trap(id, focus)
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            if !busy && !matches!(event, ClickEvent::Keyboard(_)) {
                action(&ModalAction::Cancel, window, cx);
            }
        });
    gpui::deferred(
        gpui::anchored()
            .position(gpui::point(px(0.), px(0.)))
            .snap_to_window()
            .child(backdrop),
    )
    .into_any_element()
}

pub(super) fn confirm_dialog(
    modal: Modal<'_>,
    body: impl IntoElement,
    confirm_label: impl Into<SharedString>,
    danger: bool,
    action: impl Fn(&ModalAction, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let action = Rc::new(action);
    let cancel = Rc::clone(&action);
    let confirm = Rc::clone(&action);
    let footer = row()
        .flex_wrap()
        .justify_end()
        .child(
            button("modal-cancel", t!("shared.actions.cancel"))
                .ghost()
                .disabled(modal.busy)
                .on_click(move |_, window, cx| cancel(&ModalAction::Cancel, window, cx)),
        )
        .child(
            button("modal-confirm", confirm_label)
                .when(danger, |b| b.danger())
                .when(!danger, |b| b.primary())
                .when(modal.busy, loading_button)
                .on_click(move |_, window, cx| confirm(&ModalAction::Confirm, window, cx)),
        );
    modal_frame(
        modal,
        body,
        footer,
        true,
        move |command, window, cx| action(command, window, cx),
        window,
        cx,
    )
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
                .text_size(px(style::TEXT_TITLE))
                .line_height(px(30.))
                .child(t!("shared.statuses.empty")),
        )
}

pub(crate) fn toggle(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    _: &App,
    action: impl Fn(&bool, &mut gpui::Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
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
    fn enter_leaves_focused_controls_in_charge() {
        use super::{ModalAction, modal_key};
        assert_eq!(modal_key("escape", false, false), Some(ModalAction::Cancel));
        assert_eq!(modal_key("enter", true, true), Some(ModalAction::Confirm));
        assert_eq!(modal_key("enter", false, true), None);
        assert_eq!(modal_key("enter", true, false), None);
    }

    #[test]
    fn only_the_current_job_can_clear_busy_and_deliver() {
        let job = super::AsyncJob::default();
        let first = job.begin();
        let second = job.begin();
        assert!(!first());
        assert!(job.busy());
        assert!(second());
        assert!(!job.busy());
        let cancelled = job.begin();
        job.cancel();
        assert!(!cancelled());
        let replaced = job.begin();
        drop(job);
        assert!(!replaced());
    }

    #[test]
    fn spinner_is_a_scene_svg_without_a_parent_context() {
        use gpui::Styled as _;
        // A raw Svg can carry a timed transformation, but has no view callback to poll.
        let build: fn(gpui::Hsla) -> gpui::Svg = super::spinner;
        let mut icon = build(gpui::red());
        assert_eq!(icon.style().text.color, Some(gpui::red()));
        assert_eq!(icon.style().size.width, Some(gpui::rems(1.).into()));
    }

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
