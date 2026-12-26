//! Settings as the controls show them: the saved config with every change still being written on
//! top, so a reload never hides an unconfirmed change.

use crate::config::IVerge;

struct Pending {
    id: u64,
    key: &'static str,
    patch: IVerge,
}

/// What became of a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Settled {
    /// A newer write of the same setting decides what is shown and reported.
    Superseded,
    Saved,
    Reverted,
}

#[derive(Default)]
pub(super) struct Edits {
    saved: IVerge,
    draft: IVerge,
    pending: Vec<Pending>,
    /// Counts finished writes: a reload that started before one of them read an older config.
    finished: u64,
    last_id: u64,
}

impl Edits {
    pub(super) const fn draft(&self) -> &IVerge {
        &self.draft
    }

    pub(super) const fn saved(&self) -> &IVerge {
        &self.saved
    }

    pub(super) const fn finished(&self) -> u64 {
        self.finished
    }

    pub(super) fn is_pending(&self, key: &str) -> bool {
        self.pending.iter().any(|pending| pending.key == key)
    }

    pub(super) fn load(&mut self, saved: IVerge) {
        self.saved = saved;
        self.replay();
    }

    /// Show `patch` right away. The returned id settles it.
    pub(super) fn begin(&mut self, key: &'static str, patch: IVerge) -> u64 {
        self.last_id += 1;
        self.draft.patch_config(&patch);
        self.pending.push(Pending {
            id: self.last_id,
            key,
            patch,
        });
        self.last_id
    }

    pub(super) fn settle(&mut self, id: u64, saved: bool) -> Settled {
        self.finished += 1;
        let Some(index) = self.pending.iter().position(|pending| pending.id == id) else {
            return Settled::Superseded;
        };
        let Pending { key, patch, .. } = self.pending.remove(index);
        if saved {
            // Earlier writes can no longer affect either replay or their eventual callbacks. After a
            // failure they still decide what the config holds.
            self.pending.retain(|pending| pending.key != key || pending.id > id);
            self.saved.patch_config(&patch);
        }
        self.replay();
        let newer = self.pending.iter().any(|pending| pending.key == key && pending.id > id);
        match saved {
            _ if newer => Settled::Superseded,
            true => Settled::Saved,
            false => Settled::Reverted,
        }
    }

    fn replay(&mut self) {
        self.draft.clone_from(&self.saved);
        for pending in &self.pending {
            self.draft.patch_config(&pending.patch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn language(code: &str) -> IVerge {
        IVerge {
            language: Some(code.into()),
            ..IVerge::default()
        }
    }

    fn icon(on: bool) -> IVerge {
        IVerge {
            common_tray_icon: Some(on),
            ..IVerge::default()
        }
    }

    fn shown(edits: &Edits) -> (Option<&str>, Option<bool>) {
        (edits.draft().language.as_deref(), edits.draft().common_tray_icon)
    }

    #[test]
    fn a_failed_write_reverts_only_its_own_setting() {
        let mut edits = Edits::default();
        edits.load(language("en"));
        let first = edits.begin("language", language("de"));
        let second = edits.begin("common_tray_icon", icon(true));
        assert_eq!(shown(&edits), (Some("de"), Some(true)));
        assert!(edits.is_pending("language"));

        assert_eq!(edits.settle(first, false), Settled::Reverted);
        assert_eq!(shown(&edits), (Some("en"), Some(true)));
        assert_eq!(edits.settle(second, true), Settled::Saved);
        assert_eq!(edits.saved().common_tray_icon, Some(true));
        assert!(!edits.is_pending("language"));
        assert_eq!(edits.finished(), 2);
    }

    #[test]
    fn reverse_completion_never_replays_a_superseded_edit() {
        let mut edits = Edits::default();
        edits.load(language("en"));
        let older = edits.begin("language", language("de"));
        let other = edits.begin("common_tray_icon", icon(true));
        let newer = edits.begin("language", language("ru"));
        assert_eq!(edits.settle(newer, true), Settled::Saved);
        assert_eq!(shown(&edits), (Some("ru"), Some(true)));
        assert_eq!(edits.settle(older, true), Settled::Superseded);
        assert_eq!(edits.settle(other, true), Settled::Saved);
        assert_eq!(shown(&edits), (Some("ru"), Some(true)));
        assert_eq!(edits.saved().language.as_deref(), Some("ru"));
    }

    #[test]
    fn an_older_write_still_counts_after_a_newer_one_fails() {
        let mut edits = Edits::default();
        edits.load(language("en"));
        let older = edits.begin("language", language("de"));
        let newer = edits.begin("language", language("ru"));
        assert_eq!(edits.settle(newer, false), Settled::Reverted);
        assert_eq!(edits.draft().language.as_deref(), Some("de"));
        assert_eq!(edits.settle(older, true), Settled::Saved);
        assert_eq!(edits.saved().language.as_deref(), Some("de"));
        assert_eq!(edits.draft().language.as_deref(), Some("de"));
    }

    #[test]
    fn a_reload_keeps_unconfirmed_changes_on_top() {
        let mut edits = Edits::default();
        edits.load(language("en"));
        let id = edits.begin("common_tray_icon", icon(true));
        edits.load(language("de"));
        assert_eq!(shown(&edits), (Some("de"), Some(true)));
        assert_eq!(edits.saved().common_tray_icon, None);
        edits.settle(id, false);
        assert_eq!(shown(&edits), (Some("de"), None));
    }

    #[test]
    fn the_latest_write_of_a_setting_decides() {
        let mut edits = Edits::default();
        edits.load(language("en"));
        let older = edits.begin("language", language("de"));
        let newer = edits.begin("language", language("ru"));
        assert_eq!(edits.settle(older, true), Settled::Superseded);
        assert_eq!(edits.draft().language.as_deref(), Some("ru"));
        // The older write did reach the config, so that is what the setting falls back to.
        assert_eq!(edits.settle(newer, false), Settled::Reverted);
        assert_eq!(edits.draft().language.as_deref(), Some("de"));
        assert_eq!(edits.settle(newer, true), Settled::Superseded);
    }
}
