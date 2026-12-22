//! The colour scheme gallery, with the font and the overrides of the original palettes below it.

mod color;
mod editor;
pub(super) mod scheme;

use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, Div, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::Input,
};

pub(super) use self::editor::SchemeEditor;
use self::scheme::{Colors, Group, Item};
use super::{
    Preferences,
    fields::InputKey,
    interaction::mark,
    model::{THEME_COLOR_DEFS, ThemePaletteDraft, parse_hex_color},
    widgets::field_error,
};
use crate::{config::IVerge, ui::kit};

/// Fixed parts around the scrolling body of the dialog.
pub(super) struct Layout {
    pub header: Div,
    pub body: Div,
    pub footer: Option<Div>,
}

/// Whether the dialog is too narrow for the editor's two columns.
fn compact(window: &Window) -> bool {
    window.viewport_size().width < px(640.)
}

fn columns(window: &Window) -> usize {
    if compact(window) { 2 } else { 3 }
}

/// A miniature of the app drawn in a scheme's own colours.
fn preview(colors: &Colors, height: f32) -> Div {
    let [
        base,
        surface,
        primary,
        secondary,
        text,
        muted,
        info,
        warning,
        error,
        success,
    ] = colors.map(rgb);
    let bar = |color: gpui::Rgba, width: f32| {
        div()
            .h(px(4.))
            .w(gpui::relative(width))
            .rounded_full()
            .flex_shrink_0()
            .bg(color)
    };
    div()
        .flex()
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::Hsla::from(text).opacity(0.18))
        .bg(base)
        .child(
            div()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(5.))
                .w(gpui::relative(0.27))
                .h_full()
                .px(px(6.))
                .rounded_l(px(5.))
                .bg(surface)
                .child(bar(primary, 1.))
                .child(bar(muted, 0.8))
                .when(height >= 50., |el| el.child(bar(muted, 0.6))),
        )
        .when(height >= 50., |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .justify_center()
                    .gap(px(6.))
                    .px(px(9.))
                    .child(bar(text, 0.75))
                    .child(bar(muted, 0.5))
                    .child(
                        div().flex().gap(px(4.)).children(
                            [primary, secondary, info, success, warning, error]
                                .map(|color| div().size(px(9.)).flex_shrink_0().rounded_full().bg(color)),
                        ),
                    ),
            )
        })
}

impl Preferences {
    /// Scheme, colours and font are stored together, so only one of them is saved at a time.
    pub(super) fn theme_busy(&self) -> bool {
        self.is_pending("theme_setting")
    }

    fn commit_theme(
        &mut self,
        payload: IVerge,
        done: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.commit_then(
            "theme_setting",
            |dst, src| {
                dst.theme_mode.clone_from(&src.theme_mode);
                dst.theme_palette.clone_from(&src.theme_palette);
                dst.custom_schemes.clone_from(&src.custom_schemes);
            },
            payload,
            done,
            cx,
        );
    }

    /// Name of the scheme in use, for the Settings page.
    pub(super) fn scheme_name(&self) -> String {
        scheme::find(&self.draft.theme_mode, &self.draft.custom_schemes).map_or_else(
            || kit::tr("settings.sections.appearance.system", "System"),
            |scheme| scheme.name.clone(),
        )
    }

    fn select_scheme(&mut self, id: &str, cx: &mut Context<Self>) {
        id.clone_into(&mut self.scheme_cursor);
        cx.notify();
        if !self.loaded || self.theme_busy() || self.draft.theme_mode == id {
            return;
        }
        id.clone_into(&mut self.draft.theme_mode);
        self.commit_theme(
            IVerge {
                theme_mode: Some(id.into()),
                ..IVerge::default()
            },
            |_, _, _| {},
            cx,
        );
    }

