use crate::ui::locale::t;
use crate::ui::style;
use gpui::{Context, Div, Entity, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::Button,
    input::{Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
};

use super::{FormMode, ProfileFormState, ProfilesModal, ProfilesPage, labeled_field};
use crate::ui::kit;

#[derive(Clone, Copy)]
pub(super) enum Picker {
    Destination,
    Rules,
}

pub(super) fn profile_picker(
    page: &ProfilesPage,
    picker: Picker,
    selected: Option<&str>,
    disabled: bool,
    cx: &Context<ProfilesPage>,
) -> Div {
    let (id, label, default) = match picker {
        Picker::Destination => (
            "nodes-destination",
            t!("profiles.modals.nodes.destination"),
            t!("profiles.modals.nodes.newProfile"),
        ),
        Picker::Rules => (
            "nodes-rules",
            t!("profiles.modals.nodes.copyRules"),
            t!("profiles.modals.nodes.noCopy"),
        ),
    };
    let display = match selected {
        Some(uid) => page.get_profile_item(uid).map_or_else(
            || t!("profiles.components.profileItem.status.unknown"),
            |item| item.name.as_deref().unwrap_or("Profile").to_owned().into(),
        ),
        None => default.clone(),
    };
    let selected = selected.map(str::to_owned);
    let view = cx.entity().downgrade();
    let button = Button::new(id)
        .outline()
        .w_full()
        .h(px(36.))
        .rounded(px(style::RADIUS_MD))
        .accessibility_label(format!("{label} {display}"))
        .disabled(disabled)
        .child(
            kit::row()
                .w_full()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().text_left().truncate().child(display))
                .child(kit::material("ArrowDropDown", 20., cx.theme().muted_foreground)),
        )
        .dropdown_menu(move |menu, window, cx| {
            let mut menu = menu
                .scrollable(true)
                .min_w(px(230.))
                .max_h(px(320.).min(window.viewport_size().height * 0.52));
            let options = view
                .read_with(cx, |page, _| {
                    page.cached_profiles
                        .iter()
                        .map(|profile| (Some(profile.uid.clone()), profile.name.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for (uid, name) in std::iter::once((None, default.to_string())).chain(options) {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(name)
                        .checked(uid == selected)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |page, cx| {
                                let Some(ProfilesModal::Form(form)) = &mut page.modal else {
                                    return;
                                };
                                if form.session.busy() {
                                    return;
                                }
                                match picker {
                                    Picker::Destination => {
                                        let FormMode::AddNodes { target } = &mut form.mode else {
                                            return;
                                        };
                                        target.clone_from(&uid);
                                    }
                                    Picker::Rules => form.rules_from.clone_from(&uid),
                                }
                                form.session.clear_feedback();
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        });
    labeled_field(label, false, button, cx)
}

pub(super) fn links_field(
    input: &Entity<TextareaState>,
    required: bool,
    short: bool,
    disabled: bool,
    cx: &Context<ProfilesPage>,
) -> Div {
    let label = t!("profiles.modals.nodes.links");
    let paste = kit::icon_button(
        "paste-nodes",
        kit::ButtonIcon::Compact("ContentPasteRounded", cx.theme().foreground),
        t!("profiles.page.importForm.actions.paste"),
        cx,
    )
    .disabled(disabled)
    .on_click(cx.listener(|this, _, window, cx| {
        let Some(ProfilesModal::Form(form)) = &mut this.modal else {
            return;
        };
        let Some(input) = &form.node_input else { return };
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| !text.trim().is_empty())
        else {
            return;
        };
        input.update(cx, |input, cx| {
            let mut value = input.value().trim_end().to_owned();
            if !value.is_empty() {
                value.push('\n');
            }
            value.push_str(text.trim());
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        form.session.clear_feedback();
        cx.notify();
    }));
    let control = Textarea::new(input)
        .small()
        .aria_label(label.clone())
        .h(px(if required && !short { 126. } else { 88. }))
        .disabled(disabled);
    let color = cx.theme().muted_foreground;
    kit::column()
        .gap(px(4.))
        .flex_shrink_0()
        .child(
            kit::row()
                .gap(px(5.))
                .text_size(px(style::TEXT_SM))
                .text_color(color)
                .child(label)
                .when(required, |row| {
                    row.child(div().text_color(cx.theme().danger).child("*"))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .child(t!("profiles.modals.nodes.placeholder")),
                )
                .child(paste),
        )
        .child(control)
}

pub(super) fn hint(form: &ProfileFormState, page: &ProfilesPage, cx: &Context<ProfilesPage>) -> Option<Div> {
    let text = if let FormMode::AddNodes { target: Some(uid) } = &form.mode {
        if page.get_profile_item(uid)?.itype.as_deref() == Some("remote") {
            t!("profiles.modals.nodes.remoteHint")
        } else {
            t!("profiles.modals.nodes.localHint")
        }
    } else if form.rules_from.is_some() {
        t!("profiles.modals.nodes.copyHint")
    } else if !form.is_remote && form.picked_file_data.is_none() {
        t!("profiles.modals.nodes.defaultHint")
    } else {
        return None;
    };
    Some(
        div()
            .text_size(px(style::TEXT_SM))
            .line_height(px(17.))
            .text_color(cx.theme().muted_foreground)
            .child(text),
    )
}
