use crate::ui::locale::t;
use crate::ui::style;
use std::ops::Range;

use gpui::{
    AppContext as _, Context, CursorStyle, Div, FontWeight, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::{ActiveTheme as _, Disableable as _, Sizable as _, input::Input, tooltip::Tooltip};
use serde_yaml_ng::Value;

use super::super::{cards::DragPreview, dialogs::focus_ring};
use super::{ActiveView, ProfilesPage, RuleEdit, SequenceEditorState, SequenceKind, item_key};
use crate::ui::kit;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Prepend,
    Original,
    Append,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) section: Section,
    pub(super) index: usize,
}

impl SequenceEditorState {
    pub(super) fn section(&self, section: Section) -> &[Value] {
        match section {
            Section::Prepend => &self.prepend,
            Section::Original => &self.original_items,
            Section::Append => &self.append,
        }
    }

    const fn editable_section(&mut self, section: Section) -> Option<&mut Vec<Value>> {
        match section {
            Section::Prepend => Some(&mut self.prepend),
            Section::Original => None,
            Section::Append => Some(&mut self.append),
        }
    }

    pub(super) fn rebuild_visible_rows(&mut self) {
        let mut visible = Vec::new();
        let all = matches!(self.filter, crate::ui::search::Filter::All);
        for (section, items) in [
            (Section::Prepend, &self.prepend),
            (Section::Original, &self.original_items),
            (Section::Append, &self.append),
        ] {
            for (index, item) in items.iter().enumerate() {
                if all
                    || self.filter.matches(&item_key(self.target.kind, item))
                    || (self.target.kind == SequenceKind::Rules
                        && item
                            .as_str()
                            .and_then(|rule| self.metadata.notes.get(rule.trim()))
                            .is_some_and(|note| self.filter.matches(note)))
                {
                    visible.push(Row { section, index });
                }
            }
        }
        self.cursor = self
            .cursor
            .and_then(|cursor| visible.len().checked_sub(1).map(|last| cursor.min(last)));
        self.visible_rows = visible;
    }

    /// Handles a key on the focused list. Returns false for keys the list does not use.
    fn handle_key(&mut self, key: &str, alt: bool) -> bool {
        let Some(last) = self.visible_rows.len().checked_sub(1) else {
            return false;
        };
        let current = self.cursor.map(|cursor| cursor.min(last));
        let next = match key {
            "up" => current.map_or(last, |cursor| cursor.saturating_sub(1)),
            "down" => current.map_or(0, |cursor| (cursor + 1).min(last)),
            "home" => 0,
            "end" => last,
            "delete" => {
                if let Some(cursor) = current {
                    self.remove_or_restore(self.visible_rows[cursor]);
                }
                return true;
            }
            _ => return false,
        };
        if alt && let Some(cursor) = current {
            let (source, target) = (self.visible_rows[cursor], self.visible_rows[next]);
            if self.doc.session.save.busy() || source.section != target.section || source.section == Section::Original {
                return true;
            }
            self.move_row(source, target);
        }
        self.cursor = Some(next);
        self.list_scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        true
    }

    fn move_row(&mut self, source: Row, target: Row) {
        if self.doc.session.save.busy() || source.section != target.section || source.index == target.index {
            return;
        }
        let Some(list) = self.editable_section(source.section) else {
            return;
        };
        if source.index < list.len() && target.index < list.len() {
            let value = list.remove(source.index);
            list.insert(target.index, value);
            self.mark_visual_changed();
        }
    }

    fn remove_or_restore(&mut self, row: Row) {
        if self.doc.session.save.busy() {
            return;
        }
        if let Some(list) = self.editable_section(row.section) {
            if row.index >= list.len() {
                return;
            }
            list.remove(row.index);
        } else if let Some(item) = self.original_items.get(row.index) {
            let key = item_key(self.target.kind, item);
            if self.delete_set.remove(&key) {
                self.delete.retain(|entry| entry != &key);
            } else {
                self.delete_set.insert(key.clone());
                self.delete.push(key);
            }
        }
        self.mark_visual_changed();
    }

    fn move_rule_across(&mut self, row: Row) {
        if self.doc.session.save.busy() || self.target.kind != SequenceKind::Rules || row.section == Section::Original {
            return;
        }
        let (from, to) = if row.section == Section::Prepend {
            (&mut self.prepend, &mut self.append)
        } else {
            (&mut self.append, &mut self.prepend)
        };
        if row.index >= from.len() {
            return;
        }
        let value = from.remove(row.index);
        if !to.contains(&value) {
            if row.section == Section::Prepend {
                to.push(value);
            } else {
                to.insert(0, value);
            }
        }
        self.mark_visual_changed();
    }
}

