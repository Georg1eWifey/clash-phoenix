use crate::ui::locale::t;
use crate::ui::style;
use gpui::{
    ClipboardItem, Context, Div, FontWeight, HighlightStyle, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::Button;
use gpui_component::input::Editor;
use gpui_component::{ActiveTheme as _, Disableable as _};

use super::dialogs;
use super::session::Document;
use super::{ActiveView, ProfilesPage};
use crate::feat;
use crate::ui::kit;
use crate::utils::tmpl;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum EditorTarget {
    ProfileFile { uid: String },
    ProfileMerge { uid: String },
    ProfileScript { uid: String },
    GlobalMerge,
    GlobalScript,
    RuntimeYaml,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EnhanceStage {
    GlobalMerge,
    GlobalScript,
    ProfileMerge,
    ProfileScript,
}

impl EditorTarget {
    pub(super) const fn language(&self) -> &'static str {
        match self {
            Self::ProfileScript { .. } | Self::GlobalScript => "javascript",
            Self::ProfileFile { .. } | Self::ProfileMerge { .. } | Self::GlobalMerge | Self::RuntimeYaml => "yaml",
        }
    }

    pub(super) const fn language_badge(&self) -> &'static str {
        match self {
            Self::ProfileScript { .. } | Self::GlobalScript => "JS",
            Self::ProfileFile { .. } | Self::ProfileMerge { .. } | Self::GlobalMerge | Self::RuntimeYaml => "YAML",
        }
    }

    pub(super) const fn is_read_only(&self) -> bool {
        matches!(self, Self::RuntimeYaml)
    }

    pub(super) const fn is_script(&self) -> bool {
        matches!(self, Self::ProfileScript { .. } | Self::GlobalScript)
    }

    pub(super) const fn is_global(&self) -> bool {
        matches!(self, Self::GlobalMerge | Self::GlobalScript)
    }

    pub(super) const fn enhance_stage(&self) -> Option<EnhanceStage> {
        match self {
            Self::GlobalMerge => Some(EnhanceStage::GlobalMerge),
            Self::GlobalScript => Some(EnhanceStage::GlobalScript),
            Self::ProfileMerge { .. } => Some(EnhanceStage::ProfileMerge),
            Self::ProfileScript { .. } => Some(EnhanceStage::ProfileScript),
            Self::ProfileFile { .. } | Self::RuntimeYaml => None,
        }
    }

    pub(super) const fn uid(&self) -> Option<&str> {
        match self {
            Self::ProfileFile { uid, .. } | Self::ProfileMerge { uid, .. } | Self::ProfileScript { uid, .. } => {
                Some(uid.as_str())
            }
            Self::GlobalMerge => Some("Merge"),
            Self::GlobalScript => Some("Script"),
            Self::RuntimeYaml => None,
        }
    }

    pub(super) fn title(&self) -> gpui::SharedString {
        match self {
            Self::ProfileFile { .. } => t!("profiles.components.menu.editFile"),
            Self::ProfileMerge { .. } => t!("profiles.components.menu.extendConfig"),
            Self::ProfileScript { .. } => t!("profiles.components.menu.extendScript"),
            Self::GlobalMerge => t!("profiles.components.more.global.merge"),
            Self::GlobalScript => t!("profiles.components.more.global.script"),
            Self::RuntimeYaml => t!("settings.components.verge.advanced.fields.runtimeConfig"),
        }
    }
}

pub(super) struct CodeEditorState {
    pub(super) doc: Document,
    pub(super) target: EditorTarget,
    pub(super) hint_expanded: bool,
}

impl CodeEditorState {
    /// Whether the text can be edited and saved right now.
    fn editable(&self) -> bool {
        self.doc.ready() && !self.target.is_read_only()
    }
}

