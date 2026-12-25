use gpui::{Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div, px};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};

use super::{
    NetworkSettings, Snapshot,
    form::{Editable, SectionForm, TextInput, follow},
    widgets::card_title,
};
use crate::{
    config::{IVerge, NetworkAction, NetworkRule},
    ui::{kit, locale::t, preferences::interaction::mark},
};

#[derive(Clone, PartialEq)]
pub(super) struct Rules {
    entries: Vec<NetworkRule>,
}
follow!(Rules { entries });

pub(super) struct State {
    pub(super) form: SectionForm<Rules>,
    /// The network being typed.
    pub(super) entry: SectionForm<String>,
    name: TextInput,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut entry = SectionForm::new("network-name", String::new(), |view| &mut view.rules.entry);
        Self {
            form: SectionForm::new("network-rules", Rules { entries: Vec::new() }, |view| {
                &mut view.rules.form
            }),
            name: entry.exact_line(t!("settings.modals.networkRules.name"), |name| name, window, cx),
            entry,
        }
    }

    fn can_add(&self, name: &str) -> bool {
        !self.form.busy()
            && !name.trim().is_empty()
            && !self.form.value().entries.iter().any(|rule| rule.network == name)
    }

    /// New rules go before the one for any other network.
    fn add(&mut self, network: String, cx: &mut Context<NetworkSettings>) {
        if self.can_add(&network) {
            self.form.edit(|rules| {
                let index = rules.entries.partition_point(|rule| rule.network != "*");
                let action = NetworkAction::Pause;
                rules.entries.insert(index, NetworkRule { network, action });
            });
            cx.notify();
        }
    }
}

impl Editable for Rules {
    fn load(snap: &Snapshot) -> Self {
        let mut entries = snap.verge.network_rules.clone().unwrap_or_default();
        entries.sort_by_key(|rule| rule.network == "*");
        Self { entries }
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &view.rules.form;
        let patch = IVerge {
            network_rules: Some(form.value().entries.clone()),
            ..IVerge::default()
        };
        form.write(
            async move { Ok(crate::feat::patch_verge_config(patch).await?) },
            |view, result, _| match result {
                Ok(()) => view.rules.form.commit(),
                Err(error) => kit::error(error),
            },
            cx,
        );
    }
}

fn fallback() -> SharedString {
    t!("settings.modals.networkRules.other")
}

fn pause() -> SharedString {
    t!("settings.modals.networkRules.pause")
}

impl NetworkSettings {
    pub(super) fn add_named_rule(&mut self, cx: &mut Context<Self>) {
        let name = self.rules.entry.value().clone();
        if self.rules.can_add(&name) {
            self.rules.add(name, cx);
            self.rules.entry.show(String::new());
        }
    }

    /// Shares the slot of the save bar, so the two never run at once.
    fn resume_network(&self, cx: &mut Context<Self>) {
        let resume = crate::feat::network_rules::resume();
        self.rules.form.write(
            resume,
            |_, result, _| {
                if let Err(error) = result {
                    kit::error(error);
                }
            },
            cx,
        );
    }

    pub(super) fn render_network_rules(&self, cx: &Context<Self>) -> Div {
        let state = &self.rules;
        let busy = state.form.busy();
        let add = kit::row()
            .flex_wrap()
            .child(state.name.fill(busy))
            .child(
                kit::button("network-add", t!("settings.modals.networkRules.add"))
                    .primary()
                    .disabled(!state.can_add(state.entry.value()))
                    .on_click(cx.listener(|this, _, _, cx| this.add_named_rule(cx))),
            )
            .child(
                kit::button("network-fallback", fallback())
                    .ghost()
                    .disabled(!state.can_add("*"))
                    .on_click(cx.listener(|this, _, _, cx| this.rules.add("*".into(), cx))),
            );
        let entries = &state.form.value().entries;
        let rules = kit::card(cx)
            .child(kit::muted(t!("settings.modals.networkRules.order"), cx))
            .child(add)
            .children((0..entries.len()).map(|index| self.rule_row(index, entries, busy, cx)));
        kit::column().child(self.current_network(cx)).child(rules)
    }