pub(super) fn render_sequence_list_panel(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let total = seq.prepend.len() + seq.original_items.len() + seq.append.len();
    let shown = seq.visible_rows.len();
    let count_text = if shown == total {
        format!("{total}")
    } else {
        format!("{shown} / {total}")
    };

    let list = uniform_list(
        "sequence-items",
        shown,
        cx.processor(move |this, range: Range<usize>, window, cx| {
            let ActiveView::SequenceEditor(seq) = &this.active_view else {
                return Vec::new();
            };
            let cursor = seq.cursor.filter(|_| seq.list_focus.is_focused(window));
            range
                .filter_map(|index| {
                    let row = *seq.visible_rows.get(index)?;
                    let item = seq.section(row.section).get(row.index)?;
                    Some(render_row(seq, row, item, cursor == Some(index), cx).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, _| {
                            if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                seq.cursor = Some(index);
                            }
                        }),
                    ))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&seq.list_scroll)
    // The list has no height of its own, so it takes the height of the panel around it.
    .size_full();

    kit::column()
        .size_full()
        .gap(px(8.))
        .child(
            kit::row()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(seq.search.clone()))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(8.))
                        .h(px(26.))
                        .rounded(px(style::RADIUS_SM))
                        .bg(theme.muted)
                        .flex()
                        .items_center()
                        .text_size(px(style::TEXT_SM))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(count_text),
                ),
        )
        .when_some(seq.note_rule.as_ref(), |panel, rule| {
            panel.child(
                kit::column()
                    .gap_1()
                    .child(kit::muted(rule.clone(), cx).truncate())
                    .child(
                        kit::row()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&seq.note_input)
                                        .small()
                                        .disabled(seq.doc.session.save.busy()),
                                ),
                            )
                            .child(
                                kit::button("finish-note", t!("shared.actions.close")).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                            seq.note_rule = None;
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    ),
            )
        })
        .child(if shown == 0 {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(kit::empty(cx))
                .into_any_element()
        } else {
            focus_ring(div().id("sequence-list"), cx)
                .track_focus(&seq.list_focus)
                .flex_1()
                .min_h_0()
                .w_full()
                .rounded(px(style::RADIUS_MD))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let modifiers = event.keystroke.modifiers;
                    if modifiers.control || modifiers.platform || modifiers.shift {
                        return;
                    }
                    if let ActiveView::SequenceEditor(seq) = &mut this.active_view
                        && seq.handle_key(&event.keystroke.key, modifiers.alt)
                    {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(list)
                .into_any_element()
        })
}

