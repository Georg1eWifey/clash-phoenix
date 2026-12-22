//! Creating and changing the user's own schemes.

use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, ParentElement as _, Role, StatefulInteractiveElement as _,
    Styled as _, Toggled, Window, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, button::ButtonVariants as _, input::Input,
    select::Select,
};

use super::{
    super::{
        Preferences, Section,
        fields::InputKey,
        model::{SelectOption, format_template},
        widgets::{control, field_error, mono},
    },
    compact, preview,
    scheme::{self, Colors, Hsv, PRIMARY},
};
use crate::{
    config::{ColorScheme, IVerge},
    ui::kit,
};

/// An unsaved scheme. It outlives the dialog, so closing that by accident loses nothing.
pub(in crate::ui::preferences) struct SchemeEditor {
    /// Fixed when editing starts: saving again after a failure must not add a second scheme.
    id: String,
    is_new: bool,
    original: (String, Colors),
    colors: Colors,
    slot: usize,
    color: Hsv,
    hex_invalid: bool,
    error: Option<String>,
    /// Hidden while the gallery shows, which offers to return here.
    pub(super) open: bool,
}

impl SchemeEditor {
    fn new(id: String, is_new: bool, name: String, colors: Colors) -> Self {
        Self {
            id,
            is_new,
            original: (name, colors),
            colors,
            slot: PRIMARY,
            color: Hsv::from_rgb(colors[PRIMARY]),
            hex_invalid: false,
            error: None,
            open: true,
        }
    }
}

impl Preferences {
    pub(super) fn scheme_dirty(&self, cx: &gpui::App) -> bool {
        self.scheme_editor.as_ref().is_some_and(|editor| {
            editor.hex_invalid
                || editor.colors != editor.original.1
                || self.input_value(InputKey::SchemeName, cx).trim() != editor.original.0
        })
    }

    /// Start a scheme from the one in use, or change one of the user's own.
    pub(super) fn edit_scheme(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded || self.theme_busy() || self.scheme_editor.is_some() {
            return;
        }
        let items = scheme::items(&self.draft);
        let source = id.unwrap_or_else(|| match self.draft.theme_mode.as_str() {
            scheme::SYSTEM => scheme::system_id(cx.theme().is_dark()),
            mode => mode,
        });
        let Some(item) = items.iter().find(|item| item.id == source) else {
            return;
        };
        let editor = match id {
            Some(id) => SchemeEditor::new(id.to_owned(), false, item.name.clone(), item.colors),
            None => {
                let options = items
                    .iter()
                    .map(|item| SelectOption::new(item.id.clone(), item.name.clone()))
                    .collect();
                self.scheme_base.update(cx, |select, cx| {
                    select.set_items(options, window, cx);
                    select.set_selected_value(&item.id, window, cx);
                });
                SchemeEditor::new(
                    format!("{}{}", ColorScheme::ID_PREFIX, nanoid::nanoid!()),
                    true,
                    scheme::copy_name(&item.name, &items),
                    item.colors,
                )
            }
        };
        self.set_input(InputKey::SchemeName, editor.original.0.clone(), window, cx);
        // A filter left behind could hide the scheme once it is saved.
        self.set_input(InputKey::SchemeFilter, String::new(), window, cx);
        self.scheme_editor = Some(editor);
        self.select_slot(PRIMARY, window, cx);
        self.show_top();
        self.focus_input(InputKey::SchemeName, window, cx);
    }

    /// Take every colour of another scheme. A name the user typed stays.
    pub(in crate::ui::preferences) fn start_from(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_busy() {
            return;
        }
        let items = scheme::items(&self.draft);
        let name = self.input_value(InputKey::SchemeName, cx);
        let (Some(editor), Some(item)) = (&mut self.scheme_editor, items.iter().find(|item| item.id == id)) else {
            return;
        };
        let suggested = scheme::copy_name(&item.name, &items);
        let renamed = name.trim() != editor.original.0;
        editor.original = (suggested.clone(), item.colors);
        editor.colors = item.colors;
        let slot = editor.slot;
        if !renamed {
            self.set_input(InputKey::SchemeName, suggested, window, cx);
        }
        self.select_slot(slot, window, cx);
    }

