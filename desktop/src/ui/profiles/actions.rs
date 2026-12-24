use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{Context, ExternalPaths, Window};
use phoenix_subscription::share_links;

use super::format::{
    describe_command_failure, describe_failure, extract_host, format_datetime, format_expire, format_interval_short,
    format_traffic, is_legacy_tls_error, is_yaml_path, usage_percent, validate_subscription_url,
};
use super::logs::{DeleteConfirmation, LogViewerState};
use super::{NextUpdateState, ProfileCardMeta, ProfilesModal, ProfilesPage};
use crate::cmd::{self, ProfileCreate, ProfileSelection};
use crate::config::{Config, IProfiles, IVerge, PrfItem, PrfOption};
use crate::core::handle::Handle;
use crate::core::validate::ValidationOutcome;
use crate::ui::kit::{self, tr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdateMode {
    Direct,
    Configured,
    ViaProxy,
}

struct SnapshotPayload {
    profiles: phoenix_draft::SharedDraft<IProfiles>,
    chain_logs: HashMap<String, Vec<(String, String)>>,
    verge: phoenix_draft::SharedDraft<IVerge>,
}

struct BatchDeleteResult {
    deleted: Vec<String>,
    failed: Vec<String>,
}

struct FileImportResult {
    imported: usize,
    skipped_non_yaml: usize,
    failed: Vec<(String, String)>,
    enhance_error: Option<String>,
}

fn convert_chain_logs(
    raw: &HashMap<tristr::alias::String, Vec<(tristr::alias::String, tristr::alias::String)>>,
) -> HashMap<String, Vec<(String, String)>> {
    raw.iter()
        .map(|(k, entries)| {
            let converted = entries
                .iter()
                .map(|(level, msg)| (level.to_string(), msg.to_string()))
                .collect();
            (k.to_string(), converted)
        })
        .collect()
}

async fn read_snapshot() -> SnapshotPayload {
    let profiles = Config::profiles().await.data_arc();
    let runtime = Config::runtime().await.latest_arc();
    let verge = Config::verge().await.data_arc();
    SnapshotPayload {
        profiles,
        chain_logs: convert_chain_logs(&runtime.chain_logs),
        verge,
    }
}

/// The subscription address of a remote profile. A profile changed to local can keep its old address.
pub(super) fn remote_url(item: &PrfItem) -> Option<&str> {
    item.url
        .as_deref()
        .filter(|url| !url.is_empty() && item.itype.as_deref() == Some("remote"))
}

pub(super) fn notify_saved(discarded: Option<String>) {
    if discarded.is_some() {
        notify_discarded_keys(discarded);
    } else {
        kit::notice(tr("shared.feedback.notifications.saved", "Saved successfully"));
    }
}

fn notify_discarded_keys(keys: Option<String>) {
    if let Some(keys) = keys {
        let msg = tr(
            "profiles.page.feedback.notices.discardedKeys",
            "Extensions wrote {{keys}}, which Settings manages, so those values were discarded",
        )
        .replace("{{keys}}", &keys);
        kit::notice(msg);
    }
}

impl ProfilesPage {
    pub(super) fn load_snapshot(&mut self, cx: &Context<Self>) {
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        let seq = self.refresh_seq;

        kit::run(cx, async { Ok(read_snapshot().await) }, move |this, result, cx| {
            if seq != this.refresh_seq {
                return;
            }
            match result {
                Ok(payload) => this.apply_snapshot(payload, cx),
                Err(err) => this.load_error = Some(err.to_string()),
            }
        });
    }

    fn apply_snapshot(&mut self, payload: SnapshotPayload, cx: &Context<Self>) {
        self.profiles = payload.profiles;
        self.chain_logs = payload.chain_logs;
        self.verge = payload.verge;
        self.load_error = None;
        self.rebuild_profile_cache();
        self.prune_stale_uid_state();
        let shown_uids: Vec<String> = self.show_next_update.iter().cloned().collect();
        for uid in shown_uids {
            self.fetch_next_update_time(uid, cx);
        }
    }

    pub(super) fn toggle_global_extension(&mut self, uid: &'static str, on: bool, cx: &mut Context<Self>) {
        if self.switching_extension.is_some() {
            return;
        }
        self.switching_extension = Some((uid, on));
        let mut patch = IVerge::default();
        if uid == "Merge" {
            patch.enable_global_merge = Some(on);
        } else {
            patch.enable_global_script = Some(on);
        }
        let payload = patch.clone();
        kit::run(
            cx,
            async move { Ok(cmd::patch_verge_config(payload).await?) },
            move |this, result, cx| {
                this.switching_extension = None;
                match result {
                    Ok(()) => std::sync::Arc::make_mut(&mut this.verge).patch_config(&patch),
                    Err(err) => kit::error(err),
                }
                this.load_snapshot(cx);
            },
        );
        cx.notify();
    }

    pub(super) fn rebuild_profile_cache(&mut self) {
        self.cached_profiles.clear();
        self.profile_index_by_uid.clear();

        let Some(items) = self.profiles.items.as_ref() else {
            return;
        };
        for (raw_idx, item) in items.iter().enumerate() {
            if !matches!(item.itype.as_deref(), Some("local" | "remote")) {
                continue;
            }
            let Some(uid) = item.uid.as_ref().map(ToString::to_string) else {
                continue;
            };
            self.profile_index_by_uid.insert(uid.clone(), raw_idx);
            let name = item
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Profile")
                .to_owned();
            let url = remote_url(item);
            let is_remote = url.is_some();
            let desc = item
                .desc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let host = url.map_or_default(extract_host);
            let updated = item.updated.unwrap_or_default();
            let updated_date = if updated > 0 {
                format_expire(updated as u64)
            } else {
                String::new()
            };
            let updated_datetime = if updated > 0 {
                format_datetime(updated as u64)
            } else {
                String::new()
            };
            let (extra_usage_label, extra_expire_label, extra_percent) = if let Some(extra) = item.extra {
                let used = extra.upload.saturating_add(extra.download);
                let usage = if extra.total > 0 {
                    format!("{} / {}", format_traffic(used), format_traffic(extra.total))
                } else {
                    format_traffic(used)
                };
                (usage, format_expire(extra.expire), usage_percent(&extra))
            } else {
                (String::new(), String::new(), 0.0)
            };
            let update_interval = item.option.as_ref().and_then(|o| o.update_interval);
            let allow_auto_update = item.option.as_ref().and_then(|o| o.allow_auto_update);
            let auto_update_summary = if is_remote
                && allow_auto_update.unwrap_or(true)
                && let Some(mins) = update_interval
                && mins > 0
            {
                Some(format_interval_short(mins))
            } else {
                None
            };

            self.cached_profiles.push(ProfileCardMeta {
                uid,
                name,
                is_remote,
                desc,
                host,
                updated,
                updated_date,
                updated_datetime,
                extra: item.extra,
                extra_usage_label,
                extra_expire_label,
                extra_percent,
                update_interval,
                allow_auto_update,
                auto_update_summary,
            });
        }
    }

    pub(super) fn get_profile_item(&self, uid: &str) -> Option<&PrfItem> {
        let idx = *self.profile_index_by_uid.get(uid)?;
        self.profiles.items.as_ref()?.get(idx)
    }

    fn prune_stale_uid_state(&mut self) {
        let valid_uids: HashSet<&str> = self.cached_profiles.iter().map(|meta| meta.uid.as_str()).collect();
        self.selected_uids.retain(|uid| valid_uids.contains(uid.as_str()));
        self.show_next_update.retain(|uid| valid_uids.contains(uid.as_str()));
        self.next_update_times
            .retain(|uid, _| valid_uids.contains(uid.as_str()));
        self.next_update_seq.retain(|uid, _| valid_uids.contains(uid.as_str()));
        self.update_errors.retain(|uid, _| valid_uids.contains(uid.as_str()));
    }

    pub(super) fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        cx.notify();
    }

    pub(super) fn open_log_viewer(&mut self, title: String, log_key: String, cx: &mut Context<Self>) {
        self.modal = Some(ProfilesModal::Logs(LogViewerState { title, log_key }));
        cx.notify();
    }

    pub(super) fn add_nodes_from_bar(&mut self, links: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.profiles.current.as_ref().map(ToString::to_string);
        self.open_add_nodes(current, links, window, cx);
    }

    pub(super) fn paste_url_from_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
        else {
            return;
        };
        if share_links::is_node_paste(&text) {
            self.add_nodes_from_bar(text, window, cx);
            return;
        }
        // Setting the value sends no change event, so the Import button is enabled here.
        self.url_has_text = true;
        self.url_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn import_url_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        let url = self.url_input.read(cx).value().trim().to_owned();
        if url.is_empty() {
            return;
        }
        if share_links::is_node_paste(&url) {
            self.pending_url_value = Some(String::new());
            self.add_nodes_from_bar(url, window, cx);
            return;
        }
        if !validate_subscription_url(&url) {
            kit::error(tr(
                "profiles.page.feedback.errors.invalidUrl",
                "Invalid profile URL. Please enter a URL starting with http:// or https://",
            ));
            return;
        }

        self.importing = true;
        let prev_current = self.profiles.current.as_deref().map(str::to_owned);
        cx.notify();

        let retry_url = url.clone();
        kit::run(
            cx,
            async move {
                cmd::import_profile(url, None).await?;
                Ok(())
            },
            move |this, result, cx| match result {
                Ok(()) => {
                    this.importing = false;
                    this.pending_url_value = Some(String::new());
                    kit::notice(tr(
                        "shared.feedback.notifications.importSuccess",
                        "Profile Imported Successfully",
                    ));
                    this.finish_import_refresh(prev_current, cx);
                }
                Err(initial_err) => {
                    if is_legacy_tls_error(&initial_err.to_string()) {
                        this.importing = false;
                        kit::error(describe_failure(&initial_err));
                        return;
                    }
                    kit::notice(tr(
                        "profiles.page.feedback.notifications.importRetry",
                        "Import failed, retrying with Clash proxy...",
                    ));
                    this.retry_import_with_clash_proxy(retry_url, prev_current, cx);
                }
            },
        );
    }

    fn retry_import_with_clash_proxy(&self, url: String, prev_current: Option<String>, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                let option = PrfOption {
                    with_proxy: Some(false),
                    self_proxy: Some(true),
                    ..PrfOption::default()
                };
                cmd::import_profile(url, Some(option)).await?;
                Ok(())
            },
            move |this, result, cx| {
                this.importing = false;
                match result {
                    Ok(()) => {
                        this.pending_url_value = Some(String::new());
                        kit::notice(tr(
                            "shared.feedback.notifications.importWithClashProxy",
                            "Profile Imported with Clash proxy",
                        ));
                        this.finish_import_refresh(prev_current, cx);
                    }
                    Err(err) => {
                        let prefix = tr(
                            "profiles.page.feedback.notifications.importFail",
                            "Import failed even with Clash proxy",
                        );
                        kit::error(format!("{prefix}: {err}"));
                    }
                }
            },
        );
    }

    fn finish_import_refresh(&mut self, prev_current: Option<String>, cx: &Context<Self>) {
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        let seq = self.refresh_seq;

        kit::run(cx, async { Ok(read_snapshot().await) }, move |this, result, cx| {
            let payload = match result {
                Ok(payload) => payload,
                Err(err) => {
                    this.load_error = Some(err.to_string());
                    return;
                }
            };
            // The import also announces itself, and that refresh can replace this one.
            // The first profile still has to be applied to the core.
            let current_changed = payload.profiles.current.as_deref() != prev_current.as_deref();
            if seq == this.refresh_seq {
                this.apply_snapshot(payload, cx);
            }
            if current_changed {
                this.reactivate_profiles(false, cx);
            }
        });
    }

    pub(super) fn on_drop_external_files(
        &mut self,
        paths: &ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.importing_files {
            return;
        }
        let files: Vec<PathBuf> = paths.paths().to_vec();
        if files.is_empty() {
            return;
        }
        self.importing_files = true;
        cx.notify();

        kit::run(
            cx,
            async move { Ok(import_yaml_files(files).await) },
            |this, result, cx| {
                this.importing_files = false;
                match result {
                    Ok(report) => this.handle_file_import_report(report, cx),
                    Err(err) => kit::error(err),
                }
            },
        );
    }

    fn handle_file_import_report(&mut self, report: FileImportResult, cx: &Context<Self>) {
        if report.skipped_non_yaml > 0 {
            kit::error(tr(
                "profiles.page.feedback.errors.onlyYaml",
                "Only YAML Files Supported",
            ));
        }
        if report.imported > 0 {
            kit::notice(tr(
                "shared.feedback.notifications.importSuccess",
                "Profile Imported Successfully",
            ));
            self.refresh(cx);
        }
        if let Some((name, err)) = report.failed.first() {
            let extra = if report.failed.len() > 1 {
                format!(" (+{})", report.failed.len() - 1)
            } else {
                String::new()
            };
            kit::error(format!("{name}: {err}{extra}"));
        }
        if let Some(err) = report.enhance_error {
            kit::error(err);
        }
    }

    pub(super) fn select_profile(&mut self, uid: String, force: bool, cx: &mut Context<Self>) {
        if self.deleting_uids.contains(&uid) {
            return;
        }
        let active_target = self.switching_uid.as_deref().or(self.profiles.current.as_deref());
        if !force && active_target == Some(uid.as_str()) {
            return;
        }
        self.queued_switch = Some((uid, force));
        if self.switching_uid.is_none() {
            self.run_next_queued_switch(cx);
        } else {
            cx.notify();
        }
    }

    fn run_next_queued_switch(&mut self, cx: &mut Context<Self>) {
        let Some((uid, force)) = self.queued_switch.take() else {
            self.switching_uid = None;
            return;
        };
        if !force && self.profiles.current.as_deref() == Some(uid.as_str()) {
            self.switching_uid = None;
            return;
        }
        self.switching_uid = Some(uid.clone());
        cx.notify();

        kit::run(
            cx,
            async move {
                let selection = ProfileSelection {
                    current: Some(uid.into()),
                };
                let outcome = cmd::patch_profiles_config(selection).await?;
                let discarded = if outcome.is_valid() {
                    let _ = Handle::mihomo().close_all_connections().await;
                    cmd::take_discarded_keys_notice()
                } else {
                    None
                };
                Ok((outcome, discarded))
            },
            move |this, result, cx| {
                this.switching_uid = None;
                let has_more = this.queued_switch.is_some();
                match result {
                    Ok((ValidationOutcome::Valid, discarded)) => {
                        notify_discarded_keys(discarded);
                        if !has_more {
                            kit::notice(tr(
                                "profiles.page.feedback.notifications.profileSwitched",
                                "Profile Switched",
                            ));
                        }
                    }
                    Ok((ValidationOutcome::Busy, _)) => {
                        if !has_more {
                            kit::notice(tr(
                                "profiles.page.feedback.notifications.switchBusy",
                                "Profile switch is already in progress",
                            ));
                        }
                    }
                    // The backend notice reports why a profile was rejected.
                    Ok(_) => {}
                    Err(err) => kit::error(describe_failure(&err)),
                }
                this.refresh(cx);
                if this.queued_switch.is_some() {
                    this.run_next_queued_switch(cx);
                }
            },
        );
    }

    pub(super) fn reactivate_profiles(&mut self, notify_success: bool, cx: &mut Context<Self>) {
        if self.reactivating || self.switching_uid.is_some() {
            return;
        }
        self.reactivating = true;
        cx.notify();

        kit::run(
            cx,
            async move {
                let outcome = cmd::enhance_profiles().await?;
                let discarded = if outcome.is_valid() {
                    cmd::take_discarded_keys_notice()
                } else {
                    None
                };
                Ok((outcome, discarded))
            },
            move |this, result, cx| {
                this.reactivating = false;
                match result {
                    Ok((ValidationOutcome::Valid, discarded)) => {
                        notify_discarded_keys(discarded);
                        if notify_success {
                            kit::notice(tr(
                                "profiles.page.feedback.notifications.profileReactivated",
                                "Profile Reactivated",
                            ));
                        }
                    }
                    // The backend notice reports why a profile was rejected.
                    Ok(_) => {}
                    Err(err) => kit::error(describe_failure(&err)),
                }
                this.refresh(cx);
            },
        );
    }

    pub(super) fn emergency_refresh(&mut self, cx: &mut Context<Self>) {
        self.load_error = None;
        self.refresh(cx);
        self.reactivate_profiles(true, cx);
    }

    pub(super) fn update_profile_item(&mut self, uid: String, mode: UpdateMode, cx: &mut Context<Self>) {
        if self.updating_uids.contains(&uid) {
            return;
        }
        let existing_self_proxy = self
            .profiles
            .get_item(&uid)
            .ok()
            .and_then(|item| item.option.as_ref())
            .and_then(|opt| opt.self_proxy)
            .unwrap_or(false);

        let option = match mode {
            UpdateMode::Configured => None,
            UpdateMode::Direct => Some(PrfOption {
                with_proxy: Some(false),
                self_proxy: Some(false),
                ..PrfOption::default()
            }),
            UpdateMode::ViaProxy => Some(PrfOption {
                with_proxy: Some(!existing_self_proxy),
                self_proxy: Some(existing_self_proxy),
                ..PrfOption::default()
            }),
        };

        self.updating_uids.insert(uid.clone());
        self.update_errors.remove(&uid);
        cx.notify();

        let uid_done = uid.clone();
        kit::run(
            cx,
            async move {
                cmd::update_profile(uid, option).await?;
                Ok(())
            },
            move |this, result, cx| {
                this.updating_uids.remove(&uid_done);
                match result {
                    Ok(()) => kit::notice(tr(
                        "profiles.page.feedback.notifications.updateSuccess",
                        "Profile updated",
                    )),
                    // The backend already shows a notice. The card keeps the reason after it is gone.
                    Err(err) => {
                        this.update_errors.insert(uid_done, describe_failure(&err));
                    }
                }
                this.refresh(cx);
            },
        );
    }

    pub(super) fn update_all_profiles(&mut self, cx: &mut Context<Self>) {
        if self.updating_all {
            return;
        }
        let targets: Vec<String> = self
            .cached_profiles
            .iter()
            .filter(|meta| meta.is_remote && !self.updating_uids.contains(&meta.uid))
            .map(|meta| meta.uid.clone())
            .collect();

        if targets.is_empty() {
            kit::notice(tr(
                "profiles.page.feedback.notifications.nothingToUpdate",
                "There are no remote profiles to update",
            ));
            return;
        }

        self.updating_all = true;
        let tracked_uids = targets.clone();
        for uid in &tracked_uids {
            self.updating_uids.insert(uid.clone());
            self.update_errors.remove(uid);
        }
        cx.notify();

        kit::run(
            cx,
            async move {
                let failed = cmd::update_profiles(targets).await;
                Ok(failed
                    .into_iter()
                    .map(|(uid, err)| (uid, describe_command_failure(&err)))
                    .collect::<Vec<_>>())
            },
            move |this, result, cx| {
                this.updating_all = false;
                for uid in &tracked_uids {
                    this.updating_uids.remove(uid);
                }
                match result {
                    Ok(failed) if failed.is_empty() => kit::notice(
                        tr(
                            "profiles.page.feedback.notifications.updateAllSuccess",
                            "Updated profiles: {{count}}",
                        )
                        .replace("{{count}}", &tracked_uids.len().to_string()),
                    ),
                    Ok(failed) => {
                        kit::error(
                            tr(
                                "profiles.page.feedback.errors.updateAllPartial",
                                "Updated profiles: {{updated}}. Failed: {{failed}}",
                            )
                            .replace("{{updated}}", &(tracked_uids.len() - failed.len()).to_string())
                            .replace("{{failed}}", &failed.len().to_string()),
                        );
                        this.update_errors.extend(failed);
                    }
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
    }

    pub(super) fn reorder_profiles(&mut self, active_uid: String, over_uid: String, cx: &Context<Self>) {
        // The next move has to start from the order this one leaves behind.
        if active_uid == over_uid || self.reordering {
            return;
        }
        self.reordering = true;
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        let seq = self.refresh_seq;
        kit::run(
            cx,
            async move {
                let result = cmd::reorder_profile(active_uid, over_uid).await;
                Ok((result, read_snapshot().await))
            },
            move |this, result, cx| {
                this.reordering = false;
                match result {
                    Ok((moved, payload)) => {
                        if let Err(err) = moved {
                            kit::error(describe_command_failure(&err));
                        }
                        if seq == this.refresh_seq {
                            this.apply_snapshot(payload, cx);
                        } else {
                            this.refresh(cx);
                        }
                    }
                    Err(err) => kit::error(err),
                }
            },
        );
    }

    pub(super) fn move_profile_step(&mut self, uid: &str, delta: isize, cx: &Context<Self>) {
        let Some(pos) = self.cached_profiles.iter().position(|meta| meta.uid == uid) else {
            return;
        };
        let Some(target_idx) = pos.checked_add_signed(delta) else {
            return;
        };
        let Some(over_uid) = self.cached_profiles.get(target_idx).map(|meta| meta.uid.clone()) else {
            return;
        };
        self.reorder_profiles(uid.to_owned(), over_uid, cx);
    }

    pub(super) fn open_profile_external(&self, uid: String, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                cmd::view_profile(uid).await?;
                Ok(())
            },
            |_this, result, _cx| {
                if let Err(err) = result {
                    kit::error(describe_failure(&err));
                }
            },
        );
    }

    pub(super) fn open_home_url(&self, url: String, cx: &Context<Self>) {
        kit::run(
            cx,
            async move {
                let url = url::Url::parse(url.trim())?;
                anyhow::ensure!(
                    matches!(url.scheme(), "http" | "https"),
                    "Only HTTP and HTTPS URLs are allowed"
                );
                tokio::task::spawn_blocking(move || open::that(url.as_str()))
                    .await
                    .map_err(|err| anyhow::anyhow!("failed to launch browser task: {err}"))??;
                Ok(())
            },
            |_this, result, _cx| {
                if let Err(err) = result {
                    kit::error(err);
                }
            },
        );
    }

    pub(super) fn request_delete_single(&mut self, uid: String, cx: &mut Context<Self>) {
        let target_label = self
            .get_profile_item(&uid)
            .and_then(|item| item.name.as_deref())
            .unwrap_or("Profile")
            .to_owned();
        self.modal = Some(ProfilesModal::ConfirmDelete(DeleteConfirmation {
            uids: vec![uid],
            target_label,
            deleting: false,
        }));
        cx.notify();
    }

    pub(super) fn request_delete_selected(&mut self, cx: &mut Context<Self>) {
        let uids: Vec<_> = self
            .cached_profiles
            .iter()
            .filter(|meta| self.selected_uids.contains(&meta.uid))
            .map(|meta| meta.uid.clone())
            .collect();
        if !uids.is_empty() {
            let target_label = if uids.len() == 1 {
                self.get_profile_item(&uids[0])
                    .and_then(|item| item.name.as_deref())
                    .unwrap_or("Profile")
                    .to_owned()
            } else {
                String::new()
            };
            self.modal = Some(ProfilesModal::ConfirmDelete(DeleteConfirmation {
                uids,
                target_label,
                deleting: false,
            }));
            cx.notify();
        }
    }

    pub(super) fn execute_confirmed_delete(&mut self, cx: &mut Context<Self>) {
        let mut uids = match self.modal.as_mut() {
            Some(ProfilesModal::ConfirmDelete(confirm)) if !confirm.deleting => {
                confirm.deleting = true;
                confirm.uids.clone()
            }
            _ => return,
        };
        // Deleting the active profile activates the next one, so it goes last. That way the
        // core reloads once, and not into a profile that is about to be deleted as well.
        uids.sort_by_key(|uid| self.profiles.current.as_deref() == Some(uid.as_str()));
        let is_batch = uids.len() > 1 || self.batch_mode;
        for uid in &uids {
            self.deleting_uids.insert(uid.clone());
        }
        cx.notify();

        let tracked = uids.clone();
        kit::run(
            cx,
            async move {
                let mut deleted = Vec::new();
                let mut failed = Vec::new();
                for uid in uids {
                    match cmd::delete_profile(uid.clone()).await {
                        Ok(()) => deleted.push(uid),
                        Err(err) => failed.push(describe_command_failure(&err)),
                    }
                }
                Ok(BatchDeleteResult { deleted, failed })
            },
            move |this, result, cx| {
                for uid in &tracked {
                    this.deleting_uids.remove(uid);
                }
                this.modal = None;
                match result {
                    Ok(report) => {
                        for uid in &report.deleted {
                            this.selected_uids.remove(uid);
                        }
                        if report.failed.is_empty() {
                            if is_batch {
                                this.batch_mode = false;
                                this.selected_uids.clear();
                                kit::notice(tr(
                                    "profiles.page.feedback.notifications.batchDeleted",
                                    "Selected profiles deleted successfully",
                                ));
                            }
                        } else if let [detail] = report.failed.as_slice()
                            && report.deleted.is_empty()
                        {
                            kit::error(detail);
                        } else if let Some(detail) = report.failed.first() {
                            kit::error(
                                tr(
                                    "profiles.page.feedback.errors.batchDeletePartial",
                                    "Deleted: {{deleted}}. Failed: {{failed}}. {{message}}",
                                )
                                .replace("{{deleted}}", &report.deleted.len().to_string())
                                .replace("{{failed}}", &report.failed.len().to_string())
                                .replace("{{message}}", detail),
                            );
                        }
                    }
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
    }

    pub(super) fn toggle_next_update(&mut self, uid: String, cx: &mut Context<Self>) {
        if !self.show_next_update.remove(&uid) {
            self.show_next_update.insert(uid.clone());
            self.fetch_next_update_time(uid, cx);
        }
        cx.notify();
    }

    pub(super) fn fetch_next_update_time(&mut self, uid: String, cx: &Context<Self>) {
        let seq = self
            .next_update_seq
            .entry(uid.clone())
            .and_modify(|v| *v = v.wrapping_add(1))
            .or_insert(1);
        let seq = *seq;

        self.next_update_times.insert(uid.clone(), NextUpdateState::Loading);

        let uid_done = uid.clone();
        kit::run(
            cx,
            async move { Ok(cmd::get_next_update_time(uid).await?) },
            move |this, result, _cx| {
                if this.next_update_seq.get(&uid_done).copied() != Some(seq) {
                    return;
                }
                let state = match result {
                    Ok(ts) => NextUpdateState::Loaded(ts),
                    Err(_) => NextUpdateState::Failed,
                };
                this.next_update_times.insert(uid_done, state);
            },
        );
    }
}

async fn import_yaml_files(paths: Vec<PathBuf>) -> FileImportResult {
    let mut imported = 0usize;
    let mut skipped_non_yaml = 0usize;
    let mut failed = Vec::new();

    for path in paths {
        if !is_yaml_path(&path) {
            skipped_non_yaml += 1;
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("New Profile")
            .to_owned();
        let data = match read_text_file(&path).await {
            Ok(data) => data,
            Err(err) => {
                failed.push((file_name, err.to_string()));
                continue;
            }
        };
        let item = ProfileCreate {
            itype: Some("local".into()),
            name: Some(file_name.clone().into()),
            desc: Some(String::new().into()),
            url: None,
            option: Some(PrfOption {
                with_proxy: Some(false),
                self_proxy: Some(false),
                ..PrfOption::default()
            }),
            ..ProfileCreate::default()
        };
        match cmd::create_profile(item, Some(data)).await {
            Ok(()) => imported += 1,
            Err(err) => failed.push((file_name, describe_command_failure(&err))),
        }
    }

    // A rejected profile raises a backend notice. Only a failure to try is reported here.
    let enhance_error = if imported > 0 {
        cmd::enhance_profiles()
            .await
            .err()
            .map(|err| describe_command_failure(&err))
    } else {
        None
    };

    FileImportResult {
        imported,
        skipped_non_yaml,
        failed,
        enhance_error,
    }
}

/// Windows editors often add a byte order mark, which is not part of the YAML.
pub(super) async fn read_text_file(path: &std::path::Path) -> std::io::Result<String> {
    let mut text = tokio::fs::read_to_string(path).await?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}