impl ProfilesPage {
    pub(super) fn open_code_editor(&mut self, target: EditorTarget, window: &mut Window, cx: &mut Context<Self>) {
        let language = target.language();
        let hint_expanded = window.viewport_size().height >= px(640.);

        self.active_view = ActiveView::CodeEditor(Box::new(CodeEditorState {
            doc: Document::new(language, window, cx),
            target,
            hint_expanded,
        }));
        self.reload_code_editor(cx);
    }
    fn reload_code_editor(&mut self, cx: &mut Context<Self>) {
        let ActiveView::CodeEditor(ed) = &mut self.active_view else {
            return;
        };
        let target = ed.target.clone();
        ed.doc.load(
            cx,
            async move {
                let text = match target {
                    EditorTarget::RuntimeYaml => feat::runtime_yaml().await?,
                    other => {
                        let uid = other.uid().ok_or_else(|| anyhow::anyhow!("missing profile uid"))?;
                        feat::read_profile_file(uid).await?
                    }
                };
                Ok(text)
            },
            |_, text| text,
        );
    }
    pub(super) fn reset_script_to_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let ActiveView::CodeEditor(ed) = &mut self.active_view
            && ed.target.is_script()
            && ed.editable()
        {
            ed.doc
                .editor
                .update(cx, |state, cx| state.replace_all(tmpl::ITEM_SCRIPT, window, cx));
            ed.doc.track_text(tmpl::ITEM_SCRIPT);
            ed.doc.session.clear_feedback();
            cx.notify();
        }
    }

    pub(super) fn paste_into_code_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if let ActiveView::CodeEditor(ed) = &mut self.active_view
            && ed.editable()
        {
            ed.doc.editor.update(cx, |state, cx| {
                state.insert(text, window, cx);
                state.focus(window, cx);
            });
            cx.notify();
        }
    }

    fn copy_code_editor(&self, cx: &Context<Self>) {
        let ActiveView::CodeEditor(ed) = &self.active_view else {
            return;
        };
        if ed.doc.session.load.busy() || !ed.doc.loaded() {
            return;
        }
        let value = ed.doc.editor.read(cx).value().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        kit::notice(t!("shared.feedback.notifications.common.copySuccess").to_string());
    }

    fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::CodeEditor(ed) = &mut self.active_view else {
            return;
        };
        if !ed.editable() {
            return;
        }
        let value = ed.doc.editor.read(cx).value();
        let result = if ed.target.is_script() {
            super::format::indent_javascript(&value)
        } else {
            super::format::format_yaml(&value)
        };
        match result {
            Ok(formatted) if formatted != value.as_ref() => {
                ed.doc.editor.update(cx, |state, cx| {
                    state.replace_all(formatted, window, cx);
                    state.focus(window, cx);
                });
            }
            Ok(_) => {}
            Err(error) => kit::error(error),
        }
    }
}

fn render_enhance_hint_banner(stage: EnhanceStage, expanded: bool, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let stage_desc = match stage {
        EnhanceStage::GlobalMerge => t!("profiles.modals.editor.enhance.globalMerge"),
        EnhanceStage::GlobalScript => t!("profiles.modals.editor.enhance.globalScript"),
        EnhanceStage::ProfileMerge => t!("profiles.modals.editor.enhance.profileMerge"),
        EnhanceStage::ProfileScript => t!("profiles.modals.editor.enhance.profileScript"),
    };

    let active = match stage {
        EnhanceStage::GlobalMerge => "globalMerge",
        EnhanceStage::GlobalScript => "globalScript",
        EnhanceStage::ProfileMerge => "profileMerge",
        EnhanceStage::ProfileScript => "profileScript",
    };
    let order = t!("profiles.modals.editor.enhance.order");
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut start = None;
    for segment in order.split('<') {
        let Some((tag, content)) = segment.split_once('>') else {
            text.push_str(segment);
            continue;
        };
        if tag == active {
            start = Some(text.len());
        } else if tag.strip_prefix('/') == Some(active)
            && let Some(from) = start.take()
        {
            highlights.push((
                from..text.len(),
                HighlightStyle {
                    color: Some(theme.primary_foreground),
                    background_color: Some(theme.primary),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
        text.push_str(content);
    }

    let toggle_icon = if expanded {
        "ExpandLessRounded"
    } else {
        "ExpandMoreRounded"
    };
    let toggle_label = if expanded {
        t!("shared.actions.hideDetails")
    } else {
        t!("shared.actions.showDetails")
    };

    kit::column()
        .gap(px(6.))
        .mb(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(style::RADIUS_MD))
        .bg(theme.info.opacity(0.09))
        .border_1()
        .border_color(theme.info.opacity(0.24))
        .flex_shrink_0()
        .child(
            kit::row()
                .id("enhance-hint-toggle")
                .gap(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if let ActiveView::CodeEditor(ed) = &mut this.active_view {
                        ed.hint_expanded = !ed.hint_expanded;
                        cx.notify();
                    }
                }))
                .child(kit::material("InfoOutlined", 17., theme.info))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(theme.foreground)
                        .when(!expanded, |d| d.truncate())
                        .child(StyledText::new(text).with_highlights(highlights)),
                )
                .child(
                    kit::icon_button(
                        "enhance-hint-chevron",
                        kit::ButtonIcon::Compact(toggle_icon, theme.info),
                        toggle_label,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let ActiveView::CodeEditor(ed) = &mut this.active_view {
                            ed.hint_expanded = !ed.hint_expanded;
                            cx.notify();
                        }
                    })),
                ),
        )
        .when(expanded, |col| {
            col.child(
                kit::column()
                    .gap(px(4.))
                    .pl(px(25.))
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(theme.muted_foreground)
                    .child(stage_desc)
                    .child(t!("profiles.modals.editor.enhance.settingsPriority")),
            )
        })
}

