use gpui::{
    AppContext as _, ClipboardItem, Context, Div, Entity, FontWeight, HighlightStyle, InteractiveElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::Button;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::spinner::Spinner;
use gpui_component::{ActiveTheme as _, Disableable as _};

use super::actions::notify_saved;
use super::dialogs;
use super::format::describe_failure;
use super::{ActiveView, ProfilesPage};
use crate::cmd;
use crate::core::validate::{ValidationErrorKind, ValidationOutcome};
use crate::ui::kit::{self, tr};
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

    pub(super) fn title(&self) -> String {
        match self {
            Self::ProfileFile { .. } => tr("profiles.components.menu.editFile", "Edit File"),
            Self::ProfileMerge { .. } => tr("profiles.components.menu.extendConfig", "Extend Config"),
            Self::ProfileScript { .. } => tr("profiles.components.menu.extendScript", "Extend Script"),
            Self::GlobalMerge => tr("profiles.components.more.global.merge", "Global Extend Config"),
            Self::GlobalScript => tr("profiles.components.more.global.script", "Global Extend Script"),
            Self::RuntimeYaml => tr(
                "settings.components.verge.advanced.fields.runtimeConfig",
                "Runtime Config",
            ),
        }
    }
}

pub(super) struct CodeEditorState {
    pub(super) session_id: u64,
    pub(super) target: EditorTarget,
    pub(super) loading: bool,
    /// False until the file was read. Saving before that would replace it with an empty draft.
    loaded: bool,
    pub(super) saving: bool,
    pub(super) dirty: bool,
    pub(super) hint_expanded: bool,
    pub(super) saved_text: String,
    pub(super) pending_load_text: Option<String>,
    pub(super) pending_focus: bool,
    pub(super) error_banner: Option<String>,
    pub(super) confirm_discard: bool,
    pub(super) editor: Entity<EditorState>,
    pub(super) _subscription: Subscription,
}

struct SavedDocument {
    on_disk: bool,
    error: Option<String>,
    discarded: Option<String>,
}

impl SavedDocument {
    fn failed(error: &anyhow::Error) -> Self {
        Self {
            on_disk: false,
            error: Some(describe_failure(error)),
            discarded: None,
        }
    }
}

/// `previous` is the last good text of a global extension. Saving one only checks the file itself,
/// so when the profile rejects the result, the old text is written back. Without that, every
/// later profile change would fail on a file the editor reported as unsaved.
async fn save_document(uid: String, content: String, previous: Option<String>) -> SavedDocument {
    let outcome = match cmd::save_profile_file(uid.clone(), Some(content)).await {
        Ok(outcome) => outcome,
        Err(err) => return SavedDocument::failed(&err.into()),
    };
    if !outcome.is_valid() {
        return SavedDocument {
            on_disk: false,
            error: Some(outcome.to_string()),
            discarded: None,
        };
    }
    let Some(previous) = previous else {
        return SavedDocument {
            on_disk: true,
            error: None,
            discarded: cmd::take_discarded_keys_notice(),
        };
    };
    let error = match cmd::enhance_profiles().await {
        Ok(ValidationOutcome::Valid) => {
            return SavedDocument {
                on_disk: true,
                error: None,
                discarded: cmd::take_discarded_keys_notice(),
            };
        }
        Ok(outcome) if rejects_content(&outcome) => {
            let restored = matches!(
                cmd::save_profile_file(uid, Some(previous)).await,
                Ok(ValidationOutcome::Valid)
            );
            return SavedDocument {
                on_disk: !restored,
                error: Some(outcome.to_string()),
                discarded: None,
            };
        }
        Ok(outcome) => outcome.to_string(),
        Err(err) => describe_failure(&err.into()),
    };
    SavedDocument {
        on_disk: true,
        error: Some(
            tr(
                "profiles.modals.editor.errors.savedNotApplied",
                "Saved, but not applied yet: {{message}}",
            )
            .replace("{{message}}", &error),
        ),
        discarded: None,
    }
}

/// A stopped or busy core, or a blocked validator, says nothing about the text that was saved.
const fn rejects_content(outcome: &ValidationOutcome) -> bool {
    matches!(
        outcome,
        ValidationOutcome::Invalid { kind, .. }
            if !matches!(kind, ValidationErrorKind::ProcessTerminated | ValidationErrorKind::Timeout)
    )
}

