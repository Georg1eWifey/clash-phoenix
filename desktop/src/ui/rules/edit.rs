use super::{RuleBook, Rules};
use crate::{
    config::rules::{RuleEdit, RuleSnapshot},
    feat,
    ui::{
        format,
        kit::{self, button, column, error, muted, row, run},
        locale::t,
        search::Filter,
    },
};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Disableable as _, Sizable as _, input::Input};
use std::sync::Arc;

pub(super) struct Edits {
    pub snapshot: RuleSnapshot,
    noted: Vec<u32>,
}

impl Edits {
    fn new(snapshot: RuleSnapshot) -> Self {
        let mut noted = vec![];
        if !snapshot.metadata.notes.is_empty() {
            for (i, rule) in (0..).zip(snapshot.rules()) {
                if rule
                    .as_str()
                    .is_some_and(|r| snapshot.metadata.notes.contains_key(r.trim()))
                {
                    noted.push(i);
                }
            }
        }
        Self { snapshot, noted }
    }

    pub fn note(&self, rule: &str) -> Option<&String> {
        self.snapshot.metadata.notes.get(rule.trim())
    }

    pub fn search(&self, book: &RuleBook, off: bool, filter: &Filter) -> Vec<u32> {
        let matches = |rule: &str| self.note(rule).is_some_and(|note| filter.matches(note));
        if off {
            return (0..)
                .zip(&self.snapshot.metadata.disabled)
                .filter(|(_, rule)| filter.matches(rule) || matches(rule))
                .map(|(index, _)| index)
                .collect();
        }
        let mut rows = book.search(filter);
        let count = rows.len();
        rows.extend(
            self.noted
                .iter()
                .copied()
                .filter(|&i| self.snapshot.rules()[i as usize].as_str().is_some_and(matches)),
        );
        if rows.len() != count {
            rows.sort_unstable();
            rows.dedup();
        }
        rows
    }
}

impl Rules {
    pub(super) fn load_edits(&self, cx: &Context<Self>) {
        let book = Arc::clone(&self.book);
        let count = book.len();
        let unavailable = t!("connections.ruleDialog.noProfile").to_string();
        let mismatch = t!("rules.page.mismatch").to_string();
        run(
            cx,
            async move {
                Ok(Arc::new(Edits::new(
                    RuleSnapshot::load(count, unavailable, mismatch).await?,
                )))
            },
            move |this, result, cx| {
                if !Arc::ptr_eq(&book, &this.book) {
                    return;
                }
                match result {
                    Ok(edits) => {
                        this.off &= !edits.snapshot.metadata.disabled.is_empty();
                        this.edits = Some(edits);
                    }
                    Err(err) => {
                        this.off = false;
                        this.edit_error = Some(err.to_string());
                    }
                }
                if !this.providers && !matches!(this.filter, Filter::All) {
                    this.filter_rows(cx);
                }
            },
        );
    }

    pub(super) fn disabled(&self) -> &[String] {
        self.edits
            .as_ref()
            .map_or(&[], |e| e.snapshot.metadata.disabled.as_slice())
    }

    fn save_edit(&mut self, rule: String, edit: RuleEdit, cx: &mut Context<Self>) {
        let Some(edits) = &self.edits else {
            return;
        };
        if self.saving {
            return;
        }
        let target = edits.snapshot.target.clone();
        let changed = t!("rules.page.changed").to_string();
        self.saving = true;
        let book = Arc::clone(&self.book);
        run(
            cx,
            feat::edit_rule(target, rule, edit, changed),
            move |this, result, _| {
                this.saving = false;
                match result {
                    Ok(outcome) if outcome.is_valid() => {
                        if Arc::ptr_eq(&book, &this.book) {
                            this.note_rule = None;
                        }
                    }
                    Ok(outcome) => error(outcome),
                    Err(err) => error(format!("{err:#}")),
                }
            },
        );
        cx.notify();
    }

    pub(super) fn save_note(&mut self, cx: &mut Context<Self>) {
        if let Some(rule) = self.note_rule.clone() {
            self.save_edit(rule, RuleEdit::Note(self.note_input.read(cx).value().to_string()), cx);
        }
    }

