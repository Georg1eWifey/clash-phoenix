use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Stateful, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, Sizable as _};

use super::{
    InputKey, Preferences,
    fields::{Choice, Control, Setting, Toggle},
    interaction::{focus_ring, mark},
};
use crate::ui::{
    kit,
    locale::{t, tr_dynamic},
    style,
};

/// A titled card grouping related rows.
pub(super) fn section(title: impl Into<SharedString>, subtitle: Option<SharedString>, cx: &App) -> Div {
    kit::card(cx).gap_0().py_3().child(
        kit::column()
            .gap(px(2.))
            .pb_2()
            .child(kit::heading(title))
            .when_some(subtitle, |el, text| el.child(kit::muted(text, cx))),
    )
}

/// The rule that separates a row of a section from the one above it.
fn ruled(row: Div, cx: &App) -> Div {
    row.border_t_1().border_color(cx.theme().border.opacity(0.7))
}

/// One labelled setting with its control on the right.
pub(super) fn row(
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    ruled(kit::setting_row(title, hint, false, |_| control, cx).min_h(px(40.)), cx)
}

/// The full-width body of a section made of a list instead of rows.
pub(super) fn list(cx: &App) -> Div {
    ruled(kit::column().gap_2().pt_2(), cx)
}

pub(super) fn list_item(children: Vec<AnyElement>, cx: &App) -> Div {
    kit::row()
        .px_3()
        .py(px(6.))
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(cx.theme().border)
        .children(children)
}

pub(super) fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(style::TEXT_SM))
        .text_color(cx.theme().danger)
        .child(text.into())
}

pub(super) fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(style::TEXT_SM))
        .child(text.into())
}

pub(super) fn reset_button(id: &'static str) -> gpui_component::button::Button {
    use gpui_component::button::ButtonVariants as _;
    kit::button(id, t!("shared.actions.resetToDefault")).ghost()
}

impl Preferences {
    /// The rows of a settings table that its switches do not hide.
    pub(super) fn rows(&self, settings: &'static [Setting], cx: &Context<Self>) -> Vec<Div> {
        settings
            .iter()
            .filter(|setting| setting.needs.is_none_or(|toggle| toggle.value(self.draft())))
            .map(|setting| self.setting(setting, cx))
            .collect()
    }

    fn setting(&self, setting: &Setting, cx: &Context<Self>) -> Div {
        let title = tr_dynamic(setting.title);
        let hint = setting.description();
        let control = match setting.control {
            Control::Switch(toggle) => self.switch(toggle, cx).into_any_element(),
            Control::Select(choice, width) => self.select(choice, width),
            #[cfg(target_os = "macos")]
            Control::Segmented(choice) => self.segmented(choice, cx),
            Control::Input(field, width, unit) => self
                .text_input(InputKey::Setting(field), Some(width), unit.map(tr_dynamic), cx)
                .into_any_element(),
            Control::Wide(field) => {
                let block = kit::column()
                    .gap_2()
                    .py_2()
                    .child(
                        kit::column()
                            .gap(px(2.))
                            .child(div().text_size(px(style::TEXT_MD)).child(title.clone()))
                            .when_some(hint, |el, text| el.child(kit::muted(text, cx))),
                    )
                    .child(self.text_input(InputKey::Setting(field), None, None, cx));
                return mark(ruled(block, cx), &title, cx);
            }
        };
        row(title, hint, control, cx)
    }

    pub(super) fn switch(&self, toggle: Toggle, cx: &Context<Self>) -> Stateful<Div> {
        focus_ring(
            kit::toggle(
                toggle.key,
                toggle.value(self.draft()),
                self.loaded && !self.is_pending(toggle.key),
                cx,
                cx.listener(move |this, value: &bool, _, cx| this.set_toggle(toggle, *value, cx)),
            ),
            cx,
        )
    }

    pub(super) fn select_state(&self, choice: Choice) -> Option<&super::SelectEntity> {
        self.selects
            .iter()
            .find(|(other, _)| other.key == choice.key)
            .map(|(_, state)| state)
    }

    fn select(&self, choice: Choice, width: f32) -> AnyElement {
        let select = self.select_state(choice).map(|state| {
            gpui_component::select::Select::new(state)
                .small()
                .disabled(!self.loaded)
                .menu_max_h(px(320.))
        });
        div().w(px(width)).children(select).into_any_element()
    }

    /// Segmented buttons for short option lists.
    #[cfg(target_os = "macos")]
    fn segmented(&self, choice: Choice, cx: &Context<Self>) -> AnyElement {
        use gpui_component::{
            Disableable as _, Selectable as _,
            button::{Button, ButtonGroup},
        };
        let current = choice.value(self.draft());
        let buttons = choice.options().into_iter().map(|option| {
            Button::new(SharedString::from(format!("{}-{}", choice.key, option.value)))
                .label(option.label)
                .selected(current == option.value)
                .disabled(!self.loaded)
                .on_click(cx.listener(move |this, _, _, cx| this.set_choice(choice, &option.value, cx)))
        });
        ButtonGroup::new(choice.key)
            .small()
            .outline()
            .children(buttons)
            .into_any_element()
    }

    /// An input with its unit and error, as wide as its row unless `width` is given.
    pub(super) fn text_input(&self, key: InputKey, width: Option<f32>, unit: Option<SharedString>, cx: &App) -> Div {
        let input = &self.inputs[&key];
        let field = div()
            .map(|el| match width {
                Some(width) => el.w(px(width)),
                None => el.flex_1().min_w_0(),
            })
            .child(
                gpui_component::input::Input::new(&input.state)
                    .small()
                    .disabled(!self.loaded || key.is_theme() && self.theme_busy()),
            );
        let full = width.is_none();
        kit::column()
            .items_end()
            .gap_1()
            .when(full, |el| el.w_full().items_start())
            .child(
                kit::row()
                    .when(full, |el| el.w_full())
                    .child(field)
                    .children(unit.map(|unit| kit::muted(unit, cx))),
            )
            .children(input.error.clone().map(|error| field_error(error, cx)))
    }
}