impl CodeEditorState {
    /// Whether the text can be edited and saved right now.
    const fn editable(&self) -> bool {
        self.loaded && !self.loading && !self.saving && !self.target.is_read_only()
    }

    pub(super) fn sync_pending(&mut self, window: &mut Window, cx: &mut Context<ProfilesPage>) {
        if let Some(text) = self.pending_load_text.take() {
            self.editor.update(cx, |state, cx| state.set_value(text, window, cx));
            if !self.target.is_read_only() {
                self.pending_focus = true;
            }
        }
        if self.pending_focus && !self.loading {
            self.pending_focus = false;
            self.editor.update(cx, |state, cx| state.focus(window, cx));
        }
    }
}

impl ProfilesPage {
    pub(super) fn open_code_editor(&mut self, target: EditorTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_session_seq = self.editor_session_seq.wrapping_add(1);
        let session_id = self.editor_session_seq;
        let language = target.language();
        let hint_expanded = window.viewport_size().height >= px(640.);

        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .searchable(true)
                .soft_wrap(false)
        });

        let subscription = cx.subscribe_in(&editor, window, |this, state, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change)
                && let ActiveView::CodeEditor(ed) = &mut this.active_view
            {
                let current = state.read(cx).value();
                ed.dirty = current.as_ref() != ed.saved_text;
                ed.confirm_discard = false;
                cx.notify();
            }
        });

        self.active_view = ActiveView::CodeEditor(Box::new(CodeEditorState {
            session_id,
            target: target.clone(),
            loading: true,
            loaded: false,
            saving: false,
            dirty: false,
            hint_expanded,
            saved_text: String::new(),
            pending_load_text: None,
            pending_focus: false,
            error_banner: None,
            confirm_discard: false,
            editor,
            _subscription: subscription,
        }));
        cx.notify();

        self.load_code_editor_content(session_id, target, cx);
    }

    pub(super) fn reload_code_editor(&mut self, cx: &mut Context<Self>) {
        let (session_id, target) = match &mut self.active_view {
            ActiveView::CodeEditor(ed) if !ed.saving => {
                ed.loading = true;
                ed.error_banner = None;
                ed.confirm_discard = false;
                (ed.session_id, ed.target.clone())
            }
            _ => return,
        };
        cx.notify();
        self.load_code_editor_content(session_id, target, cx);
    }

    fn load_code_editor_content(&self, session_id: u64, target: EditorTarget, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                let text = match target {
                    EditorTarget::RuntimeYaml => cmd::get_runtime_yaml().await?,
                    other => {
                        let uid = other
                            .uid()
                            .ok_or_else(|| anyhow::anyhow!("missing profile uid"))?
                            .to_owned();
                        cmd::read_profile_file(uid).await?
                    }
                };
                Ok(text)
            },
            move |this, result, _cx| {
                let ActiveView::CodeEditor(ed) = &mut this.active_view else {
                    return;
                };
                if ed.session_id != session_id {
                    return;
                }
                ed.loading = false;
                match result {
                    Ok(text) => {
                        ed.loaded = true;
                        ed.saved_text = text.clone();
                        ed.pending_load_text = Some(text);
                        ed.dirty = false;
                        ed.error_banner = None;
                    }
                    Err(err) => ed.error_banner = Some(describe_failure(&err)),
                }
            },
        );
    }

    pub(super) fn save_code_editor(&mut self, cx: &mut Context<Self>) {
        let (session_id, uid, content, previous, off) = match &mut self.active_view {
            ActiveView::CodeEditor(ed)
                if ed.loaded && !ed.loading && !ed.saving && ed.dirty && !ed.target.is_read_only() =>
            {
                let Some(uid) = ed.target.uid().map(str::to_owned) else {
                    return;
                };
                let content = ed.editor.read(cx).value().to_string();
                // A switched-off extension is only saved: there is nothing to apply.
                let off = !self.verge.applies_extension(&uid);
                let previous = (ed.target.is_global() && !off).then(|| ed.saved_text.clone());
                ed.saving = true;
                ed.error_banner = None;
                ed.confirm_discard = false;
                (ed.session_id, uid, content, previous, off)
            }
            _ => return,
        };
        cx.notify();

        let saved_copy = content.clone();
        kit::run(
            cx,
            async move { Ok(save_document(uid, content, previous).await) },
            move |this, result, cx| {
                let saved = result.unwrap_or_else(|err| SavedDocument::failed(&err));
                let mut close = false;
                if let ActiveView::CodeEditor(ed) = &mut this.active_view
                    && ed.session_id == session_id
                {
                    ed.saving = false;
                    if saved.on_disk {
                        ed.saved_text = saved_copy;
                    }
                    ed.dirty = ed.editor.read(cx).value().as_ref() != ed.saved_text;
                    close = saved.error.is_none() && !ed.dirty;
                    // A rejected draft stays open, so it can be corrected.
                    ed.error_banner = saved.error.clone();
                } else if let Some(error) = &saved.error {
                    kit::error(error);
                }
                if close {
                    this.force_close_editor(cx);
                }
                if saved.error.is_none() {
                    if off {
                        kit::notice(tr(
                            "profiles.page.feedback.notices.savedWhileOff",
                            "Saved. It takes effect when you switch it on.",
                        ));
                    } else {
                        notify_saved(saved.discarded);
                    }
                }
                this.refresh(cx);
            },
        );
    }

    pub(super) fn request_close_code_editor(&mut self, cx: &mut Context<Self>) {
        if let ActiveView::CodeEditor(ed) = &mut self.active_view {
            if ed.saving {
                return;
            }
            if ed.dirty {
                ed.confirm_discard = true;
                cx.notify();
                return;
            }
        }
        self.active_view = ActiveView::List;
        cx.notify();
    }

    pub(super) fn force_close_editor(&mut self, cx: &mut Context<Self>) {
        self.active_view = ActiveView::List;
        cx.notify();
    }

    pub(super) fn reset_script_to_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let ActiveView::CodeEditor(ed) = &mut self.active_view
            && ed.target.is_script()
            && ed.editable()
        {
            ed.editor
                .update(cx, |state, cx| state.replace_all(tmpl::ITEM_SCRIPT, window, cx));
            ed.dirty = tmpl::ITEM_SCRIPT != ed.saved_text;
            ed.error_banner = None;
            ed.confirm_discard = false;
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
            ed.editor.update(cx, |state, cx| {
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
        if ed.loading || !ed.loaded {
            return;
        }
        let value = ed.editor.read(cx).value().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
    }

    fn format_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::CodeEditor(ed) = &mut self.active_view else {
            return;
        };
        if !ed.editable() {
            return;
        }
        let value = ed.editor.read(cx).value();
        let result = if ed.target.is_script() {
            super::format::indent_javascript(&value)
        } else {
            super::format::format_yaml(&value)
        };
        match result {
            Ok(formatted) if formatted != value.as_ref() => {
                ed.editor.update(cx, |state, cx| {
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
        EnhanceStage::GlobalMerge => tr(
            "profiles.modals.editor.enhance.globalMerge",
            "Applies to all profiles, after app settings. The global script, profile config and profile script can still change the result.",
        ),
        EnhanceStage::GlobalScript => tr(
            "profiles.modals.editor.enhance.globalScript",
            "Applies to all profiles, using the result of the global config merge. The profile config and profile script can still change the result.",
        ),
        EnhanceStage::ProfileMerge => tr(
            "profiles.modals.editor.enhance.profileMerge",
            "Applies only to this profile, after the global config and global script. The profile script can still change the result.",
        ),
        EnhanceStage::ProfileScript => tr(
            "profiles.modals.editor.enhance.profileScript",
            "Applies only to this profile, using the result of the profile config merge. This is the last extension step before app settings are reapplied.",
        ),
    };

    let active = match stage {
        EnhanceStage::GlobalMerge => "globalMerge",
        EnhanceStage::GlobalScript => "globalScript",
        EnhanceStage::ProfileMerge => "profileMerge",
        EnhanceStage::ProfileScript => "profileScript",
    };
    let order = tr(
        "profiles.modals.editor.enhance.order",
        "Original → Settings → Global Merge → Global Script → Profile Merge → Profile Script → Settings",
    );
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
        tr("shared.actions.hideDetails", "Hide Details")
    } else {
        tr("shared.actions.showDetails", "Show Details")
    };

    kit::column()
        .gap(px(6.))
        .mb(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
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
                    dialogs::compact_icon_button("enhance-hint-chevron", toggle_icon, toggle_label, theme.info)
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
                    .child(tr(
                        "profiles.modals.editor.enhance.settingsPriority",
                        "Fields managed by app settings always use those settings in the final config.",
                    )),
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
                    .child(tr("shared.labels.readOnly", "Read Only")),
            )
        })
        .when(state.dirty && !read_only, |row| row.child(dialogs::unsaved_badge(cx)));

    let header = dialogs::header_with_extra(state.target.title(), badges, !state.saving, cx);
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

    if let Some(error) = &state.error_banner {
        let retry = (!state.loaded).then(|| {
            dialogs::compact_icon_button(
                "code-editor-reload",
                "RefreshRounded",
                tr("shared.actions.retry", "Retry"),
                theme.danger,
            )
            .disabled(state.loading)
            .on_click(cx.listener(|this, _, _, cx| this.reload_code_editor(cx)))
        });
        content = content.child(dialogs::error_banner(error, retry, cx).mb(px(10.)));
    }

    content = content.child(if state.loading {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(Spinner::new())
    } else {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                Editor::new(&state.editor)
                    .bordered(false)
                    .readonly(locked)
                    .size_full()
                    .text_size(px(13.5)),
            )
    });

    let mut tools = kit::row().gap(px(4.)).flex_1().min_w(px(104.));
    if read_only {
        tools = tools.child(
            dialogs::icon_button(
                "code-editor-copy",
                "ContentCopyRounded",
                tr("shared.actions.copy", "Copy"),
                theme.foreground,
            )
            .disabled(state.loading || !state.loaded)
            .on_click(cx.listener(|this, _, _, cx| this.copy_code_editor(cx))),
        );
    } else {
        tools = tools
            .child(
                dialogs::icon_button(
                    "code-editor-paste",
                    "ContentPasteRounded",
                    tr("profiles.page.importForm.actions.paste", "Paste"),
                    theme.foreground,
                )
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.paste_into_code_editor(window, cx);
                })),
            )
            .child(
                dialogs::icon_button(
                    "code-editor-format",
                    "FormatPaintRounded",
                    tr("profiles.modals.editor.actions.format", "Format document"),
                    theme.foreground,
                )
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| this.format_document(window, cx))),
            );
    }
    tools = tools.child(
        dialogs::icon_button(
            "code-editor-maximize",
            if maximized {
                "CloseFullscreenRounded"
            } else {
                "OpenInFullRounded"
            },
            if maximized {
                tr("shared.window.minimize", "Minimize")
            } else {
                tr("shared.window.maximize", "Maximize")
            },
            theme.foreground,
        )
        .on_click(|_, window, _| window.zoom_window()),
    );

    let mut actions = dialogs::actions(cx).child(tools);
    if state.target == EditorTarget::GlobalScript {
        let reset = tr("shared.actions.resetToDefault", "Reset to Default");
        actions = actions.child(
            Button::new("code-editor-reset")
                .outline()
                .h(px(34.))
                .px(px(12.))
                .rounded(px(8.))
                .disabled(locked)
                .border_color(theme.warning.opacity(0.45))
                .text_color(theme.warning)
                .accessibility_label(reset.clone())
                .child(
                    kit::row()
                        .gap(px(6.))
                        .child(kit::material("RestartAltRounded", 17., theme.warning))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(reset)),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reset_script_to_default(window, cx);
                })),
        );
    }

    let close = if read_only {
        tr("shared.actions.close", "Close")
    } else {
        tr("shared.actions.cancel", "Cancel")
    };
    actions = actions.child(
        dialogs::outline_button("code-editor-cancel", close, cx)
            .disabled(state.saving)
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
    );
    if !read_only {
        actions = actions.child(
            dialogs::primary_button("code-editor-save", tr("shared.actions.save", "Save"))
                .loading(state.saving)
                .disabled(locked || !state.dirty)
                .on_click(cx.listener(|this, _, _, cx| this.save_code_editor(cx))),
        );
    }

    dialogs::editor_surface(cx)
        .child(header)
        .when(state.confirm_discard, |root| root.child(dialogs::confirm_discard(cx)))
        .child(content)
        .child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_rejected_config_restores_the_previous_text() {
        let invalid = |kind| ValidationOutcome::invalid(kind, "reason");
        assert!(rejects_content(&invalid(ValidationErrorKind::CoreRejected)));
        assert!(rejects_content(&invalid(ValidationErrorKind::YamlSyntax)));
        for outcome in [
            ValidationOutcome::Valid,
            ValidationOutcome::Busy,
            invalid(ValidationErrorKind::Timeout),
            invalid(ValidationErrorKind::ProcessTerminated),
        ] {
            assert!(!rejects_content(&outcome), "{outcome}");
        }
    }
}
