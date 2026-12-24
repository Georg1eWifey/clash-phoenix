use gpui::{Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
};

use super::{
    NetworkSettings, SaveState, Snapshot,
    fields::{self, Draft, Field, Queue},
    widgets::{card_title, ghost_button, primary_button},
};
use crate::{
    cmd,
    config::{IVerge, NetworkAction, NetworkRule},
    ui::{
        kit::{self, tr},
        preferences::interaction::mark,
    },
};

pub(super) struct State {
    entries: Draft<Vec<NetworkRule>>,
    name: Field,
    busy: bool,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            entries: Draft::default(),
            name: fields::input(
                queue,
                &tr("settings.modals.networkRules.name", "Network name"),
                window,
                cx,
            ),
            busy: false,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot) {
        let mut rules = snap.verge.network_rules.clone().unwrap_or_default();
        rules.sort_by_key(|rule| rule.network == "*");
        self.entries.sync(rules);
    }

    pub(super) fn save_state(&self) -> SaveState {
        SaveState {
            id: "network-rules-save",
            dirty: self.entries.dirty(),
            busy: self.busy,
            error: None,
            discard: |this, _| this.rules.entries.reset(),
            save: NetworkSettings::save_network_rules,
        }
    }

    fn can_add(&self, name: &str) -> bool {
        !self.busy && !name.trim().is_empty() && !self.entries.value.iter().any(|rule| rule.network == name)
    }

    fn add(&mut self, network: String, cx: &mut Context<NetworkSettings>) {
        if self.can_add(&network) {
            let entries = &mut self.entries.value;
            let index = entries.partition_point(|rule| rule.network != "*");
            entries.insert(
                index,
                NetworkRule {
                    network,
                    action: NetworkAction::Pause,
                },
            );
            cx.notify();
        }
    }
}

fn fallback() -> String {
    tr("settings.modals.networkRules.other", "Any other network")
}

fn pause() -> String {
    tr("settings.modals.networkRules.pause", "Pause proxy")
}

impl NetworkSettings {
    pub(super) fn add_named_rule(&mut self, cx: &mut Context<Self>) {
        let name = self.rules.name.value(cx);
        if self.rules.can_add(&name) {
            self.rules.add(name, cx);
            self.rules.name.set("", cx);
        }
    }

    fn save_network_rules(&mut self, cx: &mut Context<Self>) {
        let patch = IVerge {
            network_rules: Some(self.rules.entries.value.clone()),
            ..IVerge::default()
        };
        self.rules.busy = true;
        kit::run(
            cx,
            async move { Ok(cmd::patch_verge_config(patch).await?) },
            Self::rules_saved,
        );
        cx.notify();
    }

    fn rules_saved(&mut self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        if result.is_ok() {
            self.rules.entries.commit();
        }
        self.rules_done(result, cx);
    }

    fn rules_done(&mut self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.rules.busy = false;
        if let Err(error) = result {
            kit::error(error);
        }
        self.refresh(cx);
    }