    fn select_slot(&mut self, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.scheme_editor else {
            return;
        };
        editor.slot = slot;
        editor.color = Hsv::from_rgb(editor.colors[slot]);
        editor.hex_invalid = false;
        editor.error = None;
        let hex = scheme::format_hex(editor.colors[slot]);
        self.set_input(InputKey::SchemeHex, hex, window, cx);
        cx.notify();
    }

    /// Change the selected colour with the visual control. Returns whether `change` applied.
    pub(super) fn edit_color(
        &mut self,
        change: impl FnOnce(Hsv) -> Option<Hsv>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.theme_busy() {
            return false;
        }
        let Some(editor) = &mut self.scheme_editor else {
            return false;
        };
        let Some(color) = change(editor.color) else {
            return false;
        };
        let value = color.to_rgb();
        editor.color = color;
        editor.colors[editor.slot] = value;
        editor.hex_invalid = false;
        editor.error = None;
        self.set_input(InputKey::SchemeHex, scheme::format_hex(value), window, cx);
        cx.notify();
        true
    }

    pub(in crate::ui::preferences) fn on_scheme_input(&mut self, key: InputKey, raw: &str) {
        let Some(editor) = &mut self.scheme_editor else {
            return;
        };
        editor.error = None;
        if key == InputKey::SchemeHex {
            let color = scheme::parse_hex(raw);
            editor.hex_invalid = color.is_none();
            if let Some(color) = color {
                editor.colors[editor.slot] = color;
                editor.color = editor.color.follow(color);
            }
        }
    }