pub(super) fn render_code_editor(state: &CodeEditorState, window: &Window, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let read_only = state.target.is_read_only();
    let maximized = window.is_maximized();
    let locked = !state.editable();

    let badges = kit::row()
        .gap(px(6.))
        .flex_shrink_0()
        .child(
            div()
                .px(px(7.))
                .h(px(22.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .bg(theme.muted)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(state.target.language_badge()),
        )
        .when(read_only, |row| {
            row.child(
                div()
                    .px(px(7.))
                    .h(px(22.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .bg(theme.info.opacity(0.14))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.info)
                    .child(t!("shared.labels.readOnly")),
            )
        })
        .when(state.doc.session.dirty && !read_only, |row| {
            row.child(dialogs::unsaved_badge(cx))
        });

    let header = dialogs::header_with_extra(state.target.title(), badges, !state.doc.session.save.busy(), cx);
    let mut content = kit::column()
        .gap_0()
        .flex_1()
        .min_h_0()
        .px(px(16.))
        .pt(px(12.))
        .pb(px(12.));

    if let Some(stage) = state.target.enhance_stage() {
        content = content.child(render_enhance_hint_banner(stage, state.hint_expanded, cx));
    }

    if let Some(error) = &state.doc.session.error {
        let retry = (!state.doc.loaded()).then(|| {
            kit::icon_button(
                "code-editor-reload",
                kit::ButtonIcon::Compact("RefreshRounded", theme.danger),
                t!("shared.actions.retry"),
                cx,
            )
            .disabled(state.doc.session.load.busy())
            .on_click(cx.listener(|this, _, _, cx| this.reload_code_editor(cx)))
        });
        content = content.child(dialogs::error_banner(error, retry, cx).mb(px(10.)));
    }

    content = content.child(if state.doc.session.load.busy() {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(theme.border)
            .child(kit::spinner(theme.foreground))
    } else {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                Editor::new(&state.doc.editor)
                    .bordered(false)
                    .readonly(locked)
                    .size_full()
                    .text_size(px(13.5)),
            )
    });

    let mut tools = kit::row().gap(px(4.)).flex_1().min_w(px(104.));
    if read_only {
        tools = tools.child(
            kit::icon_button(
                "code-editor-copy",
                kit::ButtonIcon::Regular("ContentCopyRounded", theme.foreground),
                t!("shared.actions.copy"),
                cx,
            )
            .disabled(state.doc.session.load.busy() || !state.doc.loaded())
            .on_click(cx.listener(|this, _, _, cx| this.copy_code_editor(cx))),
        );
    } else {
        tools = tools
            .child(
                kit::icon_button(
                    "code-editor-paste",
                    kit::ButtonIcon::Regular("ContentPasteRounded", theme.foreground),
                    t!("profiles.page.importForm.actions.paste"),
                    cx,
                )
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.paste_into_code_editor(window, cx);
                })),
            )
            .child(
                kit::icon_button(
                    "code-editor-format",
                    kit::ButtonIcon::Regular("FormatPaintRounded", theme.foreground),
                    t!("profiles.modals.editor.actions.format"),
                    cx,
                )
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| this.format_document(window, cx))),
            );
    }
    tools = tools.child(
        kit::icon_button(
            "code-editor-maximize",
            kit::ButtonIcon::Regular(
                if maximized {
                    "CloseFullscreenRounded"
                } else {
                    "OpenInFullRounded"
                },
                theme.foreground,
            ),
            if maximized {
                t!("shared.window.minimize")
            } else {
                t!("shared.window.maximize")
            },
            cx,
        )
        .on_click(|_, window, _| window.zoom_window()),
    );

    let mut actions = dialogs::actions(cx).child(tools);
    if state.target == EditorTarget::GlobalScript {
        let reset = t!("shared.actions.resetToDefault");
        actions = actions.child(
            Button::new("code-editor-reset")
                .outline()
                .h(px(34.))
                .px(px(12.))
                .rounded(px(style::RADIUS_MD))
                .disabled(locked)
                .border_color(theme.warning.opacity(0.45))
                .text_color(theme.warning)
                .accessibility_label(reset.clone())
                .child(
                    kit::row()
                        .gap(px(6.))
                        .child(kit::material("RestartAltRounded", 17., theme.warning))
                        .child(
                            div()
                                .text_size(px(style::TEXT_MD))
                                .font_weight(FontWeight::MEDIUM)
                                .child(reset),
                        ),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reset_script_to_default(window, cx);
                })),
        );
    }

    let close = if read_only {
        t!("shared.actions.close")
    } else {
        t!("shared.actions.cancel")
    };
    actions = actions.child(
        dialogs::outline_button("code-editor-cancel", close, cx)
            .disabled(state.doc.session.save.busy())
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
    );
    if !read_only {
        actions = actions.child(
            dialogs::primary_button("code-editor-save", t!("shared.actions.save"))
                .disabled(locked || !state.doc.session.dirty)
                .when(state.doc.session.save.busy(), kit::loading_button)
                .on_click(cx.listener(|this, _, _, cx| this.save_active_dialog(cx))),
        );
    }

    dialogs::editor_surface(cx)
        .child(header)
        .when(state.doc.session.confirm_discard, |root| {
            root.child(dialogs::confirm_discard(cx))
        })
        .child(content)
        .child(actions)
}