    pub(super) fn render_network_rules(&self, cx: &Context<Self>) -> Div {
        let state = &self.rules;
        let title = tr("settings.modals.networkRules.title", "Network Rules");
        let refresh = kit::icon_button(
            "network-refresh",
            "RefreshRounded",
            tr("shared.actions.refresh", "Refresh"),
            cx,
        )
        .loading(self.loading)
        .disabled(self.loading)
        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let heading = card_title(
            tr("settings.modals.networkRules.current", "Current network"),
            None,
            Some(refresh.into_any_element()),
            cx,
        );
        let mut current = kit::card(cx).child(mark(heading, &title, cx));
        match self.snap.networks.as_deref() {
            None => {
                current = current.child(kit::muted(
                    tr(
                        "settings.modals.networkRules.unavailable",
                        "Network detection unavailable",
                    ),
                    cx,
                ))
            }
            Some([]) => {
                current = current.child(kit::muted(
                    tr("settings.modals.networkRules.offline", "No network connected"),
                    cx,
                ))
            }
            Some(names) => {
                for (index, name) in names.iter().cloned().enumerate() {
                    current = current.child(
                        kit::row()
                            .flex_wrap()
                            .justify_between()
                            .child(div().flex_1().min_w(px(100.)).truncate().child(name.clone()))
                            .child(
                                ghost_button(
                                    ("network-add-current", index),
                                    tr("settings.modals.networkRules.addCurrent", "Add rule for this network"),
                                )
                                .disabled(!state.can_add(&name) || name == "*")
                                .on_click(cx.listener(move |this, _, _, cx| this.rules.add(name.clone(), cx))),
                            ),
                    );
                }
            }
        }
        if self.snap.verge.network_paused.is_some() {
            current = current.child(
                kit::row()
                    .flex_wrap()
                    .justify_between()
                    .child(kit::muted(
                        tr(
                            "settings.modals.networkRules.paused",
                            "A network rule paused the proxy.",
                        ),
                        cx,
                    ))
                    .child(
                        primary_button(
                            "network-resume",
                            tr("settings.modals.networkRules.resume", "Resume now"),
                        )
                        .disabled(state.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.rules.busy = true;
                            kit::run(cx, crate::feat::network_rules::resume(), Self::rules_done);
                            cx.notify();
                        })),
                    ),
            );
        }
        let add = kit::row()
            .flex_wrap()
            .child(
                div()
                    .flex_1()
                    .min_w(px(128.))
                    .child(Input::new(&state.name.input).small().disabled(state.busy)),
            )
            .child(
                primary_button("network-add", tr("settings.modals.networkRules.add", "Add rule"))
                    .disabled(!state.can_add(&state.name.value(cx)))
                    .on_click(cx.listener(|this, _, _, cx| this.add_named_rule(cx))),
            )
            .child(
                ghost_button("network-fallback", fallback())
                    .disabled(!state.can_add("*"))
                    .on_click(cx.listener(|this, _, _, cx| this.rules.add("*".into(), cx))),
            );
        let rules = kit::card(cx)
            .child(kit::muted(
                tr(
                    "settings.modals.networkRules.order",
                    "The first match wins. Any other network is checked last.",
                ),
                cx,
            ))
            .child(add)
            .children(
                state
                    .entries
                    .value
                    .iter()
                    .enumerate()
                    .map(|(index, rule)| self.rule_row(index, rule, cx)),
            );
        kit::column().child(current).child(rules)
    }

    fn rule_row(&self, index: usize, rule: &NetworkRule, cx: &Context<Self>) -> Div {
        let busy = self.rules.busy;
        let other = rule.network == "*";
        let name = if other { fallback() } else { rule.network.clone() };
        let label = match &rule.action {
            NetworkAction::Pause => Some(pause()),
            NetworkAction::Profile { uid } => self
                .snap
                .rule_profiles
                .iter()
                .find(|(id, _)| id == uid)
                .map(|(_, name)| name.clone()),
        };
        let color = if label.is_some() {
            cx.theme().foreground
        } else {
            cx.theme().danger
        };
        let label = label.unwrap_or_else(|| tr("settings.modals.networkRules.deleted", "Profile deleted"));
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
                        .map(|(uid, name)| (NetworkAction::Profile { uid: uid.clone() }, name.clone())),
                );
                for (action, label) in choices {
                    let owner = owner.clone();
                    let expected = expected.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(expected.action == action).on_click(
                        move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if !this.rules.busy
                                    && let Some(entry) = this.rules.entries.value.get_mut(index)
                                    && entry == &expected
                                {
                                    entry.action = action.clone();
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            });
        let can_move_down = self
            .rules
            .entries
            .value
            .get(index + 1)
            .is_some_and(|next| next.network != "*");
        let buttons = kit::row()
            .gap_0()
            .child(
                kit::icon_button(
                    ("network-up", index),
                    "ArrowUpwardRounded",
                    tr("settings.modals.networkRules.up", "Move up"),
                    cx,
                )
                .disabled(busy || index == 0 || other)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rules.entries.value.swap(index, index - 1);
                    cx.notify();
                })),
            )
            .child(
                kit::icon_button(
                    ("network-down", index),
                    "ArrowDownwardRounded",
                    tr("settings.modals.networkRules.down", "Move down"),
                    cx,
                )
                .disabled(busy || !can_move_down)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rules.entries.value.swap(index, index + 1);
                    cx.notify();
                })),
            )
            .child(
                kit::icon_button(
                    ("network-remove", index),
                    "DeleteOutlineRounded",
                    tr("shared.actions.delete", "Delete"),
                    cx,
                )
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rules.entries.value.remove(index);
                    cx.notify();
                })),
            );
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