fn render_row(seq: &SequenceEditorState, row: Row, item: &Value, focused: bool, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let key = item_key(seq.target.kind, item);
    let added = row.section != Section::Original;
    let deleted = !added && seq.delete_set.contains(&key);
    let disabled = seq.target.kind == SequenceKind::Rules && seq.disabled_set.contains(key.trim());
    let note = (seq.target.kind == SequenceKind::Rules)
        .then(|| seq.metadata.notes.get(key.trim()))
        .flatten();
    let (title, kind, policy) = if seq.target.kind == SequenceKind::Rules {
        let rule = key.strip_suffix(",no-resolve").unwrap_or(&key);
        let (kind, rest) = rule.split_once(',').unwrap_or((rule, ""));
        let (content, policy) = rest.rsplit_once(',').unwrap_or(("-", rest));
        (content, kind, policy)
    } else {
        (
            key.as_str(),
            item.get("type").and_then(Value::as_str).unwrap_or_default(),
            "",
        )
    };

    let (surface_bg, border_color, badge_label, badge_color) = if deleted {
        (
            theme.danger.opacity(0.10),
            theme.danger.opacity(0.30),
            Some(t!("profiles.modals.sequenceEditor.badges.deleted").to_string()),
            theme.danger,
        )
    } else if row.section == Section::Prepend {
        (
            theme.success.opacity(0.10),
            theme.success.opacity(0.30),
            Some(t!("profiles.modals.sequenceEditor.badges.prepended").to_string()),
            theme.success,
        )
    } else if row.section == Section::Append {
        (
            theme.info.opacity(0.10),
            theme.info.opacity(0.30),
            Some(t!("profiles.modals.sequenceEditor.badges.appended").to_string()),
            theme.info,
        )
    } else {
        (theme.muted.opacity(0.55), theme.border, None, theme.muted_foreground)
    };

    let id = format!("seq-{}-{}", row.section as usize, row.index);
    let hue = theme.primary;
    let title = title.to_owned();
    let height = if seq.target.kind == SequenceKind::Rules && !seq.metadata.notes.is_empty() {
        68.
    } else {
        56.
    };
    let mut label = kit::column()
        .id(SharedString::from(format!("{id}-label")))
        .overflow_hidden()
        .gap(px(3.))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(20.))
                .text_color(if deleted || disabled {
                    theme.muted_foreground
                } else {
                    theme.foreground
                })
                .truncate()
                .when(deleted, |d| d.line_through())
                .child(title.clone()),
        )
        .child(
            kit::row()
                .gap(px(6.))
                .when(!kind.is_empty(), |r| {
                    r.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .border_1()
                            .border_color(hue.opacity(0.45))
                            .rounded(px(4.))
                            .text_color(hue)
                            .px(px(5.))
                            .child(kind.to_owned()),
                    )
                })
                .when_some(badge_label, |r, text| {
                    r.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .rounded(px(4.))
                            .bg(badge_color.opacity(0.16))
                            .text_color(badge_color)
                            .px(px(5.))
                            .child(text),
                    )
                })
                .when(!policy.is_empty(), |r| {
                    r.child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .text_size(px(style::TEXT_SM))
                            .child(policy.to_owned()),
                    )
                }),
        )
        .when_some(note, |content, note| {
            content.child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(note.clone()),
            )
        })
        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx));

    if added {
        let drag_key = key.clone();
        label = label
            .cursor(CursorStyle::OpenHand)
            .on_drag(row, move |_, _, _, cx| cx.new(|_| DragPreview(drag_key.clone())));
    }

    let icon_color = theme.muted_foreground;
    let mut card = kit::row()
        .id(SharedString::from(id.clone()))
        .gap(px(4.))
        .px(px(12.))
        .h(px(height))
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(if focused { theme.ring } else { border_color })
        .bg(surface_bg)
        .child(label.when(disabled, |d| d.opacity(0.55)));

    if seq.target.kind == SequenceKind::Rules {
        let note_rule = key.clone();
        card = card
            .child(
                kit::icon_button(
                    SharedString::from(format!("{id}-note")),
                    kit::ButtonIcon::Compact("EditRounded", if note.is_some() { theme.primary } else { icon_color }),
                    t!("rules.page.note"),
                    cx,
                )
                .disabled(seq.doc.session.save.busy())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                        let initial = seq.metadata.notes.get(note_rule.trim()).cloned().unwrap_or_default();
                        seq.note_rule = Some(note_rule.clone());
                        seq.note_input
                            .update(cx, |state, cx| state.set_value(initial, window, cx));
                        cx.focus_view(&seq.note_input, window);
                        cx.notify();
                    }
                })),
            )
            .child(crate::ui::rules::rule_switch(
                SharedString::from(format!("{id}-enabled")),
                !disabled,
                !seq.doc.session.save.busy() && !deleted,
                cx,
                cx.listener(move |this, enabled: &bool, _, cx| {
                    if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                        seq.edit_rule(&key, RuleEdit::Enabled(*enabled));
                        cx.notify();
                    }
                }),
            ));
    }

    if added {
        card = card
            .drag_over::<Row>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .on_drop(cx.listener(move |this, source: &Row, _, cx| {
                if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                    seq.move_row(*source, row);
                    cx.notify();
                }
            }));
        if seq.target.kind == SequenceKind::Rules {
            let (icon, hint) = if row.section == Section::Prepend {
                (
                    "VerticalAlignBottomRounded",
                    t!("rules.modals.editor.form.actions.appendRule"),
                )
            } else {
                (
                    "VerticalAlignTopRounded",
                    t!("rules.modals.editor.form.actions.prependRule"),
                )
            };
            card = card.child(
                kit::icon_button(
                    SharedString::from(format!("{id}-move")),
                    kit::ButtonIcon::Compact(icon, icon_color),
                    hint,
                    cx,
                )
                .size(px(30.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                        seq.move_rule_across(row);
                        cx.notify();
                    }
                })),
            );
        }
    }

    let (icon, hint, del_color) = if deleted {
        ("UndoRounded", t!("shared.actions.undo"), theme.primary)
    } else {
        ("DeleteOutlineRounded", t!("shared.actions.delete"), theme.danger)
    };
    div().w_full().h(px(height + 6.)).pb(px(6.)).child(
        card.child(
            kit::icon_button(
                SharedString::from(format!("{id}-delete")),
                kit::ButtonIcon::Compact(icon, del_color),
                hint,
                cx,
            )
            .size(px(30.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                    seq.remove_or_restore(row);
                    cx.notify();
                }
            })),
        ),
    )
}
