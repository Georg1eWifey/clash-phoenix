use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use gpui_component::input::{EditorState, InputEvent};

use super::{ActiveView, ProfilesModal, ProfilesPage, actions::notify_saved, format::describe_failure};
use crate::{
    core::validate::{ValidationErrorKind, ValidationOutcome},
    enhance::take_discarded_keys_notice,
    feat,
    ui::{kit, locale::t},
};

/// Each draft owns its jobs. Dropping a draft also invalidates pending replies.
#[derive(Default)]
pub(super) struct EditorSession {
    pub(super) load: kit::AsyncJob,
    pub(super) save: kit::AsyncJob,
    pub(super) dirty: bool,
    pub(super) confirm_discard: bool,
    pub(super) error: Option<String>,
}

impl EditorSession {
    pub(super) fn busy(&self) -> bool {
        self.load.busy() || self.save.busy()
    }

    pub(super) const fn changed(&mut self, dirty: bool) {
        self.dirty = dirty;
        self.confirm_discard = false;
    }

    pub(super) fn clear_feedback(&mut self) {
        self.error = None;
        self.confirm_discard = false;
    }

    fn can_close(&mut self) -> bool {
        if self.save.busy() {
            return false;
        }
        if self.dirty {
            self.confirm_discard = !self.confirm_discard;
            return false;
        }
        true
    }

    pub(super) fn submit<T: Send + 'static>(
        &mut self,
        cx: &mut Context<ProfilesPage>,
        work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut ProfilesPage, T, &mut Context<ProfilesPage>) + 'static,
    ) {
        self.clear_feedback();
        self.save.start(cx, work, move |page, result, cx| match result {
            Ok(value) => done(page, value, cx),
            Err(err) => {
                if let Some(session) = page.editor_session() {
                    session.error = Some(describe_failure(&err));
                }
            }
        });
    }
}

pub(super) struct Document {
    pub(super) session: EditorSession,
    pub(super) editor: Entity<EditorState>,
    // An unread file must never be overwritten by the initial empty buffer.
    original: Option<String>,
    pending: Option<String>,
    _subscription: Subscription,
}

impl Document {
    pub(super) fn new(language: &'static str, window: &mut Window, cx: &mut Context<ProfilesPage>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .searchable(true)
                .soft_wrap(false)
        });
        let subscription = cx.subscribe(&editor, |page, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(doc) = page.text_document()
                && doc.editor == input
            {
                doc.track_text(&input.read(cx).value());
                cx.notify();
            }
        });
        Self {
            session: EditorSession::default(),
            editor,
            original: None,
            pending: None,
            _subscription: subscription,
        }
    }

    pub(super) fn track_text(&mut self, text: &str) {
        self.session
            .changed(self.original.as_deref().is_some_and(|saved| text != saved));
    }

    pub(super) const fn loaded(&self) -> bool {
        self.original.is_some()
    }

    pub(super) fn ready(&self) -> bool {
        self.loaded() && !self.session.busy()
    }

    pub(super) fn load<T: Send + 'static>(
        &mut self,
        cx: &mut Context<ProfilesPage>,
        work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
        apply: impl FnOnce(&mut ActiveView, T) -> String + 'static,
    ) {
        if self.session.save.busy() {
            return;
        }
        self.session.clear_feedback();
        self.session.load.start(cx, work, move |page, result, _| match result {
            Ok(data) => {
                let text = apply(&mut page.active_view, data);
                if let Some(doc) = page.document() {
                    doc.original = Some(text.clone());
                    doc.pending = Some(text);
                    doc.session.changed(false);
                }
            }
            Err(err) => {
                if let Some(doc) = page.document() {
                    doc.session.error = Some(describe_failure(&err));
                }
            }
        });
    }

    pub(super) fn sync_pending(&mut self, focus: bool, window: &mut Window, cx: &mut Context<ProfilesPage>) {
        if let Some(text) = self.pending.take() {
            self.editor.update(cx, |editor, cx| {
                editor.set_value(text, window, cx);
                if focus {
                    editor.focus(window, cx);
                }
            });
        }
    }
}