    fn show_top(&self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Put the keyboard cursor on a scheme and scroll to it with the next frame.
    fn reveal_scheme(&mut self, id: String) {
        self.scheme_cursor = id;
        self.scheme_reveal.set(true);
    }

    pub(super) fn focus_input(&self, key: InputKey, window: &mut Window, cx: &mut Context<Self>) {
        self.input(key).update(cx, |input, cx| input.focus(window, cx));
    }

    /// The dialog opens on the gallery unless a scheme has changes that were not saved.
    pub(super) fn open_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.theme_busy() && !self.scheme_dirty(cx) {
            self.scheme_editor = None;
        }
        // The dialog takes focus as it opens, and Enter on the dialog itself would close it.
        self.focus_next = Some(if self.scheme_editor.as_ref().is_some_and(|editor| editor.open) {
            InputKey::SchemeName
        } else {
            InputKey::SchemeFilter
        });
        self.overrides_open = false;
        self.set_input(InputKey::SchemeFilter, String::new(), window, cx);
        self.reveal_scheme(self.draft.theme_mode.clone());
    }

    /// Bring the row a settings search found into the gallery.
    pub(super) fn locate_theme(&mut self, title: &str) {
        // A save still needs its editor to show an error.
        if self.theme_busy() {
            return;
        }
        if let Some(editor) = &mut self.scheme_editor {
            editor.open = false;
        }
        self.focus_next = None;
        self.scheme_reveal.set(false);
        self.overrides_open = THEME_COLOR_DEFS
            .iter()
            .any(|def| kit::tr(def.label_key, def.fallback) == title);
    }

    // MARK: Font and overrides

    fn read_theme_inputs(&self, cx: &gpui::App) -> ThemePaletteDraft {
        let mut palette = ThemePaletteDraft {
            font_family: self.input_value(InputKey::FontFamily, cx),
            ..ThemePaletteDraft::default()
        };
        for (index, def) in THEME_COLOR_DEFS.iter().enumerate() {
            palette.set_color(def.field, self.input_value(InputKey::ThemeColor(index as u8), cx));
        }
        palette
    }

    pub(super) fn save_theme(&mut self, cx: &mut Context<Self>) {
        match self.read_theme_inputs(cx).normalized() {
            Ok(palette) => self.set_theme_palette(palette, cx),
            Err(def) => {
                self.theme_error = Some(format!(
                    "{}: {}",
                    kit::tr(def.label_key, def.fallback),
                    kit::tr("shared.validation.invalidColor", "use #RGB, #RRGGBB or #RRGGBBAA"),
                ));
                self.overrides_open = true;
                cx.notify();
            }
        }
    }

    /// The fields keep what was typed until it is saved, so a failure can be retried.
    fn set_theme_palette(&mut self, palette: ThemePaletteDraft, cx: &mut Context<Self>) {
        if !self.loaded || self.theme_busy() {
            return;
        }
        self.theme_error = None;
        self.draft.theme_palette = palette;
        let payload = IVerge {
            theme_setting: Some(self.draft.theme_setting()),
            ..IVerge::default()
        };
        self.commit_theme(
            payload,
            |this, error, _| {
                if error.is_none() {
                    this.dirty_inputs.retain(|key| !key.is_theme());
                    this.needs_sync = true;
                }
            },
            cx,
        );
    }