    fn edit_note(&mut self, rule: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edits) = &self.edits else {
            return;
        };
        let initial = edits.note(rule).cloned().unwrap_or_default();
        self.stop_test();
        self.tester.open = false;
        self.note_rule = Some(rule.to_owned());
        self.note_input
            .update(cx, |state, cx| state.set_value(initial, window, cx));
        cx.focus_view(&self.note_input, window);
        cx.notify();
    }

    pub(super) fn render_tools(&self, cx: &Context<Self>) -> Div {
        column()
            .gap_1()
            .flex_shrink_0()
            .child(
                row()
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .when(!self.providers, |r| {
                        r.when(!self.disabled().is_empty(), |r| {
                            let label: gpui::SharedString = if self.off {
                                t!("rules.page.title")
                            } else {
                                format::template(
                                    &t!("rules.page.off"),
                                    &[("{{count}}", &self.disabled().len().to_string())],
                                )
                                .into()
                            };
                            r.child(button("toggle-off", label).on_click(cx.listener(|view, _, _, cx| {
                                view.off = !view.off;
                                view.note_rule = None;
                                view.visible = None;
                                view.filter_rows(cx);
                            })))
                        })
                        .child(
                            button(
                                "toggle-test",
                                if self.tester.open {
                                    t!("shared.actions.close")
                                } else {
                                    t!("rules.test.run")
                                },
                            )
                            .on_click(cx.listener(|view, _, window, cx| view.toggle_test(window, cx))),
                        )
                    }),
            )
            .when(!self.providers, |panel| {
                panel
                    .when_some(self.edit_error.as_ref(), |p, text| {
                        p.child(muted(text.clone(), cx).px_3().pb_1().line_clamp(2))
                    })
                    .when(self.tester.open, |p| p.child(self.render_tester(cx)))
                    .when_some(self.note_rule.as_ref(), |p, rule| {
                        p.child(
                            column()
                                .gap_1()
                                .px_3()
                                .pb_2()
                                .child(muted(rule.clone(), cx).truncate())
                                .child(
                                    row()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&self.note_input).small().disabled(self.saving)),
                                        )
                                        .child(
                                            button("save-rule-note", t!("shared.actions.save"))
                                                .when(self.saving, |button| {
                                                    kit::loading_button(button)
                                                        .bg(cx.theme().button)
                                                        .border_color(cx.theme().input)
                                                        .text_color(cx.theme().button_foreground)
                                                        .opacity(0.8)
                                                })
                                                .on_click(cx.listener(|view, _, _, cx| view.save_note(cx))),
                                        )
                                        .child(
                                            kit::icon_button(
                                                "cancel-note",
                                                "CloseRounded",
                                                t!("shared.actions.cancel"),
                                                cx,
                                            )
                                            .disabled(self.saving)
                                            .on_click(cx.listener(
                                                |view, _, _, cx| {
                                                    view.note_rule = None;
                                                    cx.notify();
                                                },
                                            )),
                                        ),
                                ),
                        )
                    })
            })
    }

    pub(super) fn edit_actions(&self, index: usize, rule: &str, cx: &Context<Self>) -> impl gpui::IntoElement {
        let key = rule.to_owned();
        let toggle = rule.to_owned();
        let off = self.off;
        let switchable = off
            || !self
                .edits
                .as_ref()
                .is_some_and(|edits| edits.snapshot.is_generated(rule));
        let label = t!("rules.page.note");
        let ring = cx.theme().ring;
        row()
            .gap_0()
            .flex_shrink_0()
            .child(
                div()
                    .id(("rule-note", index))
                    .role(gpui::Role::Button)
                    .aria_label(label.clone())
                    .size(px(32.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!off, |d| d.opacity(0.).group_hover("rule", |s| s.opacity(1.)))
                    .when(!self.saving, |d| {
                        d.focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .focus_visible(|s| s.opacity(1.).border_2().border_color(ring))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                cx.stop_propagation();
                                view.edit_note(&key, window, cx);
                            }))
                    })
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .child(kit::material("EditRounded", 18., cx.theme().foreground)),
            )
            .children(switchable.then(|| {
                super::rule_switch(
                    ("rule-switch", index),
                    !off,
                    !self.saving,
                    cx,
                    cx.listener(move |view, enabled: &bool, _, cx| {
                        cx.stop_propagation();
                        view.save_edit(toggle.clone(), RuleEdit::Enabled(*enabled), cx);
                    }),
                )
                .when(!off, |d| d.opacity(0.).group_hover("rule", |s| s.opacity(1.)))
            }))
    }
}