impl ProfilesPage {
    const fn document(&mut self) -> Option<&mut Document> {
        match &mut self.active_view {
            ActiveView::List => None,
            ActiveView::CodeEditor(ed) => Some(&mut ed.doc),
            ActiveView::SequenceEditor(seq) => Some(&mut seq.doc),
        }
    }

    const fn text_document(&mut self) -> Option<&mut Document> {
        if matches!(&self.active_view, ActiveView::SequenceEditor(seq) if seq.visual_mode) {
            return None;
        }
        self.document()
    }

    const fn editor_session(&mut self) -> Option<&mut EditorSession> {
        if let Some(ProfilesModal::Form(form)) = &mut self.modal {
            return Some(&mut form.session);
        }
        match &mut self.active_view {
            ActiveView::List => None,
            ActiveView::CodeEditor(ed) => Some(&mut ed.doc.session),
            ActiveView::SequenceEditor(seq) => Some(&mut seq.doc.session),
        }
    }

    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) {
        match &mut self.modal {
            Some(ProfilesModal::Form(form)) => {
                if form.session.busy() {
                    return;
                }
                // Read inputs only when closing. This also covers pasted links and file picks.
                form.session.dirty = form.is_dirty(cx);
            }
            Some(ProfilesModal::ConfirmDelete(confirm)) if confirm.deleting.busy() => return,
            Some(_) => return self.close_modal(cx),
            None => {}
        }
        if self.editor_session().is_some_and(EditorSession::can_close) {
            self.close_editor(cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn close_editor(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            self.close_modal(cx);
        } else {
            self.active_view = ActiveView::List;
            cx.notify();
        }
    }

    pub(super) fn save_active_dialog(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return self.submit_profile_form(cx);
        }
        if !self.document().is_some_and(|doc| doc.ready() && doc.session.dirty) {
            return;
        }
        let (doc, uid, content, mode) = match &mut self.active_view {
            ActiveView::CodeEditor(ed) if !ed.target.is_read_only() => {
                let Some(uid) = ed.target.uid() else {
                    return;
                };
                let mode = if !self.verge.applies_extension(uid) {
                    SaveMode::Disabled
                } else if ed.target.is_global() {
                    SaveMode::Global(t!("profiles.modals.editor.errors.savedNotApplied").to_string())
                } else {
                    SaveMode::Profile
                };
                let text = ed.doc.editor.read(cx).value().to_string();
                (&mut ed.doc, uid.to_owned(), text, mode)
            }
            ActiveView::SequenceEditor(seq) => {
                let content = match seq.content(cx) {
                    Ok(text) => text,
                    Err(err) => {
                        seq.doc.session.error = Some(err.to_string());
                        cx.notify();
                        return;
                    }
                };
                (
                    &mut seq.doc,
                    seq.target.companion_uid.clone(),
                    content,
                    SaveMode::sequence(),
                )
            }
            _ => return,
        };
        let original = match mode {
            SaveMode::Sequence(_) | SaveMode::Global(_) => doc.original.clone().unwrap_or_default(),
            SaveMode::Profile | SaveMode::Disabled => String::new(),
        };
        let disabled = matches!(mode, SaveMode::Disabled);
        doc.session.submit(
            cx,
            save_document(uid, content, original, mode),
            move |page, saved, cx| page.finish_save(saved, disabled, cx),
        );
    }

    fn finish_save(&mut self, saved: SavedDocument, disabled: bool, cx: &mut Context<Self>) {
        let visual = matches!(&self.active_view, ActiveView::SequenceEditor(seq) if seq.visual_mode);
        let Some(doc) = self.document() else {
            return;
        };
        if let Some(content) = saved.written {
            doc.original = Some(content);
            if visual {
                doc.session.changed(false);
            } else {
                doc.track_text(&doc.editor.read(cx).value());
            }
        }
        doc.session.error = saved.error;
        if doc.session.error.is_none() {
            if !doc.session.dirty {
                self.close_editor(cx);
            }
            if disabled {
                kit::notice(t!("profiles.page.feedback.notices.savedWhileOff").to_string());
            } else {
                notify_saved(saved.discarded);
            }
        }
        self.refresh(cx);
    }
}