    fn current_network(&self, cx: &Context<Self>) -> Div {
        let state = &self.rules;
        let label = t!("shared.actions.refresh");
        let refresh = if self.load.busy() {
            kit::loading_icon_button("network-refresh", label, 34.)
        } else {
            kit::icon_button("network-refresh", "RefreshRounded", label, cx)
        }
        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let heading = card_title(
            t!("settings.modals.networkRules.current"),
            None,
            Some(refresh.into_any_element()),
            cx,
        );
        let names = self.snap.networks.as_deref();
        let empty = match names {
            None => Some(t!("settings.modals.networkRules.unavailable")),
            Some([]) => Some(t!("settings.modals.networkRules.offline")),
            Some(_) => None,
        };
        let networks = names.into_iter().flatten().enumerate().map(|(index, name)| {
            let network = name.clone();
            let add = kit::button(
                ("network-add-current", index),
                t!("settings.modals.networkRules.addCurrent"),
            )
            .ghost()
            .disabled(!state.can_add(name) || name == "*")
            .on_click(cx.listener(move |this, _, _, cx| this.rules.add(network.clone(), cx)));
            split_row()
                .child(div().flex_1().min_w(px(100.)).truncate().child(name.clone()))
                .child(add)
        });
        let paused = self.snap.verge.network_paused.is_some().then(|| {
            let resume = kit::button("network-resume", t!("settings.modals.networkRules.resume"))
                .primary()
                .disabled(state.form.busy())
                .on_click(cx.listener(|this, _, _, cx| this.resume_network(cx)));
            split_row()
                .child(kit::muted(t!("settings.modals.networkRules.paused"), cx))
                .child(resume)
        });
        kit::card(cx)
            .child(mark(heading, &t!("settings.modals.networkRules.title"), cx))
            .children(empty.map(|text| kit::muted(text, cx)))
            .children(networks)
            .children(paused)
    }

    fn rule_row(&self, index: usize, entries: &[NetworkRule], busy: bool, cx: &Context<Self>) -> Div {
        let rule = &entries[index];
        let other = rule.network == "*";
        let name = if other { fallback() } else { rule.network.clone().into() };
        let label = match &rule.action {
            NetworkAction::Pause => Some(pause()),
            NetworkAction::Profile { uid } => self
                .snap
                .rule_profiles
                .iter()
                .find(|(id, _)| id == uid)
                .map(|(_, name)| name.clone().into()),
        };
        let color = if label.is_some() {
            cx.theme().foreground
        } else {
            cx.theme().danger
        };
        let label = label.unwrap_or_else(|| t!("settings.modals.networkRules.deleted"));
        let owner = cx.weak_entity();
        let expected = rule.clone();
        let select = Button::new(("network-action", index))
            .small()
            .ghost()
            .w_full()
            .disabled(busy)
            .accessibility_label(label.clone())
            .child(
                kit::row()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_left()
                            .text_color(color)
                            .child(label),
                    )
                    .child(kit::material("ArrowDropDown", 20., cx.theme().muted_foreground)),
            )
            .dropdown_menu(move |mut menu, window, cx| {
                let Some(view) = owner.upgrade() else { return menu };
                menu = menu.scrollable(true).max_h(window.viewport_size().height * 0.6);
                let profiles = &view.read(cx).snap.rule_profiles;
                let choices = std::iter::once((NetworkAction::Pause, pause())).chain(
                    profiles
                        .iter()
                        .map(|(uid, name)| (NetworkAction::Profile { uid: uid.clone() }, name.clone().into())),
                );
                for (action, label) in choices {
                    let owner = owner.clone();
                    let expected = expected.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(expected.action == action).on_click(
                        move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if !this.rules.form.busy()
                                    && this.rules.form.value().entries.get(index) == Some(&expected)
                                {
                                    this.rules
                                        .form
                                        .edit(|rules| rules.entries[index].action = action.clone());
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            });
        let can_move_down = entries.get(index + 1).is_some_and(|next| next.network != "*");
        let button = |name: &'static str,
                      icon: &str,
                      label: SharedString,
                      disabled: bool,
                      change: fn(&mut Vec<NetworkRule>, usize)| {
            kit::icon_button((name, index), icon, label, cx)
                .disabled(busy || disabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rules.form.edit(|rules| change(&mut rules.entries, index));
                    cx.notify();
                }))
        };
        let buttons = kit::row()
            .gap_0()
            .child(button(
                "network-up",
                "ArrowUpwardRounded",
                t!("settings.modals.networkRules.up"),
                index == 0 || other,
                |rules, index| rules.swap(index, index - 1),
            ))
            .child(button(
                "network-down",
                "ArrowDownwardRounded",
                t!("settings.modals.networkRules.down"),
                !can_move_down,
                |rules, index| rules.swap(index, index + 1),
            ))
            .child(button(
                "network-remove",
                "DeleteOutlineRounded",
                t!("shared.actions.delete"),
                false,
                |rules, index| {
                    rules.remove(index);
                },
            ));
        kit::row()
            .flex_wrap()
            .border_t_1()
            .border_color(cx.theme().border)
            .pt_2()
            .child(div().flex_1().min_w(px(100.)).truncate().child(name))
            .child(div().flex_1().min_w(px(140.)).child(select))
            .child(buttons)
    }
}

fn split_row() -> Div {
    kit::row().flex_wrap().justify_between()
}
