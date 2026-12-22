use gpui::{
    AnyElement, App, Div, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::ActiveTheme as _;

use super::interaction::{focus_ring, mark};
use crate::ui::kit;

/// A titled card grouping related rows.
pub(super) fn section(title: impl Into<SharedString>, subtitle: Option<String>, cx: &App) -> Div {
    kit::card(cx).gap_0().py_3().child(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pb_2()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.into()),
            )
            .when_some(subtitle, |el, text| el.child(kit::muted(text, cx))),
    )
}

/// One labelled setting with its control on the right, separated by a subtle rule.
/// The control moves below once the label would be squeezed.
pub(super) fn row(
    label: impl Into<SharedString>,
    description: Option<String>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let label = label.into();
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_4()
        .gap_y_1()
        .py_2()
        .min_h(px(40.))
        .border_t_1()
        .border_color(cx.theme().border.opacity(0.7))
        .child(label_block(label.clone(), description, cx).flex_1().min_w(px(140.)))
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

/// A setting whose control spans the full width below the label.
pub(super) fn stacked(
    label: impl Into<SharedString>,
    description: Option<String>,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    let label = label.into();
    let block = div()
        .flex()
        .flex_col()
        .gap_2()
        .py_2()
        .border_t_1()
        .border_color(cx.theme().border.opacity(0.7))
        .child(label_block(label.clone(), description, cx))
        .child(content);
    mark(block, &label, cx)
}

fn label_block(label: impl Into<SharedString>, description: Option<String>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .min_w_0()
        .child(div().child(label.into()))
        .when_some(description, |el, text| el.child(kit::muted(text, cx)))
}

/// Fixed-width wrapper so selects and inputs line up.
pub(super) fn control(width: f32, element: impl IntoElement) -> Div {
    div().w(px(width)).child(element)
}

pub(super) fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().danger)
        .child(text.into())
}

pub(super) fn error_banner(text: impl Into<SharedString>, cx: &App) -> Div {
    let danger = cx.theme().danger;
    div()
        .px_3()
        .py_2()
        .rounded(px(8.))
        .border_1()
        .border_color(danger.opacity(0.35))
        .bg(danger.opacity(0.08))
        .text_size(px(12.))
        .text_color(danger)
        .child(text.into())
}

/// A bordered list row used by editable lists (dashboards, tests, navigation order).
pub(super) fn list_item(children: Vec<AnyElement>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(cx.theme().border)
        .children(children)
}

pub(super) fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(12.))
        .child(text.into())
}

impl super::Preferences {
    pub(super) fn switch(&self, toggle: super::fields::Toggle, cx: &gpui::Context<Self>) -> gpui::Stateful<Div> {
        focus_ring(
            kit::toggle(
                toggle.key(),
                toggle.get(&self.draft),
                self.loaded && !self.is_pending(toggle.key()),
                cx,
                cx.listener(move |this, value: &bool, _, cx| this.set_toggle(toggle, *value, cx)),
            ),
            cx,
        )
    }

    pub(super) fn select(&self, choice: super::fields::Choice, width: f32) -> AnyElement {
        use gpui_component::Sizable as _;
        match self.select_state(choice) {
            Some(state) => control(
                width,
                gpui_component::select::Select::new(state)
                    .small()
                    .disabled(!self.loaded)
                    .menu_max_h(px(320.)),
            )
            .into_any_element(),
            None => div().into_any_element(),
        }
    }

    #[cfg(target_os = "macos")]
    /// Segmented buttons for short option lists.
    pub(super) fn segmented(&self, choice: super::fields::Choice, cx: &gpui::Context<Self>) -> Div {
        use gpui_component::{
            Disableable as _, Selectable as _, Sizable as _,
            button::{Button, ButtonGroup},
        };
        let current = choice.get(&self.draft);
        let mut group = ButtonGroup::new(choice.key()).small().outline();
        for option in choice.options() {
            let value = option.value.clone();
            group = group.child(
                Button::new(SharedString::from(format!("{}-{}", choice.key(), option.value)))
                    .label(option.label.clone())
                    .selected(current == option.value)
                    .disabled(!self.loaded)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_choice(choice, &value, cx))),
            );
        }
        div().child(group)
    }

    pub(super) fn text_input(
        &self,
        key: super::fields::InputKey,
        width: Option<f32>,
        suffix: Option<String>,
        cx: &App,
    ) -> Div {
        use gpui_component::Sizable as _;
        let input = gpui_component::input::Input::new(self.input(key))
            .small()
            .disabled(!self.loaded || key.is_theme() && self.theme_busy());
        let field = match width {
            Some(width) => control(width, input),
            None => div().flex_1().min_w_0().child(input),
        };
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .when(width.is_none(), |el| el.w_full().items_start())
            .child(
                kit::row()
                    .when(width.is_none(), |el| el.w_full())
                    .child(field)
                    .when_some(suffix, |el, suffix| el.child(kit::muted(suffix, cx))),
            )
            .when_some(self.input_errors.get(&key).cloned(), |el, err| {
                el.child(field_error(err, cx))
            })
    }
}