enum SaveMode {
    Profile,
    Global(String),
    Disabled,
    Sequence(String),
}

impl SaveMode {
    fn sequence() -> Self {
        Self::Sequence(t!("profiles.modals.editor.changedElsewhere").to_string())
    }
}

struct SavedDocument {
    written: Option<String>,
    error: Option<String>,
    discarded: Option<String>,
}

async fn save_document(
    uid: String,
    content: String,
    original: String,
    mode: SaveMode,
) -> anyhow::Result<SavedDocument> {
    let (outcome, apply_error) = match mode {
        SaveMode::Sequence(changed) => (
            feat::save_edited_profile_file(&uid, &content, &original, changed).await?,
            None,
        ),
        SaveMode::Global(message) => (feat::save_profile_file(&uid, &content).await?, Some(message)),
        SaveMode::Disabled | SaveMode::Profile => (feat::save_profile_file(&uid, &content).await?, None),
    };
    anyhow::ensure!(outcome.is_valid(), "{outcome}");
    // Global extensions are validated as part of the whole profile only after the file is saved.
    if let Some(message) = apply_error {
        let error = match feat::enhance_profiles().await {
            Ok(ValidationOutcome::Valid) => None,
            Ok(outcome) if rejects_content(&outcome) => {
                let restored = matches!(
                    feat::save_profile_file(&uid, &original).await,
                    Ok(ValidationOutcome::Valid)
                );
                return Ok(SavedDocument {
                    written: (!restored).then_some(content),
                    error: Some(outcome.to_string()),
                    discarded: None,
                });
            }
            Ok(outcome) => Some(outcome.to_string()),
            Err(err) => Some(describe_failure(&err.into())),
        };
        if let Some(error) = error {
            return Ok(SavedDocument {
                written: Some(content),
                error: Some(message.replace("{{message}}", &error)),
                discarded: None,
            });
        }
    }
    Ok(SavedDocument {
        written: Some(content),
        error: None,
        discarded: take_discarded_keys_notice(),
    })
}

/// A stopped or busy core, or a blocked validator, says nothing about the text that was saved.
const fn rejects_content(outcome: &ValidationOutcome) -> bool {
    matches!(
        outcome,
        ValidationOutcome::Invalid { kind, .. }
            if !matches!(kind, ValidationErrorKind::ProcessTerminated | ValidationErrorKind::Timeout)
    )
}

#[cfg(test)]
mod tests {
    use super::{EditorSession, ValidationErrorKind, ValidationOutcome, rejects_content};
    use crate::ui::locale;

    #[tokio::test]
    async fn sequence_conflict_uses_the_editors_language_on_a_worker() -> anyhow::Result<()> {
        locale::select(Some("zh-CN"));
        let key = "profiles.modals.editor.changedElsewhere";
        let expected = locale::tr_dynamic(key);
        let mode = super::SaveMode::sequence();
        locale::select(Some("en"));
        assert_ne!(expected, locale::tr_dynamic(key));
        let message = tokio::task::spawn_blocking(move || {
            locale::select(Some("en"));
            match mode {
                super::SaveMode::Sequence(message) => Some(message),
                _ => None,
            }
        })
        .await?;
        assert_eq!(message.as_deref(), Some(expected.as_ref()));
        Ok(())
    }

    #[test]
    fn dirty_drafts_prompt_again_after_cancel_and_close_after_undo() {
        let mut session = EditorSession::default();
        session.changed(true);
        assert!(!session.can_close());
        assert!(session.confirm_discard);
        assert!(!session.can_close());
        assert!(!session.confirm_discard);
        assert!(!session.can_close());
        session.changed(false);
        assert!(!session.confirm_discard);
        assert!(session.can_close());
    }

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