    /// Return to the gallery, which keeps offering changes that were not saved.
    fn leave_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scheme_dirty(cx) {
            if let Some(editor) = &mut self.scheme_editor {
                editor.open = false;
            }
        } else {
            self.scheme_editor = None;
        }
        self.show_gallery(window, cx);
    }

    fn discard_scheme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scheme_editor = None;
        self.show_gallery(window, cx);
    }

    fn show_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_top();
        self.reveal_scheme(self.draft.theme_mode.clone());
        self.focus_input(InputKey::SchemeFilter, window, cx);
        cx.notify();
    }

    /// Another settings dialog can be open by the time a save completes. Leave its focus and scroll alone.
    fn show_saved(&mut self, id: String) {
        if self.section == Section::Theme {
            self.show_top();
            self.reveal_scheme(id);
            self.focus_next = Some(InputKey::SchemeFilter);
        }
    }

    pub(in crate::ui::preferences) fn save_scheme(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.theme_busy() {
            return;
        }
        let name = self.input_value(InputKey::SchemeName, cx).trim().to_owned();
        let Some(editor) = &mut self.scheme_editor else {
            return;
        };
        if name.is_empty() {
            editor.error = Some(kit::tr("tests.modals.test.errors.nameRequired", "Enter a name"));
            return cx.notify();
        }
        // The hex field already explains itself.
        if editor.hex_invalid {
            return cx.notify();
        }
        editor.error = None;
        let id = editor.id.clone();
        let saved = ColorScheme {
            id: id.clone(),
            name,
            dark: scheme::is_dark(&editor.colors),
            colors: editor.colors,
        };
        scheme::upsert(&mut self.draft.custom_schemes, saved);
        self.draft.theme_mode.clone_from(&id);
        let payload = IVerge {
            theme_mode: Some(id.as_str().into()),
            theme_setting: Some(self.draft.theme_setting()),
            ..IVerge::default()
        };
        self.commit_theme(
            payload,
            |this, error, _| match error {
                None => {
                    this.scheme_editor = None;
                    this.show_saved(id);
                }
                Some(error) => {
                    if let Some(editor) = &mut this.scheme_editor {
                        editor.error = Some(error);
                    }
                }
            },
            cx,
        );
    }

    pub(super) fn confirm_delete(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scheme) = self.draft.custom_schemes.iter().find(|scheme| scheme.id == id) else {
            return;
        };
        let question = format_template(
            &kit::tr(
                "settings.components.verge.theme.messages.confirmDelete",
                "Delete \"{{name}}\"? This cannot be undone.",
            ),
            &[("{{name}}", &scheme.name)],
        );
        let view = cx.weak_entity();
        let id = scheme.id.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            let id = id.clone();
            dialog
                .centered()
                .entrance(gpui_component::dialog::DialogEntrance::Fade)
                .width(px(400.))
                .show_cancel(true)
                .title(kit::tr("shared.actions.delete", "Delete"))
                .description(question.clone())
                .ok_text(kit::tr("shared.actions.delete", "Delete"))
                .cancel_text(kit::tr("shared.actions.cancel", "Cancel"))
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.delete_scheme(&id, cx));
                    true
                })
        });
    }

    fn delete_scheme(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.loaded || self.theme_busy() {
            return;
        }
        let schemes = &mut self.draft.custom_schemes;
        let Some(index) = schemes.iter().position(|scheme| scheme.id == id) else {
            return;
        };
        let removed = schemes.remove(index);
        // Losing the scheme in use must not switch between light and dark.
        let fallback = (self.draft.theme_mode == removed.id).then(|| scheme::system_id(removed.dark));
        if let Some(fallback) = fallback {
            fallback.clone_into(&mut self.draft.theme_mode);
        }
        let payload = IVerge {
            theme_mode: fallback.map(Into::into),
            theme_setting: Some(self.draft.theme_setting()),
            ..IVerge::default()
        };
        self.commit_theme(
            payload,
            move |this, error, _| {
                if error.is_none() {
                    if this
                        .scheme_editor
                        .as_ref()
                        .is_some_and(|editor| editor.id == removed.id)
                    {
                        this.scheme_editor = None;
                    }
                    this.show_saved(this.draft.theme_mode.clone());
                }
            },
            cx,
        );
    }

    // MARK: Views

    /// The unsaved scheme, offered above the gallery.
    pub(super) fn draft_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let editor = self.scheme_editor.as_ref()?;
        let accent = cx.theme().primary;
        Some(
            kit::row()
                .flex_wrap()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(accent.opacity(0.1))
                .child(div().w(px(52.)).flex_shrink_0().child(preview(&editor.colors, 30.)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(120.))
                        .child(
                            div()
                                .truncate()
                                .child(self.input_value(InputKey::SchemeName, cx).trim().to_owned()),
                        )
                        .child(kit::muted(kit::tr("shared.statuses.unsaved", "Unsaved changes"), cx)),
                )
                .child(
                    kit::button("scheme-discard", kit::tr("shared.actions.discard", "Discard"))
                        .ghost()
                        .disabled(self.theme_busy())
                        .on_click(cx.listener(|this, _, window, cx| this.discard_scheme(window, cx))),
                )
                .child(
                    kit::button("scheme-resume", kit::tr("shared.actions.edit", "Edit"))
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(editor) = &mut this.scheme_editor {
                                editor.open = true;
                            }
                            this.show_top();
                            this.focus_input(InputKey::SchemeName, window, cx);
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn editor_header(&self, editor: &SchemeEditor, cx: &Context<Self>) -> Div {
        let title = if editor.is_new {
            kit::tr("settings.components.verge.theme.actions.create", "New Theme")
        } else {
            kit::tr("settings.components.verge.theme.actions.edit", "Edit Theme")
        };
        kit::row()
            .child(
                kit::icon_button(
                    "scheme-back",
                    "ArrowBack",
                    kit::tr("settings.components.verge.theme.actions.back", "Back to themes"),
                    cx,
                )
                .disabled(self.theme_busy())
                .on_click(cx.listener(|this, _, window, cx| this.leave_editor(window, cx))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
    }

    pub(super) fn editor_footer(&self, editor: &SchemeEditor, cx: &Context<Self>) -> Div {
        let busy = self.theme_busy();
        let id = editor.id.clone();
        kit::row()
            .pt(px(8.))
            .border_t_1()
            .border_color(cx.theme().border)
            .when(!editor.is_new, |row| {
                row.child(
                    kit::button("scheme-delete", kit::tr("shared.actions.delete", "Delete"))
                        .danger()
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| this.confirm_delete(&id, window, cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(editor.error.clone(), |el, error| el.child(field_error(error, cx))),
            )
            .child(
                kit::button("scheme-cancel", kit::tr("shared.actions.cancel", "Cancel"))
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.discard_scheme(window, cx))),
            )
            .child(
                kit::button("scheme-save", kit::tr("shared.actions.save", "Save"))
                    .primary()
                    .loading(busy)
                    .disabled(busy || !self.loaded || editor.hex_invalid)
                    .on_click(cx.listener(|this, _, _, cx| this.save_scheme(cx))),
            )
    }

    pub(super) fn editor_body(&self, editor: &SchemeEditor, window: &Window, cx: &Context<Self>) -> Div {
        let busy = self.theme_busy();
        let compact = compact(window);
        let field = |label: String, input: Div| {
            kit::column()
                .gap_1()
                .flex_1()
                .min_w(px(170.))
                .child(kit::muted(label, cx))
                .child(input)
        };
        let input = |key: InputKey| div().w_full().child(Input::new(self.input(key)).small().disabled(busy));
        let names = kit::row()
            .items_start()
            .flex_wrap()
            .gap(px(12.))
            .child(field(
                kit::tr("shared.labels.name", "Name"),
                input(InputKey::SchemeName),
            ))
            .when(editor.is_new, |row| {
                row.child(field(
                    kit::tr("settings.components.verge.theme.fields.startFrom", "Start from"),
                    div().w_full().child(
                        Select::new(&self.scheme_base)
                            .small()
                            .disabled(busy)
                            .menu_max_h(px(240.)),
                    ),
                ))
            });
        let slots = (0..editor.colors.len()).map(|slot| self.slot(editor, slot, compact, cx));
        let slots = if compact {
            kit::row().flex_wrap().gap(px(6.)).children(slots)
        } else {
            kit::column().gap(px(2.)).w(px(250.)).flex_shrink_0().children(slots)
        };
        let hex = kit::row()
            .child(
                div()
                    .size(px(26.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(rgb(editor.colors[editor.slot])),
            )
            .child(control(
                110.,
                Input::new(self.input(InputKey::SchemeHex)).small().disabled(busy),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(scheme::slot_label(editor.slot)),
            );
        let controls = kit::column()
            .gap(px(12.))
            .flex_1()
            .min_w_0()
            .child(hex)
            .when(editor.hex_invalid, |el| {
                el.child(field_error(
                    kit::tr(
                        "settings.components.verge.theme.messages.invalidHex",
                        "Use #RGB or #RRGGBB",
                    ),
                    cx,
                ))
            })
            .child(self.color_control(editor.color, !busy, cx))
            .child(preview(&editor.colors, 74.))
            .when(!scheme::is_legible(&editor.colors), |el| {
                el.child(div().text_size(px(12.)).text_color(cx.theme().warning).child(kit::tr(
                    "settings.components.verge.theme.messages.lowContrast",
                    "Text may be hard to read on these backgrounds",
                )))
            });
        kit::column().gap(px(14.)).py(px(4.)).child(names).child(
            div()
                .flex()
                .gap(px(16.))
                .when(compact, |el| el.flex_col().gap(px(12.)))
                .child(slots)
                .child(controls),
        )
    }

    fn slot(&self, editor: &SchemeEditor, slot: usize, compact: bool, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let label = scheme::slot_label(slot);
        let hex = scheme::format_hex(editor.colors[slot]);
        let selected = editor.slot == slot;
        let accent = cx.theme().primary;
        let hover = cx.theme().foreground.opacity(0.06);
        let swatch = div()
            .size(px(22.))
            .flex_shrink_0()
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().foreground.opacity(0.25))
            .bg(rgb(editor.colors[slot]));
        kit::row()
            .id(("scheme-slot", slot))
            .role(Role::RadioButton)
            .aria_label(format!("{label} {hex}"))
            .aria_toggled(if selected { Toggled::True } else { Toggled::False })
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .rounded(px(8.))
            .border_1()
            .border_color(if selected { accent } else { gpui::transparent_black() })
            .p(px(4.))
            .when(selected, |el| el.bg(accent.opacity(0.12)))
            .hover(move |style| style.bg(hover))
            .focus_visible(move |style| style.border_color(accent).bg(accent.opacity(0.2)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.theme_busy() {
                    this.select_slot(slot, window, cx);
                }
            }))
            .child(swatch)
            .map(|el| {
                if compact {
                    let label = label.clone();
                    el.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx))
                } else {
                    el.w_full()
                        .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                        .child(mono(hex.clone(), cx).text_color(cx.theme().muted_foreground))
                }
            })
    }
}