    fn revert_theme_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_error = None;
        self.dirty_inputs.retain(|key| !key.is_theme());
        self.needs_sync = true;
        self.sync_widgets(window, cx);
    }

    // MARK: Views

    pub(super) fn theme_section(&self, window: &Window, cx: &Context<Self>) -> Layout {
        if let Some(editor) = self.scheme_editor.as_ref().filter(|editor| editor.open) {
            return Layout {
                header: self.editor_header(editor, cx),
                body: self.editor_body(editor, window, cx),
                footer: Some(self.editor_footer(editor, cx)),
            };
        }
        Layout {
            header: self.gallery_header(cx),
            body: kit::column()
                .gap(px(16.))
                .py(px(4.))
                .children(self.draft_banner(cx))
                .child(self.gallery(window, cx))
                .child(self.theme_extras(cx)),
            footer: None,
        }
    }

    fn gallery_header(&self, cx: &Context<Self>) -> Div {
        let create = kit::tr("settings.components.verge.theme.actions.create", "New Theme");
        kit::row()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .capture_key_down(
                        cx.listener(|this, event, window, cx| this.on_gallery_key(true, event, window, cx)),
                    )
                    .child(Input::new(self.input(InputKey::SchemeFilter)).small().cleanable(true)),
            )
            .child(mark(
                div().flex_shrink_0().child(
                    kit::button("scheme-new", create.clone())
                        .primary()
                        .disabled(!self.loaded || self.theme_busy() || self.scheme_editor.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.edit_scheme(None, window, cx))),
                ),
                &create,
                cx,
            ))
    }

    fn visible_groups(&self, cx: &gpui::App) -> Vec<Group> {
        scheme::groups(&self.draft, &self.input_value(InputKey::SchemeFilter, cx))
    }

    /// The card the keyboard acts on. A filter can hide it, and then the first match takes over.
    fn cursor(&self, groups: &[Group]) -> usize {
        groups
            .iter()
            .flat_map(|group| &group.items)
            .position(|item| item.id == self.scheme_cursor)
            .unwrap_or(0)
    }

    /// Use the scheme under the keyboard cursor.
    pub(super) fn pick_scheme(&mut self, cx: &mut Context<Self>) {
        let groups = self.visible_groups(cx);
        let cursor = self.cursor(&groups);
        if let Some(item) = groups.into_iter().flat_map(|group| group.items).nth(cursor) {
            self.select_scheme(&item.id, cx);
        }
    }

    fn on_gallery_key(&mut self, filter: bool, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys pressed on a button inside a card belong to that button.
        if !filter && !self.scheme_focus.is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        // The filter needs the other keys to edit its text, and reports Enter as an input event.
        if event.keystroke.modifiers.modified() || filter && !matches!(key, "up" | "down") {
            return;
        }
        if matches!(key, "enter" | "space") {
            self.pick_scheme(cx);
        } else {
            let groups = self.visible_groups(cx);
            let Some(index) = scheme::step(&groups, columns(window), self.cursor(&groups), key) else {
                return;
            };
            if let Some(item) = groups.into_iter().flat_map(|group| group.items).nth(index) {
                self.reveal_scheme(item.id);
            }
        }
        cx.notify();
        cx.stop_propagation();
        window.prevent_default();
    }

    fn gallery(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let groups = self.visible_groups(cx);
        let cursor = self.cursor(&groups);
        let columns = columns(window) as u16;
        let empty = groups.is_empty();
        let mut index = 0;
        let mut sections = Vec::with_capacity(groups.len());
        for group in groups {
            let mut cards = Vec::with_capacity(group.items.len());
            for item in group.items {
                cards.push(self.scheme_card(item, index, index == cursor, cx));
                index += 1;
            }
            let wide = group.title.is_none();
            sections.push(
                kit::column()
                    .gap(px(6.))
                    .when_some(group.title, |el, title| el.child(kit::muted(title, cx)))
                    .child(
                        div()
                            .grid()
                            .grid_cols(if wide { 1 } else { columns })
                            .gap(px(8.))
                            .children(cards),
                    ),
            );
        }
        kit::column()
            .id("scheme-gallery")
            .role(Role::ListBox)
            .aria_label(kit::tr(
                "settings.components.verge.basic.fields.themeMode",
                "Color Scheme",
            ))
            .track_focus(&self.scheme_focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.on_gallery_key(false, event, window, cx)))
            .gap(px(14.))
            .when(!self.loaded, |el| el.opacity(0.6))
            .children(sections)
            .when(empty, |el| {
                el.child(kit::muted(
                    kit::tr(
                        "settings.components.verge.theme.messages.noMatch",
                        "No themes match your search",
                    ),
                    cx,
                ))
            })
    }

    fn scheme_card(&self, item: Item, index: usize, cursor: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let accent = theme.primary;
        let selected = self.draft.theme_mode == item.id;
        let hover = theme.foreground.opacity(0.06);
        let card = div()
            .id(("scheme", index))
            .role(Role::ListBoxOption)
            .aria_label(item.name.clone())
            .aria_selected(selected)
            .when(cursor, |el| el.aria_active_descendant())
            .relative()
            .flex()
            .min_w_0()
            .p(px(6.))
            .gap(px(6.))
            .rounded(px(9.))
            .border_2()
            .border_color(if selected { accent } else { theme.border.opacity(0.5) })
            .when(cursor, |el| el.bg(accent.opacity(0.14)))
            .hover(move |style| style.bg(hover))
            .when(self.loaded, |el| el.cursor_pointer())
            .when(cursor, |el| el.child(reveal(&self.scheme_reveal, &self.scroll)));
        let id = item.id.clone();
        let card = card.on_click(cx.listener(move |this, _, _, cx| this.select_scheme(&id, cx)));
        let check = selected.then(|| kit::material("CheckRounded", 18., accent));
        let name = div().flex_1().min_w_0().truncate().child(item.name.clone());
        if item.id == scheme::SYSTEM {
            let half = |id| {
                div()
                    .flex_1()
                    .min_w_0()
                    .child(preview(&scheme::preset_colors(id, &self.draft), 50.))
            };
            return card
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .w(px(180.))
                        .flex_shrink_0()
                        .child(half("light"))
                        .child(half("dark")),
                )
                .child(div().flex_1().min_w_0().child(name).child(kit::muted(
                    kit::tr(
                        "settings.components.verge.theme.messages.systemHint",
                        "Follows the light or dark mode of your system",
                    ),
                    cx,
                )))
                .children(check);
        }
        card.flex_col().child(preview(&item.colors, 58.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .h(px(24.))
                .pl(px(2.))
                .child(name)
                .when(item.custom, |el| {
                    let (edit, delete) = (item.id.clone(), item.id.clone());
                    el.child(
                        self.card_button(
                            format!("scheme-edit-{}", item.id),
                            "EditRounded",
                            format!("{} {}", kit::tr("shared.actions.edit", "Edit"), item.name),
                            cx,
                        )
                        .disabled(!self.loaded || self.theme_busy() || self.scheme_editor.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.edit_scheme(Some(&edit), window, cx);
                        })),
                    )
                    .child(
                        self.card_button(
                            format!("scheme-delete-{}", item.id),
                            "DeleteOutlineRounded",
                            format!("{} {}", kit::tr("shared.actions.delete", "Delete"), item.name),
                            cx,
                        )
                        .disabled(!self.loaded || self.theme_busy())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.confirm_delete(&delete, window, cx);
                        })),
                    )
                })
                .children(check),
        )
    }

    fn card_button(&self, id: String, icon: &str, label: String, cx: &Context<Self>) -> Button {
        Button::new(SharedString::from(id))
            .ghost()
            .xsmall()
            .size(px(24.))
            .p_0()
            .rounded_full()
            .accessibility_label(label.clone())
            .tooltip(label)
            .child(kit::material(icon, 16., cx.theme().foreground.opacity(0.75)))
    }

    fn theme_extras(&self, cx: &Context<Self>) -> Div {
        let pending = self.theme_busy();
        let dirty = self.dirty_inputs.iter().any(|key| key.is_theme());
        let open = self.overrides_open
            || self
                .dirty_inputs
                .iter()
                .any(|key| matches!(key, InputKey::ThemeColor(_)));
        let changed = self.draft.theme_palette != ThemePaletteDraft::default();
        let font_label = kit::tr("settings.components.verge.theme.fields.fontFamily", "Font Family");
        let font = kit::column()
            .gap_1()
            .child(kit::muted(font_label.clone(), cx))
            .child(self.text_input(InputKey::FontFamily, None, None, cx));
        let overrides_label = kit::tr("settings.components.verge.theme.groups.overrides", "Color Overrides");
        let accent = cx.theme().primary;
        let toggle = kit::row()
            .id("theme-overrides")
            .role(Role::Button)
            .aria_expanded(open)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .rounded(px(6.))
            .py(px(4.))
            .focus_visible(move |style| style.bg(accent.opacity(0.16)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overrides_open = !open;
                cx.notify();
            }))
            .child(kit::material(
                if open {
                    "ExpandMoreRounded"
                } else {
                    "ChevronRightRounded"
                },
                20.,
                cx.theme().muted_foreground,
            ))
            .child(overrides_label.clone());
        kit::column()
            .gap(px(12.))
            .pt(px(12.))
            .border_t_1()
            .border_color(cx.theme().border)
            .child(mark(font, &font_label, cx))
            .child(mark(div().child(toggle), &overrides_label, cx))
            .when(open, |el| {
                el.child(kit::muted(
                    kit::tr(
                        "settings.components.verge.theme.messages.overrideHint",
                        "Applies to System, Rosé Pine, Rosé Pine Dawn and Rosé Pine Moon. Other themes keep their own colors.",
                    ),
                    cx,
                ))
                .child(kit::muted(
                    kit::tr(
                        "settings.components.verge.theme.messages.colorHint",
                        "Leave a field empty to use the default color. Use #RGB, #RRGGBB or #RRGGBBAA.",
                    ),
                    cx,
                ))
                .child(self.override_fields(cx))
            })
            .when_some(self.theme_error.clone(), |el, err| el.child(field_error(err, cx)))
            .when(dirty || changed, |el| {
                el.child(
                    kit::row()
                        .flex_wrap()
                        .justify_end()
                        .when(changed, |row| {
                            row.child(
                                kit::button(
                                    "theme-reset",
                                    kit::tr("shared.actions.resetToDefault", "Reset to Default"),
                                )
                                .ghost()
                                .disabled(!self.loaded || pending)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_theme_palette(ThemePaletteDraft::default(), cx);
                                })),
                            )
                        })
                        .when(dirty, |row| {
                            row.child(
                                kit::button("theme-revert", kit::tr("shared.actions.cancel", "Cancel"))
                                    .ghost()
                                    .disabled(pending)
                                    .on_click(cx.listener(|this, _, window, cx| this.revert_theme_inputs(window, cx))),
                            )
                            .child(
                                kit::button("theme-save", kit::tr("shared.actions.save", "Save"))
                                    .primary()
                                    .loading(pending)
                                    .disabled(!self.loaded || pending)
                                    .on_click(cx.listener(|this, _, _, cx| this.save_theme(cx))),
                            )
                        }),
                )
            })
    }

    fn override_fields(&self, cx: &Context<Self>) -> Div {
        let defaults = scheme::override_defaults(&self.draft.theme_mode, cx.theme().is_dark());
        let fields = THEME_COLOR_DEFS.iter().enumerate().map(|(index, def)| {
            let key = InputKey::ThemeColor(index as u8);
            let raw = self.input_value(key, cx);
            let color = if raw.trim().is_empty() {
                Some(rgb(defaults[scheme::FIRST_OVERRIDE + index]).into())
            } else {
                parse_hex_color(&raw)
            };
            let swatch = div()
                .size(px(22.))
                .flex_shrink_0()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().border)
                .when_some(color, |el, color| el.bg(color));
            let label = kit::tr(def.label_key, def.fallback);
            let field = kit::column()
                .gap_1()
                .w(px(166.))
                .child(kit::muted(label.clone(), cx))
                .child(
                    kit::row()
                        .child(swatch)
                        .child(div().flex_1().min_w_0().child(self.text_input(key, None, None, cx))),
                );
            mark(field, &label, cx)
        });
        div().flex().flex_wrap().gap_3().children(fields)
    }
}

/// Scrolls the card it is placed in into view once after `flag` was set.
fn reveal(flag: &Rc<Cell<bool>>, scroll: &ScrollHandle) -> impl IntoElement + use<> {
    let flag = Rc::clone(flag);
    let scroll = scroll.clone();
    canvas(
        move |bounds, window, _| {
            if !flag.replace(false) {
                return;
            }
            window.on_next_frame(move |window, _| {
                const MARGIN: f32 = 24.;
                let view = scroll.bounds();
                let shift = if bounds.top() < view.top() {
                    view.top() - bounds.top() + px(MARGIN)
                } else if bounds.bottom() > view.bottom() {
                    view.bottom() - bounds.bottom() - px(MARGIN)
                } else {
                    return;
                };
                scroll.set_offset(point(px(0.), (scroll.offset().y + shift).min(px(0.))));
                window.refresh();
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}
